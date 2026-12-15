//! Reading one Capture: its rows and their place on the corrected timeline.

use std::ops::Range;

use tramex_tools::interface::interface_file::file_index::{block_ranges_by, starts_with_timestamp};
use tramex_tools::interface::interface_file::merged::node_label;
use tramex_tools::interface::types::SourceLog;

use crate::MergeError;

/// One day, in milliseconds
const DAY_MS: i64 = 86_400_000;

/// The three Nodes; the order of the variants is the tie-break order (GNB, UE, MME)
/// and their value indexes the Captures in [`crate::merge`]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Node {
    /// The gNB: its Capture is the Backbone
    Gnb,
    /// The UE
    Ue,
    /// The core
    Mme,
}

impl Node {
    /// Prefix of the fields a Merged row takes from this Node (`ue_line=`, `mme_<key>=`)
    pub(crate) fn field_prefix(self) -> &'static str {
        match self {
            Node::Gnb => "gnb",
            Node::Ue => "ue",
            Node::Mme => "mme",
        }
    }

    /// Prefix label of the Node, shared with the merged-log reader
    pub(crate) fn label(self) -> &'static str {
        node_label(match self {
            Node::Gnb => SourceLog::ENB,
            Node::Ue => SourceLog::UE,
            Node::Mme => SourceLog::MME,
        })
    }
}

/// One block of a Capture, placed on the corrected timeline
pub(crate) struct Row {
    /// Corrected time in milliseconds, kept nondecreasing within its Capture
    pub(crate) corrected_ms: i64,
    /// Node whose Capture holds the block
    pub(crate) node: Node,
    /// Zero-based line range of the block in its Capture (header first)
    pub(crate) lines: Range<usize>,
}

impl Row {
    /// One-based line of the header in its Capture
    pub(crate) fn line(&self) -> usize {
        self.lines.start + 1
    }
}

/// Parse `HH:MM:SS.mmm` at the start of a header line, in milliseconds
fn header_time_ms(header: &str) -> Option<i64> {
    let time = header.split_whitespace().next()?;
    let (hms, millis) = time.split_once('.')?;
    let mut parts = hms.split(':');
    let mut field = |max: i64| -> Option<i64> {
        let part = parts.next()?;
        if part.len() != 2 {
            return None;
        }
        part.parse::<i64>().ok().filter(|value| *value < max)
    };
    let (hours, minutes, seconds) = (field(24)?, field(60)?, field(61)?);
    if parts.next().is_some() || millis.len() != 3 {
        return None;
    }
    let millis: i64 = millis.parse().ok()?;
    Some(((hours * 60 + minutes) * 60 + seconds) * 1000 + millis)
}

/// Place every block of one Capture on its own clock, unrolled past midnight
/// (the clock offset is added later)
///
/// # Errors
///
/// Fails on a line that is neither a comment nor part of a timestamped row
pub(crate) fn read_rows(node: Node, lines: &[&str]) -> Result<Vec<Row>, MergeError> {
    let mut rows = Vec::new();
    let mut day_ms = 0;
    let mut previous_raw: Option<i64> = None;
    let mut last_ms = i64::MIN;
    let ranges = block_ranges_by(lines, starts_with_timestamp);
    let first_row = ranges.first().map_or(lines.len(), |range| range.start);
    if let Some(stray) = lines[..first_row]
        .iter()
        .position(|line| !line.starts_with('#') && !line.trim().is_empty())
    {
        return Err(MergeError::UnreadableLine {
            node: node.label(),
            line: stray + 1,
        });
    }
    for range in ranges {
        let raw = header_time_ms(lines[range.start]).ok_or(MergeError::UnreadableLine {
            node: node.label(),
            line: range.start + 1,
        })?;
        // A jump back of more than half a day is a midnight rollover, not log jitter.
        if previous_raw.is_some_and(|previous| raw < previous - DAY_MS / 2) {
            day_ms += DAY_MS;
        }
        previous_raw = Some(raw);
        // Small backward steps are logging jitter: keep the Capture's own order.
        last_ms = last_ms.max(raw + day_ms);
        rows.push(Row {
            corrected_ms: last_ms,
            node,
            lines: range,
        });
    }
    Ok(rows)
}
