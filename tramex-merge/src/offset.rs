//! Clock offset between two Captures, worked out from rows both Nodes logged.

/// Widest spread of the residuals that support a clock offset, in milliseconds
const CLUSTER_MS: i64 = 10;

/// A clock offset worked out from rows both Nodes logged
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OffsetEstimate {
    /// Milliseconds to add to the other Capture's timestamps
    pub(crate) offset_ms: i64,
    /// Rows whose time difference supports the offset
    pub(crate) supporting_rows: usize,
}

/// One row pair that could fix the offset
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct OffsetCandidate {
    /// gNB time minus the other Node's time, in milliseconds
    pub(crate) residual_ms: i64,
    /// Whether the gNB sent it (the other Node logs it after the gNB)
    pub(crate) sent_by_gnb: bool,
    /// When it happened, to count distinct occasions: a radio slot, a PDU
    pub(crate) occasion: u32,
}

/// Accept an offset only if one cluster of residuals at most [`CLUSTER_MS`] wide
/// holds more than half of the `candidates`, covers `min_occasions` distinct occasions,
/// and no other cluster is half its size. A Node logs what it receives after the
/// sender, so the offset is the midpoint of the medians of what the gNB sent and
/// what it received, within
/// the cluster (one median when the cluster has a single direction).
///
/// # Errors
///
/// Says why no offset can be trusted, naming the candidates `what` and their
/// occasions `occasions`.
pub(crate) fn estimate(
    mut candidates: Vec<OffsetCandidate>,
    min_occasions: usize,
    what: &str,
    occasions: &str,
) -> Result<OffsetEstimate, String> {
    candidates.sort_unstable();
    if candidates.is_empty() {
        return Err(format!("no {what}"));
    }
    let cluster = densest_cluster(&candidates);
    let (low, high) = (cluster[0].residual_ms, cluster[cluster.len() - 1].residual_ms);
    let others: Vec<OffsetCandidate> = candidates
        .iter()
        .filter(|candidate| !(low..=high).contains(&candidate.residual_ms))
        .copied()
        .collect();
    let rival = densest_cluster(&others).len();
    let mut distinct: Vec<u32> = cluster.iter().map(|candidate| candidate.occasion).collect();
    distinct.sort_unstable();
    distinct.dedup();
    let summary = format!(
        "{} of {} {what} agree, over {} {occasions}; the next cluster has {rival}",
        cluster.len(),
        candidates.len(),
        distinct.len()
    );
    if distinct.len() < min_occasions || cluster.len() * 2 <= candidates.len() || rival * 2 >= cluster.len() {
        return Err(summary);
    }
    let median = |sent_by_gnb: bool| {
        let residuals: Vec<i64> = cluster
            .iter()
            .filter(|candidate| candidate.sent_by_gnb == sent_by_gnb)
            .map(|candidate| candidate.residual_ms)
            .collect();
        (!residuals.is_empty()).then(|| residuals[residuals.len() / 2])
    };
    let offset_ms = match (median(true), median(false)) {
        (Some(sent), Some(received)) => (sent + received).div_euclid(2),
        (Some(one), None) | (None, Some(one)) => one,
        (None, None) => unreachable!("the cluster is not empty"),
    };
    Ok(OffsetEstimate {
        offset_ms,
        supporting_rows: cluster.len(),
    })
}

/// The most candidates whose residuals fit in [`CLUSTER_MS`]; `candidates` are
/// sorted by residual
fn densest_cluster(candidates: &[OffsetCandidate]) -> &[OffsetCandidate] {
    let mut best = 0..0;
    let mut start = 0;
    for end in 0..candidates.len() {
        while candidates[end].residual_ms - candidates[start].residual_ms > CLUSTER_MS {
            start += 1;
        }
        if end + 1 - start > best.len() {
            best = start..end + 1;
        }
    }
    &candidates[best]
}
