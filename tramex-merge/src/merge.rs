//! Offline merged enriched-log writer.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::net::SocketAddr;

use tramex_tools::data::{AdditionalInfos, Trace};
use tramex_tools::interface::interface_file::enriched::{END, EnrichedInputs, EnrichedPrefix, INPUTS_PREFIX, MAGIC, decode};
use tramex_tools::interface::layer::Layer;
use tramex_tools::interface::types::Direction;

use crate::associations::{LocalLinks, associate};
use crate::capture::Capture;
use crate::correlate::{Correlation, Offsets, correlate};
use crate::ngap::{Calibration, strict_wire};
use crate::radio::{RadioChannel, RadioDirection, RadioObservation};

/// Result of a merge operation.
pub struct MergeResult {
    /// Complete deterministic enriched artifact.
    pub text: String,
    /// Payload-free merge diagnostics.
    pub diagnostics: MergeDiagnostics,
}

/// Aggregate merge diagnostics.
#[derive(Debug)]
pub struct MergeDiagnostics {
    /// Uplink radio calibration.
    pub ul: Option<Calibration>,
    /// Downlink radio calibration.
    pub dl: Option<Calibration>,
    /// Core network calibration.
    pub core: Option<Calibration>,
    /// Applied UE clock correction.
    pub ue_offset_ms: i64,
    /// Applied MME clock correction.
    pub mme_offset_ms: i64,
    /// Number of reciprocal PHY observations collapsed into gNB rows.
    pub phy_pairs: usize,
    /// Number of reciprocal NGAP observations collapsed into gNB rows.
    pub ngap_pairs: usize,
    /// Number of exact higher-layer observations collapsed.
    pub upper_pairs: usize,
    /// Number of output events.
    pub output_events: usize,
    /// Number of output events without a counterpart reference.
    pub singletons: usize,
    /// Number of observations with ambiguous evidence.
    pub ambiguous_observations: usize,
    /// Number of positioned radio rows without a resolved epoch.
    pub unresolved_radio_positions: usize,
    /// Number of ambiguous or unsafe source-local link choices skipped.
    pub skipped_links: usize,
    /// Number of retained feedback links.
    pub feedback_links: usize,
    /// Number of paired HARQ feedback rows whose bits disagree.
    pub ack_disagreements: usize,
}

type ObservationKey = (usize, usize);
type UpperKey = (u8, u8, ObservationKey, Option<ObservationKey>, Vec<u8>, String);
type OccasionKey = (u64, u64, u16, i64);

const GNB: usize = 0;
const UE: usize = 1;
const MME: usize = 2;
const PHY_LAYER: u8 = 1;
const RRC_LAYER: u8 = 2;
const NGAP_LAYER: u8 = 3;

fn layer_code(layer: &Layer) -> Option<u8> {
    match layer {
        Layer::PHY => Some(PHY_LAYER),
        Layer::MAC => Some(4),
        Layer::RLC => Some(5),
        Layer::PDCP => Some(6),
        Layer::RRC => Some(RRC_LAYER),
        Layer::NAS => Some(7),
        Layer::NGAP => Some(NGAP_LAYER),
        _ => None,
    }
}

fn direction_code(direction: &Direction) -> Option<u8> {
    match direction {
        Direction::UL => Some(1),
        Direction::DL => Some(2),
        _ => None,
    }
}

fn strict_event_wire(capture: &Capture, index: usize) -> Option<Vec<u8>> {
    let lines = capture.events[index].trace.text.as_deref()?;
    match strict_wire(lines) {
        Ok(Some(bytes)) if !bytes.is_empty() => Some(bytes),
        _ => None,
    }
}

fn bearer_token(trace: &Trace) -> Option<String> {
    let first = trace.text.as_ref()?.first()?;
    for token in first.split_whitespace() {
        let normalized = token.trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
        for prefix in ["SRB", "DRB"] {
            let Some(rest) = normalized.strip_prefix(prefix) else {
                continue;
            };
            let digits = rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>();
            if !digits.is_empty() {
                return Some(format!("{prefix}{digits}"));
            }
        }
    }
    None
}

fn upper_discriminator(trace: &Trace) -> Option<String> {
    match trace.layer {
        Layer::MAC => Some(String::new()),
        Layer::RLC | Layer::PDCP => bearer_token(trace),
        Layer::RRC => match &trace.additional_infos {
            AdditionalInfos::RRCInfos(info) if !info.canal.is_empty() && !info.canal_msg.is_empty() => {
                Some(format!("{}\u{1f}{}", info.canal, info.canal_msg))
            }
            _ => None,
        },
        Layer::NAS => match &trace.additional_infos {
            AdditionalInfos::NASInfos(info) if !info.message_type.is_empty() => Some(info.message_type.clone()),
            _ => None,
        },
        _ => None,
    }
}

fn layer_at(captures: &[&Capture; 3], key: ObservationKey) -> Layer {
    captures[key.0].events[key.1].trace.layer.clone()
}

fn sole_mapped_parent(
    captures: &[&Capture; 3],
    local: &[LocalLinks; 3],
    representative: &[Vec<ObservationKey>; 3],
    role: usize,
    index: usize,
    parent_layer: Layer,
) -> Option<ObservationKey> {
    let mut matches = local[role].parents[index]
        .iter()
        .map(|parent| representative[role][*parent])
        .filter(|key| layer_at(captures, *key) == parent_layer)
        .collect::<Vec<_>>();
    matches.sort_unstable();
    matches.dedup();
    (matches.len() == 1).then(|| matches[0])
}

fn checked_placement(time: i64, offset: i64) -> Result<i64, String> {
    time.checked_add(offset)
        .ok_or_else(|| "timeline placement overflow while applying clock offsets".to_owned())
}

fn safe_number_colon(value: &str) -> bool {
    !value.is_empty() && value.chars().all(|c| c.is_ascii_digit() || c == ':')
}

fn sanitized_ssb(line: &str) -> Option<String> {
    let body = line.trim().strip_prefix("# SSB:")?.trim();
    let allowed = ["id", "arfcn", "mu", "L", "period", "offset", "k_ssb", "prb", "symb", "slots"];
    let mut parts = Vec::new();
    for token in body.split_whitespace() {
        let Some((key, value)) = token.split_once('=') else { continue };
        if allowed.contains(&key) && safe_number_colon(value) {
            parts.push(format!("{key}={value}"));
        }
    }
    (!parts.is_empty()).then(|| format!("# SSB: {}", parts.join(" ")))
}

fn write_metadata(text: &mut String, gnb: &Capture) -> Result<(), String> {
    let dl_mu = gnb.metadata.dl_mu.unwrap_or(0);
    let mut cell = format!("# Cell 0: dl_mu={dl_mu}");
    if let Some(ul_mu) = gnb.ul_mu {
        write!(cell, " ul_mu={ul_mu}").map_err(|e| e.to_string())?;
    }
    if let Some(arfcn) = gnb.metadata.arfcn {
        write!(cell, " nr_arfcn={arfcn}").map_err(|e| e.to_string())?;
    }
    if let Some(pci) = gnb.metadata.pci {
        write!(cell, " pci={pci}").map_err(|e| e.to_string())?;
    }
    if let Some(mode) = &gnb.metadata.mode
        && matches!(mode.as_str(), "FDD" | "TDD")
    {
        write!(cell, " mode={mode}").map_err(|e| e.to_string())?;
    }
    if let Some(nrb) = gnb.metadata.n_rb {
        write!(cell, " n_rb_dl={nrb}").map_err(|e| e.to_string())?;
    }
    if let Some(value) = gnb
        .metadata
        .cell_info
        .as_deref()
        .and_then(|info| info.split_whitespace().find_map(|token| token.strip_prefix("n_rb_ul=")))
        .and_then(|value| value.parse::<u16>().ok())
    {
        write!(cell, " n_rb_ul={value}").map_err(|e| e.to_string())?;
    }
    writeln!(text, "{cell}").map_err(|e| e.to_string())?;
    for line in &gnb.metadata.ssb_info {
        if let Some(line) = sanitized_ssb(line) {
            writeln!(text, "{line}").map_err(|e| e.to_string())?;
        }
    }
    writeln!(
        text,
        "# Metadata:{{\"cells\":{{\"0\":{{\"rat\":\"nr\",\"dl_mu\":{dl_mu}}}}}}}"
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn phy_endpoint(trace: &Trace) -> Option<(u64, u64, u16)> {
    let first = trace.text.as_ref()?.first()?;
    let parts = first.split_ascii_whitespace().collect::<Vec<_>>();
    let ue = u64::from_str_radix(parts.get(3)?, 16).ok()?;
    let cell = u64::from_str_radix(parts.get(4)?, 16).ok()?;
    let rnti = u16::try_from(u64::from_str_radix(parts.get(5)?, 16).ok()?).ok()?;
    if rnti == 0 || rnti == u16::MAX {
        None
    } else {
        Some((ue, cell, rnti))
    }
}

fn radio_context(corr: &Correlation, key: ObservationKey) -> Option<(&RadioObservation, u32)> {
    match key.0 {
        GNB => Some((corr.gnb_radio[key.1].as_ref()?, corr.gnb_hfn[key.1]?)),
        UE => Some((corr.ue_radio[key.1].as_ref()?, corr.ue_hfn[key.1]?)),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn nas_container_scope(
    captures: &[&Capture; 3],
    local: &[LocalLinks; 3],
    representative: &[Vec<ObservationKey>; 3],
    counterpart_refs: &[Option<usize>],
    container_layer: &Layer,
    role: usize,
    index: usize,
    depth: usize,
) -> Option<(ObservationKey, ObservationKey)> {
    if depth > 16 {
        return None;
    }
    let mut scopes = Vec::new();
    for &parent in &local[role].parents[index] {
        let parent_layer = captures[role].events[parent].trace.layer.clone();
        let mapped = representative[role][parent];
        if parent_layer == *container_layer {
            if mapped.0 == GNB && counterpart_refs.get(mapped.1).copied().flatten().is_some() {
                scopes.push((mapped, mapped));
            }
        } else if parent_layer == Layer::NAS
            && mapped.0 == GNB
            && counterpart_refs.get(mapped.1).copied().flatten().is_some()
            && let Some(scope) = nas_container_scope(
                captures,
                local,
                representative,
                counterpart_refs,
                container_layer,
                role,
                parent,
                depth + 1,
            )
        {
            scopes.push((scope.0, mapped));
        }
    }
    scopes.sort_unstable();
    scopes.dedup();
    (scopes.len() == 1).then(|| scopes[0])
}

#[derive(Clone, Copy)]
enum FeedbackChoice {
    Candidate(ObservationKey),
    Conflicting,
}

fn add_feedback_choice(choices: &mut HashMap<ObservationKey, FeedbackChoice>, dl: ObservationKey, ul: ObservationKey) {
    match choices.get(&dl) {
        None => {
            choices.insert(dl, FeedbackChoice::Candidate(ul));
        }
        Some(FeedbackChoice::Candidate(existing)) if *existing == ul => {}
        Some(_) => {
            choices.insert(dl, FeedbackChoice::Conflicting);
        }
    }
}

fn feedback_endpoints_valid(
    captures: &[&Capture; 3],
    ue_refs: &[Option<usize>],
    dl: ObservationKey,
    ul: ObservationKey,
) -> bool {
    let Some(target) = phy_endpoint(&captures[dl.0].events[dl.1].trace) else {
        return false;
    };
    let Some(feedback) = phy_endpoint(&captures[ul.0].events[ul.1].trace) else {
        return false;
    };
    if dl.0 == ul.0 {
        return target == feedback;
    }
    let gnb_key = if dl.0 == GNB {
        dl
    } else if ul.0 == GNB {
        ul
    } else {
        return false;
    };
    ue_refs.get(gnb_key.1).copied().flatten().is_some() && target.2 == feedback.2
}

#[allow(clippy::too_many_lines)]
fn merge_with_correlation(gnb: &Capture, ue: &Capture, mme: &Capture, corr: Correlation) -> Result<MergeResult, String> {
    let local = [associate(gnb), associate(ue), associate(mme)];
    let captures = [gnb, ue, mme];

    let mut representative: [Vec<ObservationKey>; 3] = [
        (0..gnb.events.len()).map(|i| (GNB, i)).collect(),
        (0..ue.events.len()).map(|i| (UE, i)).collect(),
        (0..mme.events.len()).map(|i| (MME, i)).collect(),
    ];
    let mut ue_refs = corr.radio.left_to_right.clone();
    let mut mme_refs = corr.ngap.left_to_right.clone();
    let mut phy_pairs = 0usize;
    for (gi, target) in corr.radio.left_to_right.iter().enumerate() {
        if let Some(ui) = target {
            representative[UE][*ui] = (GNB, gi);
            phy_pairs += 1;
        }
    }
    let mut ngap_pairs = 0usize;
    for (gi, target) in corr.ngap.left_to_right.iter().enumerate() {
        if let Some(mi) = target {
            representative[MME][*mi] = (GNB, gi);
            ngap_pairs += 1;
        }
    }

    let mut upper_pairs = 0usize;
    let mut upper_ambiguous = 0usize;
    let mut ambiguous_upper_rows = HashSet::new();

    // First higher-layer pass: MAC/RLC/PDCP/RRC exactly on one shared, paired PHY carrier.
    for pass_layer in [Layer::MAC, Layer::RLC, Layer::PDCP, Layer::RRC] {
        let layer_value = layer_code(&pass_layer).ok_or("internal upper layer mapping error")?;
        let mut sides: [BTreeMap<UpperKey, Vec<usize>>; 2] = [BTreeMap::new(), BTreeMap::new()];
        for (side, role) in [(0usize, GNB), (1usize, UE)] {
            for index in 0..captures[role].events.len() {
                let trace = &captures[role].events[index].trace;
                if trace.layer != pass_layer || representative[role][index] != (role, index) {
                    continue;
                }
                let Some(direction) = direction_code(&trace.direction) else {
                    continue;
                };
                let Some(wire) = strict_event_wire(captures[role], index) else {
                    continue;
                };
                let Some(discriminator) = upper_discriminator(trace) else {
                    continue;
                };
                let Some(carrier) = sole_mapped_parent(&captures, &local, &representative, role, index, Layer::PHY) else {
                    continue;
                };
                if carrier.0 != GNB {
                    continue;
                }
                let Some(ui) = ue_refs.get(carrier.1).copied().flatten() else {
                    continue;
                };
                let radio_scope_valid = match (&corr.gnb_radio[carrier.1], &corr.ue_radio[ui]) {
                    (Some(g), Some(u)) => {
                        g.rnti.is_some()
                            && u.rnti.is_some()
                            && captures[GNB].events[carrier.1].trace.ue_id == g.local_ue
                            && captures[UE].events[ui].trace.ue_id == u.local_ue
                    }
                    _ => false,
                };
                if !radio_scope_valid {
                    continue;
                }
                sides[side]
                    .entry((layer_value, direction, carrier, None, wire, discriminator))
                    .or_default()
                    .push(index);
            }
        }
        for (key, lefts) in &sides[0] {
            let Some(rights) = sides[1].get(key) else { continue };
            if lefts.len() == 1 && rights.len() == 1 {
                let gi = lefts[0];
                let ui = rights[0];
                if ue_refs[gi].is_none() && representative[UE][ui] == (UE, ui) {
                    ue_refs[gi] = Some(ui);
                    representative[UE][ui] = (GNB, gi);
                    upper_pairs += 1;
                }
            } else {
                upper_ambiguous += lefts.len().max(rights.len());
                ambiguous_upper_rows.extend(lefts.iter().map(|index| (GNB, *index)));
                ambiguous_upper_rows.extend(rights.iter().map(|index| (UE, *index)));
            }
        }
    }

    // NAS pass: exact complete bytes beneath a uniquely mapped and already matched RRC/NGAP container.
    // Iterate so nested NAS children become eligible only after their exact NAS parent was matched.
    for (target_role, container_layer) in [(UE, Layer::RRC), (MME, Layer::NGAP)] {
        let mut counted_ambiguous = HashSet::new();
        loop {
            let counterpart_refs = if target_role == UE { &ue_refs } else { &mme_refs };
            let mut sides: [BTreeMap<UpperKey, Vec<usize>>; 2] = [BTreeMap::new(), BTreeMap::new()];
            for (side, role) in [(0usize, GNB), (1usize, target_role)] {
                for index in 0..captures[role].events.len() {
                    let trace = &captures[role].events[index].trace;
                    if trace.layer != Layer::NAS || representative[role][index] != (role, index) {
                        continue;
                    }
                    let Some(direction) = direction_code(&trace.direction) else {
                        continue;
                    };
                    let Some(wire) = strict_event_wire(captures[role], index) else {
                        continue;
                    };
                    let Some(discriminator) = upper_discriminator(trace) else {
                        continue;
                    };
                    let Some((root, nearest)) = nas_container_scope(
                        &captures,
                        &local,
                        &representative,
                        counterpart_refs,
                        &container_layer,
                        role,
                        index,
                        0,
                    ) else {
                        continue;
                    };
                    sides[side]
                        .entry((7, direction, root, Some(nearest), wire, discriminator))
                        .or_default()
                        .push(index);
                }
            }
            let mut progress = false;
            for (key, lefts) in &sides[0] {
                let Some(rights) = sides[1].get(key) else { continue };
                if lefts.len() == 1 && rights.len() == 1 {
                    let gi = lefts[0];
                    let ti = rights[0];
                    let refs = if target_role == UE { &mut ue_refs } else { &mut mme_refs };
                    if refs[gi].is_none() && representative[target_role][ti] == (target_role, ti) {
                        refs[gi] = Some(ti);
                        representative[target_role][ti] = (GNB, gi);
                        upper_pairs += 1;
                        progress = true;
                    }
                } else if counted_ambiguous.insert(key.clone()) {
                    upper_ambiguous += lefts.len().max(rights.len());
                    ambiguous_upper_rows.extend(lefts.iter().map(|index| (GNB, *index)));
                    ambiguous_upper_rows.extend(rights.iter().map(|index| (target_role, *index)));
                }
            }
            if !progress {
                break;
            }
        }
    }

    let mut placements: [Vec<i64>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for (role, capture) in captures.iter().enumerate() {
        let offset = match role {
            UE => corr.ue_offset_ms,
            MME => corr.mme_offset_ms,
            _ => 0,
        };
        let mut previous = i64::MIN;
        for event in &capture.events {
            let placement = checked_placement(event.time_ms, offset)?.max(previous);
            previous = placement;
            placements[role].push(placement);
        }
    }

    struct Row {
        role: usize,
        index: usize,
        placement: i64,
        parents: Vec<ObservationKey>,
        ue_line: Option<usize>,
        mme_line: Option<usize>,
        hfn: Option<u32>,
        ambiguous: bool,
        ue_crc: Option<String>,
        ue_harq_tx: Option<String>,
        gnb_addr: Option<String>,
        feedback: Vec<ObservationKey>,
    }

    let mut rows = Vec::new();
    let mut ack_disagreements = 0usize;
    let mut conflicting_phy_edges = 0usize;
    for role in [GNB, UE, MME] {
        for index in 0..captures[role].events.len() {
            if representative[role][index] != (role, index) {
                continue;
            }
            let mut involved = vec![(role, index)];
            let mut ue_line = None;
            let mut mme_line = None;
            if role == GNB {
                if let Some(ui) = ue_refs[index] {
                    ue_line = Some(ue.events[ui].line);
                    involved.push((UE, ui));
                }
                if let Some(mi) = mme_refs[index] {
                    mme_line = Some(mme.events[mi].line);
                    involved.push((MME, mi));
                }
            }
            let mut parents = Vec::new();
            for (source_role, source_index) in involved {
                for &parent in &local[source_role].parents[source_index] {
                    let mapped = representative[source_role][parent];
                    if mapped != (role, index) {
                        parents.push(mapped);
                    }
                }
            }
            parents.sort_unstable();
            parents.dedup();
            let phy_count = parents.iter().filter(|key| layer_at(&captures, **key) == Layer::PHY).count();
            if phy_count > 1 {
                parents.retain(|key| layer_at(&captures, *key) != Layer::PHY);
                conflicting_phy_edges += 1;
            }

            let mut row = Row {
                role,
                index,
                placement: placements[role][index],
                parents,
                ue_line,
                mme_line,
                hfn: match role {
                    GNB => corr.gnb_hfn[index],
                    UE => corr.ue_hfn[index],
                    _ => None,
                },
                ambiguous: false,
                ue_crc: None,
                ue_harq_tx: None,
                gnb_addr: None,
                feedback: Vec::new(),
            };
            if role == GNB {
                row.ambiguous |= corr.radio.left_ambiguous[index] || corr.ngap.left_ambiguous[index];
                if let Some(ui) = corr.radio.left_to_right[index] {
                    row.ambiguous |= corr.radio.right_ambiguous[ui];
                    if let (Some(g), Some(u)) = (&corr.gnb_radio[index], &corr.ue_radio[ui]) {
                        if g.direction == RadioDirection::Dl && g.channel == RadioChannel::Pdsch {
                            row.ue_crc = u.crc.clone();
                        }
                        if g.direction == RadioDirection::Ul
                            && matches!(g.channel, RadioChannel::Pusch | RadioChannel::Pucch)
                        {
                            row.ue_harq_tx = u.ack.clone();
                            if let (Some(a), Some(b)) = (&g.ack, &u.ack)
                                && a != b
                            {
                                ack_disagreements += 1;
                            }
                        }
                    }
                }
                if let Some(mi) = corr.ngap.left_to_right[index] {
                    row.ambiguous |= corr.ngap.right_ambiguous[mi];
                    if captures[GNB].events[index].trace.layer == Layer::NGAP
                        && let AdditionalInfos::NGAPInfos(info) = &mme.events[mi].trace.additional_infos
                        && let Some(connection) = &info.connection_info
                        && connection.parse::<SocketAddr>().is_ok()
                    {
                        row.gnb_addr = Some(connection.clone());
                    }
                }
            } else if role == UE {
                row.ambiguous = corr.radio.right_ambiguous[index];
            } else {
                row.ambiguous = corr.ngap.right_ambiguous[index];
            }
            row.ambiguous |= ambiguous_upper_rows.contains(&(role, index));
            rows.push(row);
        }
    }

    let absolute = |hfn: u32, frame: u16, slot: u8| {
        (i64::from(hfn) * 1024 + i64::from(frame)) * i64::from(corr.slots_per_frame) + i64::from(slot)
    };
    let mut choices: HashMap<ObservationKey, FeedbackChoice> = HashMap::new();
    for (role, radio, hfns) in [(GNB, &corr.gnb_radio, &corr.gnb_hfn), (UE, &corr.ue_radio, &corr.ue_hfn)] {
        let mut occasions: HashMap<OccasionKey, Vec<usize>> = HashMap::new();
        for (index, item) in radio.iter().enumerate() {
            let Some(obs) = item else { continue };
            let Some(hfn) = hfns[index] else { continue };
            let (Some(local_ue), Some(local_cell), Some(rnti)) = (obs.local_ue, obs.local_cell, obs.rnti) else {
                continue;
            };
            if rnti == 0
                || rnti == u16::MAX
                || obs.direction != RadioDirection::Ul
                || !matches!(obs.channel, RadioChannel::Pusch | RadioChannel::Pucch)
                || obs.ack.is_none()
            {
                continue;
            }
            occasions
                .entry((local_ue, local_cell, rnti, absolute(hfn, obs.frame, obs.slot)))
                .or_default()
                .push(index);
        }
        for (index, item) in radio.iter().enumerate() {
            let Some(obs) = item else { continue };
            let Some(hfn) = hfns[index] else { continue };
            let Some(k1) = obs.k1.filter(|k| *k > 0) else { continue };
            let (Some(local_ue), Some(local_cell), Some(rnti)) = (obs.local_ue, obs.local_cell, obs.rnti) else {
                continue;
            };
            if obs.direction != RadioDirection::Dl || obs.channel != RadioChannel::Pdsch {
                continue;
            }
            let slot = absolute(hfn, obs.frame, obs.slot)
                .checked_add(i64::from(k1))
                .ok_or_else(|| "HARQ feedback grid position overflow".to_owned())?;
            let Some(candidates) = occasions.get(&(local_ue, local_cell, rnti, slot)) else {
                continue;
            };
            let dl = representative[role][index];
            if candidates.len() == 1 {
                let ul = representative[role][candidates[0]];
                add_feedback_choice(&mut choices, dl, ul);
            } else if !candidates.is_empty() {
                choices.insert(dl, FeedbackChoice::Conflicting);
            }
        }
    }
    let mut feedback_rows: HashMap<ObservationKey, Vec<ObservationKey>> = HashMap::new();
    let mut feedback_conflicts = 0usize;
    for (dl, choice) in choices {
        match choice {
            FeedbackChoice::Candidate(ul) => {
                let ul_bits_visible = match ul.0 {
                    GNB => {
                        corr.gnb_radio[ul.1].as_ref().and_then(|obs| obs.ack.clone()).is_some()
                            || ue_refs[ul.1]
                                .and_then(|ui| corr.ue_radio[ui].as_ref().and_then(|obs| obs.ack.clone()))
                                .is_some()
                    }
                    UE => corr.ue_radio[ul.1].as_ref().and_then(|obs| obs.ack.clone()).is_some(),
                    _ => false,
                };
                let exact_primary_grid = match (radio_context(&corr, dl), radio_context(&corr, ul)) {
                    (Some((dl_obs, dl_hfn)), Some((ul_obs, ul_hfn))) => {
                        dl_obs.k1.is_some_and(|k1| k1 > 0)
                            && absolute(dl_hfn, dl_obs.frame, dl_obs.slot).checked_add(i64::from(dl_obs.k1.unwrap_or(0)))
                                == Some(absolute(ul_hfn, ul_obs.frame, ul_obs.slot))
                    }
                    _ => false,
                };
                if ul_bits_visible && exact_primary_grid && feedback_endpoints_valid(&captures, &ue_refs, dl, ul) {
                    feedback_rows.entry(ul).or_default().push(dl);
                } else {
                    feedback_conflicts += 1;
                }
            }
            FeedbackChoice::Conflicting => feedback_conflicts += 1,
        }
    }
    for row in &mut rows {
        if let Some(targets) = feedback_rows.remove(&(row.role, row.index)) {
            row.feedback = targets;
            row.feedback.sort_unstable();
            row.feedback.dedup();
        }
    }

    rows.sort_by_key(|row| (row.placement, row.role, captures[row.role].events[row.index].line));
    let first = rows.first().map_or(0, |row| row.placement);
    let mut output_index = HashMap::new();
    for (ordinal, row) in rows.iter().enumerate() {
        output_index.insert((row.role, row.index), ordinal);
    }

    let event_count = rows.len();
    let inputs = EnrichedInputs {
        ue: ue.basename.clone(),
        gnb: gnb.basename.clone(),
        mme: mme.basename.clone(),
        ue_offset_ms: corr.ue_offset_ms,
        mme_offset_ms: corr.mme_offset_ms,
        event_count,
    };
    let mut text = String::new();
    writeln!(text, "{MAGIC}").map_err(|e| e.to_string())?;
    write_metadata(&mut text, gnb)?;
    writeln!(
        text,
        "{INPUTS_PREFIX} {}",
        serde_json::to_string(&inputs).map_err(|e| e.to_string())?
    )
    .map_err(|e| e.to_string())?;

    let mut singletons = 0usize;
    let mut ambiguous_count = 0usize;
    let mut feedback_links = 0usize;
    for (ordinal, row) in rows.iter().enumerate() {
        let mut parent_ids = row
            .parents
            .iter()
            .filter_map(|key| output_index.get(key).map(|index| (*index + 1) as u64))
            .collect::<Vec<_>>();
        parent_ids.sort_unstable();
        parent_ids.dedup();
        let mut feedback_ids = row
            .feedback
            .iter()
            .filter_map(|key| output_index.get(key).map(|index| (*index + 1) as u64))
            .collect::<Vec<_>>();
        feedback_ids.sort_unstable();
        feedback_ids.dedup();
        let prefix = EnrichedPrefix {
            source: captures[row.role].source,
            id: (ordinal + 1) as u64,
            t_ms: row
                .placement
                .checked_sub(first)
                .ok_or_else(|| "timeline placement underflow".to_owned())?,
            line: captures[row.role].events[row.index].line,
            ue_line: row.ue_line,
            mme_line: row.mme_line,
            hfn: row.hfn,
            parents: parent_ids,
            feedback_for: feedback_ids,
            ambiguous: row.ambiguous,
            ue_crc: row.ue_crc.clone(),
            ue_harq_tx: row.ue_harq_tx.clone(),
            gnb_addr: row.gnb_addr.clone(),
            mme_self_addr: None,
        };
        singletons += usize::from(prefix.ue_line.is_none() && prefix.mme_line.is_none());
        ambiguous_count += usize::from(prefix.ambiguous);
        feedback_links += prefix.feedback_for.len();
        write!(text, "{prefix} | {}", captures[row.role].raw_block(row.index)).map_err(|e| e.to_string())?;
        if !text.ends_with('\n') {
            text.push('\n');
        }
    }
    writeln!(text, "{END}").map_err(|e| e.to_string())?;

    decode(&text.lines().map(str::to_owned).collect::<Vec<_>>()).map_err(|e| e.message)?;
    let unresolved_radio_positions = corr
        .gnb_radio
        .iter()
        .zip(&corr.gnb_hfn)
        .chain(corr.ue_radio.iter().zip(&corr.ue_hfn))
        .filter(|(radio, hfn)| radio.is_some() && hfn.is_none())
        .count();
    let skipped_links = local.iter().map(|links| links.ambiguous).sum::<usize>()
        + upper_ambiguous
        + feedback_conflicts
        + conflicting_phy_edges;
    Ok(MergeResult {
        text,
        diagnostics: MergeDiagnostics {
            ul: corr.ul,
            dl: corr.dl,
            core: corr.core,
            ue_offset_ms: corr.ue_offset_ms,
            mme_offset_ms: corr.mme_offset_ms,
            phy_pairs,
            ngap_pairs,
            upper_pairs,
            output_events: event_count,
            singletons,
            ambiguous_observations: ambiguous_count,
            unresolved_radio_positions,
            skipped_links,
            feedback_links,
            ack_disagreements,
        },
    })
}

/// Merge three node captures into a validated enriched artifact.
///
/// # Errors
/// Returns a payload-free error when correlation, serialization, or output validation fails.
pub fn merge(gnb: &Capture, ue: &Capture, mme: &Capture, offsets: Offsets) -> Result<MergeResult, String> {
    let corr = correlate(gnb, ue, mme, offsets)?;
    merge_with_correlation(gnb, ue, mme, corr)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::Capture;
    use tramex_tools::interface::types::SourceLog;

    fn time(ms: i64) -> String {
        let day = ms.rem_euclid(86_400_000);
        format!(
            "{:02}:{:02}:{:02}.{:03}",
            day / 3_600_000,
            (day / 60_000) % 60,
            (day / 1000) % 60,
            day % 1000
        )
    }
    fn phy(direction: &str, ue: &str, frame: u16, slot: u8, channel: &str, ms: i64, tb: u32) -> String {
        format!(
            "{} [PHY] {} {} {} 479f {:>5}.{} {}: harq=0 prb=3 symb=0:14 k1=2 CW0: tb_len={} mod=2 rv_idx=0 crc=OK ack=1\n",
            time(ms),
            direction,
            ue,
            if ue == "019f" { "01" } else { "00" },
            frame,
            slot,
            channel,
            tb
        )
    }
    fn pdu(direction: &str, ms: i64, procedure: u8) -> String {
        format!(
            "{} [NGAP] {} 0080 003d 127.0.0.1:38412 Test message\n  0000  01 {:02x}\n  initiatingMessage: {{\n    procedureCode: {},\n    value: \"v{}\"\n  }}\n",
            time(ms),
            direction,
            procedure,
            procedure,
            procedure
        )
    }
    fn cell() -> &'static str {
        "# Cell 0x01: nr_arfcn=632628 pci=500 mode=TDD n_rb_dl=51 n_rb_ul=51 dl_mu=1 ul_mu=1\n"
    }

    #[test]
    fn bearer_tokens_accept_amarisoft_mode_suffixes() {
        for (text, expected) in [
            ("00:00:00.000 [RLC] UL 0001 00 SRB1/UM: data", "SRB1"),
            ("00:00:00.000 [PDCP] UL 0001 00 DRB2: data", "DRB2"),
        ] {
            let capture = Capture::parse(
                SourceLog::ENB,
                "x.log".into(),
                format!(
                    "{text}
"
                ),
            )
            .unwrap();
            assert_eq!(bearer_token(&capture.events[0].trace).as_deref(), Some(expected));
        }
    }

    #[test]
    fn merge_decode_roundtrip_collapses_exact_pairs() {
        let mut g = Vec::new();
        let mut u = Vec::new();
        let mut m = Vec::new();
        for i in 0..3u16 {
            let frame = i + 1;
            let base = 1000 + i64::from(i) * 10;
            g.push(phy("UL", "0001", frame, 0, "PUSCH", base, 100 + u32::from(i)));
            u.push(phy("UL", "019f", frame, 0, "PUSCH", base + 4, 100 + u32::from(i)));
            g.push(phy("DL", "0001", frame, 10, "PDSCH", base + 5, 200 + u32::from(i)));
            u.push(phy("DL", "019f", frame, 10, "PDSCH", base + 2, 200 + u32::from(i)));
            g.push(pdu("TO", 2000 + i64::from(i) * 10, i as u8 + 1));
            m.push(pdu("FROM", 2005 + i64::from(i) * 10, i as u8 + 1));
        }
        let gnb = Capture::parse(SourceLog::ENB, "g.log".into(), format!("{}{}", cell(), g.concat())).unwrap();
        let ue = Capture::parse(SourceLog::UE, "u.log".into(), format!("{}{}", cell(), u.concat())).unwrap();
        let mme = Capture::parse(SourceLog::MME, "m.log".into(), m.concat()).unwrap();
        let first = merge(&gnb, &ue, &mme, Offsets::default()).unwrap();
        let second = merge(&gnb, &ue, &mme, Offsets::default()).unwrap();
        assert_eq!(first.text, second.text);
        assert_eq!(first.diagnostics.phy_pairs, 6);
        assert_eq!(first.diagnostics.ngap_pairs, 3);
        assert_eq!(first.diagnostics.output_events, 9);
        assert!(first.text.contains(" ue_line="));
        assert!(first.text.contains(" mme_line="));
        assert_eq!(first.text.matches(" | 00:").count(), 9);
    }

    #[allow(clippy::too_many_arguments)]
    fn phy_full(
        direction: &str,
        ue: &str,
        frame: u16,
        slot: u8,
        channel: &str,
        ms: i64,
        tb: u32,
        k1: u16,
        crc: &str,
        ack: &str,
    ) -> String {
        format!(
            "{} [PHY] {} {} {} 479f {:>5}.{} {}: harq=0 prb=3 symb=0:14 k1={} CW0: tb_len={} mod=2 rv_idx=0 crc={} ack={}\n",
            time(ms),
            direction,
            ue,
            if ue == "019f" { "01" } else { "00" },
            frame,
            slot,
            channel,
            k1,
            tb,
            crc,
            ack
        )
    }

    fn unknown(ms: i64) -> String {
        format!("{} [XYZ] UNKNOWN core-only\n", time(ms))
    }

    fn rrc_container(ue: &str, ms: i64) -> String {
        format!(
            "{} [RRC] UL {} {} DCCH: Uplink information transfer\n  0000  10 01 02\n  message: {{\n    dedicatedNAS-Message '0102'H\n  }}\n",
            time(ms),
            ue,
            if ue == "019f" { "01" } else { "00" }
        )
    }

    fn nas(ms: i64, ue: &str) -> String {
        format!("{} [NAS] UL {} 5GMM: Test NAS\n  0000  01 02\n", time(ms), ue)
    }

    fn captures(g: Vec<String>, u: Vec<String>, m: Vec<String>) -> (Capture, Capture, Capture) {
        (
            Capture::parse(SourceLog::ENB, "g.log".into(), format!("{}{}", cell(), g.concat())).unwrap(),
            Capture::parse(SourceLog::UE, "u.log".into(), format!("{}{}", cell(), u.concat())).unwrap(),
            Capture::parse(SourceLog::MME, "m.log".into(), m.concat()).unwrap(),
        )
    }

    #[test]
    fn exact_upper_layers_collapse_only_with_proven_containment() {
        let g = vec![
            phy_full("UL", "0001", 1, 0, "PUSCH", 1000, 100, 2, "OK", "1"),
            rrc_container("0001", 1001),
            nas(1002, "0001"),
        ];
        let u = vec![
            nas(1000, "019f"),
            rrc_container("019f", 1001),
            phy_full("UL", "019f", 1, 0, "PUSCH", 1002, 100, 2, "OK", "1"),
        ];
        let (gnb, ue, mme) = captures(g, u, vec![unknown(3000)]);
        let result = merge(
            &gnb,
            &ue,
            &mme,
            Offsets {
                ue_ms: Some(0),
                mme_ms: Some(0),
            },
        )
        .unwrap();
        assert_eq!(result.diagnostics.upper_pairs, 2);
        assert_eq!(result.diagnostics.output_events, 4);
        for index in 0..gnb.events.len() {
            assert_eq!(result.text.matches(gnb.raw_block(index)).count(), 1);
        }
        assert_eq!(result.text.matches(" | 00:").count(), 4);
        assert_eq!(result.text.matches(" ue_line=").count(), 3);
        assert!(result.text.contains("line=2 ue_line=9"));
        assert!(result.text.contains("line=3 ue_line=4"));
        assert!(result.text.contains("line=8 ue_line=2"));
        assert!(result.text.contains("parents="));
        assert!(!result.text.contains("gnb_addr="));
    }

    #[test]
    fn harq_feedback_wraps_sfn_and_is_deterministic() {
        let make = |ue: &str, ul_crc: &str, ul_ack: &str| {
            vec![
                phy_full("DL", ue, 1023, 17, "PDSCH", 86_399_998, 201, 5, "OK", "1"),
                phy_full("DL", ue, 1023, 18, "PDSCH", 86_399_999, 202, 4, "OK", "1"),
                phy_full("DL", ue, 1023, 19, "PDSCH", 86_400_000, 203, 3, "OK", "1"),
                phy_full("UL", ue, 0, 2, "PUSCH", 86_400_002, 101, 2, ul_crc, ul_ack),
            ]
        };
        let mut ue_rows = make("019f", "OK", "011");
        ue_rows.push(unknown(2000));
        let (gnb, ue, mme) = captures(make("0001", "FAIL", "111"), ue_rows, vec![unknown(3000)]);
        let offsets = Offsets {
            ue_ms: Some(0),
            mme_ms: Some(0),
        };
        let first = merge(&gnb, &ue, &mme, offsets).unwrap();
        let second = merge(&gnb, &ue, &mme, offsets).unwrap();
        assert_eq!(first.text, second.text);
        assert_eq!(first.diagnostics.feedback_links, 3);
        let feedback_line = first.text.lines().find(|line| line.contains("feedback_for=")).unwrap();
        assert_eq!(feedback_line.matches(',').count(), 2);
        assert!(first.text.contains("crc=FAIL ack=111"));
        assert!(first.text.contains("ue_harq_tx=011"));
    }

    #[test]
    fn competing_feedback_view_is_omitted() {
        let g = vec![
            phy_full("DL", "0001", 1, 10, "PDSCH", 1000, 201, 2, "OK", "1"),
            phy_full("UL", "0001", 1, 12, "PUSCH", 1002, 101, 2, "FAIL", "111"),
        ];
        let mut u = vec![
            phy_full("DL", "019f", 1, 10, "PDSCH", 1000, 201, 2, "OK", "1"),
            phy_full("UL", "019f", 1, 12, "PUSCH", 1002, 102, 2, "OK", "011"),
        ];
        let (gnb, ue, mme) = captures(g, u.clone(), vec![unknown(3000)]);
        let offsets = Offsets {
            ue_ms: Some(0),
            mme_ms: Some(0),
        };
        let result = merge(&gnb, &ue, &mme, offsets).unwrap();
        assert_eq!(result.diagnostics.feedback_links, 0);
        assert!(result.diagnostics.skipped_links > 0);

        u[1] = phy_full("UL", "019f", 1, 12, "PUSCH", 1002, 101, 2, "OK", "011");
        let g = vec![
            phy_full("DL", "0001", 1, 10, "PDSCH", 1000, 201, 2, "OK", "1"),
            phy_full("UL", "0001", 1, 12, "PUSCH", 1002, 101, 2, "FAIL", "111"),
        ];
        let (gnb, ue, mme) = captures(g, u, vec![unknown(3000)]);
        let result = merge(&gnb, &ue, &mme, offsets).unwrap();
        assert_eq!(result.diagnostics.feedback_links, 1);
    }

    fn ngap_nas_parent(direction: &str, first_id: &str, second_id: &str, ms: i64) -> String {
        format!(
            "{} [NGAP] {} {} {} 127.0.0.1:38412 Uplink NAS transport\n  0000  20 01 02\n  initiatingMessage: {{\n    procedureCode: 1,\n    value: {{\n      {{\n        id: id-NAS-PDU,\n        criticality: ignore,\n        value: '0102'H\n      }}\n    }}\n  }}\n",
            time(ms),
            direction,
            first_id,
            second_id
        )
    }

    #[test]
    fn mme_nas_collapses_through_matched_ngap_and_endpoint_is_proven() {
        let g = vec![nas(999, "0048"), ngap_nas_parent("TO", "0080", "0048", 1000)];
        let m = vec![ngap_nas_parent("FROM", "0080", "0048", 1000), nas(1001, "0080")];
        let (gnb, ue, mme) = captures(g, vec![unknown(2000)], m);
        let result = merge(
            &gnb,
            &ue,
            &mme,
            Offsets {
                ue_ms: Some(0),
                mme_ms: Some(0),
            },
        )
        .unwrap();
        assert_eq!(result.diagnostics.ngap_pairs, 1);
        assert_eq!(result.diagnostics.upper_pairs, 1);
        assert_eq!(result.text.matches(" mme_line=").count(), 2);
        assert!(result.text.contains("gnb_addr=127.0.0.1:38412"));
        assert!(!result.text.contains("mme_self_addr="));
    }

    fn rrc_outer_container(ue: &str, ms: i64) -> String {
        format!(
            "{} [RRC] UL {} {} DCCH: Uplink information transfer
  0000  10 aa 01 02
  message: {{
    dedicatedNAS-Message 'aa0102'H
  }}
",
            time(ms),
            ue,
            if ue == "019f" { "01" } else { "00" }
        )
    }

    fn outer_nas(ms: i64, ue: &str) -> String {
        format!(
            "{} [NAS] UL {} 5GMM: Outer NAS
  0000  aa 01 02
  NAS message container:
  0000  01 02
",
            time(ms),
            ue
        )
    }

    #[test]
    fn nested_nas_collapses_only_after_exact_outer_nas_is_matched() {
        let g = vec![
            phy_full("UL", "0001", 1, 0, "PUSCH", 1000, 100, 2, "OK", "1"),
            rrc_outer_container("0001", 1001),
            outer_nas(1002, "0001"),
            nas(1003, "0001"),
        ];
        let u = vec![
            nas(1000, "019f"),
            outer_nas(1001, "019f"),
            rrc_outer_container("019f", 1002),
            phy_full("UL", "019f", 1, 0, "PUSCH", 1003, 100, 2, "OK", "1"),
        ];
        let (gnb, ue, mme) = captures(g, u, vec![unknown(3000)]);
        let result = merge(
            &gnb,
            &ue,
            &mme,
            Offsets {
                ue_ms: Some(0),
                mme_ms: Some(0),
            },
        )
        .unwrap();
        assert_eq!(result.diagnostics.upper_pairs, 3);
        assert!(result.text.contains("parents="));
    }

    #[test]
    fn receiver_crc_failure_keeps_phy_pair_but_blocks_upper_delivery_collapse() {
        let g = vec![
            phy_full("UL", "0001", 1, 0, "PUSCH", 1000, 100, 2, "FAIL", "1"),
            rrc_container("0001", 1001),
            nas(1002, "0001"),
        ];
        let u = vec![
            nas(1000, "019f"),
            rrc_container("019f", 1001),
            phy_full("UL", "019f", 1, 0, "PUSCH", 1002, 100, 2, "OK", "1"),
        ];
        let (gnb, ue, mme) = captures(g, u, vec![unknown(3000)]);
        let result = merge(
            &gnb,
            &ue,
            &mme,
            Offsets {
                ue_ms: Some(0),
                mme_ms: Some(0),
            },
        )
        .unwrap();
        assert_eq!(result.diagnostics.phy_pairs, 1);
        assert_eq!(result.diagnostics.upper_pairs, 0);
        assert!(result.diagnostics.skipped_links > 0);
        assert!(result.text.contains("crc=FAIL"));
    }

    #[test]
    fn different_upper_payload_is_not_collapsed() {
        let g = vec![
            phy_full("UL", "0001", 1, 0, "PUSCH", 1000, 100, 2, "OK", "1"),
            rrc_container("0001", 1001),
            nas(1002, "0001"),
        ];
        let u = vec![
            nas(1000, "019f"),
            rrc_container("019f", 1001).replace("10 01 02", "11 01 02"),
            phy_full("UL", "019f", 1, 0, "PUSCH", 1002, 100, 2, "OK", "1"),
        ];
        let (gnb, ue, mme) = captures(g, u, vec![unknown(3000)]);
        let result = merge(
            &gnb,
            &ue,
            &mme,
            Offsets {
                ue_ms: Some(0),
                mme_ms: Some(0),
            },
        )
        .unwrap();
        assert_eq!(result.diagnostics.upper_pairs, 0);
        assert_eq!(result.text.matches(" ue_line=").count(), 1);
    }

    fn mac_row(ue: &str, ms: i64) -> String {
        format!(
            "{} [MAC] UL {} {} MAC PDU\n  0000  aa bb\n",
            time(ms),
            ue,
            if ue == "019f" { "01" } else { "00" }
        )
    }

    #[test]
    fn duplicated_upper_payload_choice_is_ambiguous_not_collapsed() {
        let g = vec![
            phy_full("UL", "0001", 1, 0, "PUSCH", 1000, 100, 2, "OK", "1"),
            mac_row("0001", 1001),
            mac_row("0001", 1002),
        ];
        let u = vec![
            mac_row("019f", 1000),
            mac_row("019f", 1001),
            phy_full("UL", "019f", 1, 0, "PUSCH", 1002, 100, 2, "OK", "1"),
        ];
        let (gnb, ue, mme) = captures(g, u, vec![unknown(3000)]);
        let result = merge(
            &gnb,
            &ue,
            &mme,
            Offsets {
                ue_ms: Some(0),
                mme_ms: Some(0),
            },
        )
        .unwrap();
        assert_eq!(result.diagnostics.upper_pairs, 0);
        assert!(result.diagnostics.skipped_links > 0);
        assert_eq!(result.text.matches(" ue_line=").count(), 1);
    }

    #[test]
    fn cross_source_feedback_uses_paired_gnb_pdsch_provenance() {
        let g = vec![phy_full("DL", "0001", 1, 10, "PDSCH", 1000, 201, 2, "OK", "1")];
        let u = vec![
            phy_full("DL", "019f", 1, 10, "PDSCH", 1000, 201, 2, "OK", "1"),
            phy_full("UL", "019f", 1, 12, "PUSCH", 1002, 101, 2, "OK", "011"),
        ];
        let (gnb, ue, mme) = captures(g, u, vec![unknown(3000)]);
        let result = merge(
            &gnb,
            &ue,
            &mme,
            Offsets {
                ue_ms: Some(0),
                mme_ms: Some(0),
            },
        )
        .unwrap();
        assert_eq!(result.diagnostics.feedback_links, 1);
        assert!(
            result
                .text
                .lines()
                .any(|line| line.starts_with("UE ") && line.contains("feedback_for="))
        );
    }

    #[test]
    fn source_only_feedback_is_retained() {
        let g = vec![
            phy_full("DL", "0001", 1, 10, "PDSCH", 1000, 201, 2, "OK", "1"),
            phy_full("UL", "0001", 1, 12, "PUSCH", 1002, 101, 2, "FAIL", "111"),
        ];
        let (gnb, ue, mme) = captures(g, vec![unknown(2000)], vec![unknown(3000)]);
        let result = merge(
            &gnb,
            &ue,
            &mme,
            Offsets {
                ue_ms: Some(0),
                mme_ms: Some(0),
            },
        )
        .unwrap();
        assert_eq!(result.diagnostics.feedback_links, 1);
    }
}
