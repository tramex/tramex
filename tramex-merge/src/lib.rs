//! Merge a UE, a gNB and a core Capture into one Tramex merged log.
//!
//! The gNB Capture is the Backbone: its Capture order is the order of the
//! merged log. UE and core rows are interleaved by corrected timestamp, each
//! in its own Capture order. Every row header gets a `NODE line=<n> | ` prefix
//! and the original blocks are otherwise copied unchanged.
#![deny(
    missing_docs,
    clippy::all,
    clippy::missing_docs_in_private_items,
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::cargo
)]
#![allow(clippy::multiple_crate_versions)]

use std::fmt;
use std::ops::Range;
use std::path::Path;

use tramex_tools::interface::interface_file::file_index::{block_ranges_by, starts_with_timestamp};
use tramex_tools::interface::interface_file::merged::{MARKER, node_label};
use tramex_tools::interface::types::SourceLog;

/// One input Capture: its file name (basename only is written) and its text.
#[derive(Debug, Clone, Copy)]
pub struct CaptureInput<'a> {
    /// File name of the Capture
    pub name: &'a str,
    /// Full text of the Capture
    pub text: &'a str,
}

/// Merge options
#[derive(Debug, Clone, Copy, Default)]
pub struct MergeOptions {
    /// Added to every UE timestamp, in milliseconds
    pub ue_offset_ms: i64,
    /// Added to every core timestamp, in milliseconds
    pub mme_offset_ms: i64,
}

/// What the merge did, printed on stderr by the CLI
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergeReport {
    /// Rows taken from the UE Capture
    pub ue_rows: usize,
    /// Rows taken from the gNB Capture
    pub gnb_rows: usize,
    /// Rows taken from the core Capture
    pub mme_rows: usize,
    /// UE offset applied, in milliseconds
    pub ue_offset_ms: i64,
    /// Core offset applied, in milliseconds
    pub mme_offset_ms: i64,
}

impl fmt::Display for MergeReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "rows: gnb={} ue={} mme={}", self.gnb_rows, self.ue_rows, self.mme_rows)?;
        write!(f, "offsets: ue={} ms, mme={} ms", self.ue_offset_ms, self.mme_offset_ms)
    }
}

/// Result of a merge
#[derive(Debug, Clone)]
pub struct MergeOutput {
    /// Merged log text
    pub text: String,
    /// What the merge did
    pub report: MergeReport,
}

/// Why a merge failed
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeError {
    /// A line is neither a comment nor part of a row starting with a valid `HH:MM:SS.mmm` timestamp
    UnreadableLine {
        /// Node label of the Capture
        node: &'static str,
        /// One-based line in the Capture
        line: usize,
    },
}

impl fmt::Display for MergeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MergeError::UnreadableLine { node, line } => {
                write!(f, "{node} capture, line {line}: not part of a timestamped log row")
            }
        }
    }
}

impl std::error::Error for MergeError {}

/// One day, in milliseconds
const DAY_MS: i64 = 86_400_000;

/// The three Nodes; the order of the variants is the tie-break order (GNB, UE, MME)
/// and their value indexes the Captures in [`merge`]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Node {
    /// The gNB: its Capture is the Backbone
    Gnb,
    /// The UE
    Ue,
    /// The core
    Mme,
}

impl Node {
    /// Prefix label of the Node, shared with the merged-log reader
    fn label(self) -> &'static str {
        node_label(match self {
            Node::Gnb => SourceLog::ENB,
            Node::Ue => SourceLog::UE,
            Node::Mme => SourceLog::MME,
        })
    }
}

/// One block of a Capture, placed on the corrected timeline
struct Row {
    /// Corrected time in milliseconds, kept nondecreasing within its Capture
    corrected_ms: i64,
    /// Node whose Capture holds the block
    node: Node,
    /// Zero-based line range of the block in its Capture (header first)
    lines: Range<usize>,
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

/// Place every block of one Capture on the corrected timeline
///
/// # Errors
///
/// Fails on a line that is neither a comment nor part of a timestamped row
fn read_rows(node: Node, lines: &[&str], offset_ms: i64) -> Result<Vec<Row>, MergeError> {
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
        last_ms = last_ms.max(raw + day_ms + offset_ms);
        rows.push(Row {
            corrected_ms: last_ms,
            node,
            lines: range,
        });
    }
    Ok(rows)
}

/// File name of a Capture without its folders
fn basename(name: &str) -> &str {
    Path::new(name).file_name().and_then(|name| name.to_str()).unwrap_or(name)
}

/// gNB header comments that describe the radio cell and the gNB itself
fn is_radio_comment(line: &str) -> bool {
    ["# lteenb version", "# Cell", "# SSB:"]
        .iter()
        .any(|prefix| line.starts_with(prefix))
}

/// Merge the three Captures.
///
/// # Errors
///
/// Fails when a Capture cannot be read as an Amarisoft log.
pub fn merge(
    ue: CaptureInput<'_>,
    gnb: CaptureInput<'_>,
    mme: CaptureInput<'_>,
    options: &MergeOptions,
) -> Result<MergeOutput, MergeError> {
    let captures: [Vec<&str>; 3] = [
        gnb.text.lines().collect(),
        ue.text.lines().collect(),
        mme.text.lines().collect(),
    ];

    let mut rows = read_rows(Node::Gnb, &captures[Node::Gnb as usize], 0)?;
    let gnb_rows = rows.len();
    let ue_rows = read_rows(Node::Ue, &captures[Node::Ue as usize], options.ue_offset_ms)?;
    let mme_rows = read_rows(Node::Mme, &captures[Node::Mme as usize], options.mme_offset_ms)?;
    let report = MergeReport {
        ue_rows: ue_rows.len(),
        gnb_rows,
        mme_rows: mme_rows.len(),
        ue_offset_ms: options.ue_offset_ms,
        mme_offset_ms: options.mme_offset_ms,
    };
    rows.extend(ue_rows);
    rows.extend(mme_rows);
    // Keys are nondecreasing within each Capture, so this keeps every Capture order.
    rows.sort_by_key(|row| (row.corrected_ms, row.node, row.lines.start));

    let inputs = serde_json::json!({
        "ue": basename(ue.name),
        "gnb": basename(gnb.name),
        "mme": basename(mme.name),
        "ue_offset_ms": options.ue_offset_ms,
        "mme_offset_ms": options.mme_offset_ms,
    });
    let mut text = format!("{MARKER}\n# Tramex-Inputs: {inputs}\n");
    for line in captures[0].iter().take_while(|line| line.starts_with('#')) {
        if is_radio_comment(line) {
            text.push_str(line);
            text.push('\n');
        }
    }
    for row in &rows {
        let lines = &captures[row.node as usize];
        let header = row.lines.start;
        text.push_str(&format!("{} line={} | {}\n", row.node.label(), header + 1, lines[header]));
        for line in &lines[header + 1..row.lines.end] {
            text.push_str(line);
            text.push('\n');
        }
    }
    Ok(MergeOutput { text, report })
}
