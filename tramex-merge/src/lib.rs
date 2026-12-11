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

mod capture;
mod phy;

use std::fmt;
use std::path::Path;

use tramex_tools::interface::interface_file::merged::MARKER;

use capture::{Node, Row, read_rows};
use phy::{PhyRow, extra_fields, find_anchors, place_on_radio_grid};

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
    /// UE↔gNB Anchors per channel, by channel name
    pub anchors_per_channel: Vec<(String, usize)>,
    /// Anchors whose UE row was placed by the gNB order against the UE Capture order
    pub crossing_anchors: usize,
    /// PHY rows left unmerged because their signature is not unique on one side
    pub ambiguous_rows: usize,
}

impl fmt::Display for MergeReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "rows: gnb={} ue={} mme={}", self.gnb_rows, self.ue_rows, self.mme_rows)?;
        writeln!(f, "offsets: ue={} ms, mme={} ms", self.ue_offset_ms, self.mme_offset_ms)?;
        let anchors: Vec<String> = self
            .anchors_per_channel
            .iter()
            .map(|(channel, count)| format!("{channel}={count}"))
            .collect();
        writeln!(
            f,
            "ue-gnb anchors: {}",
            if anchors.is_empty() {
                "none".to_string()
            } else {
                anchors.join(" ")
            }
        )?;
        write!(
            f,
            "crossing anchors (gNB order kept): {}, ambiguous PHY rows left unmerged: {}",
            self.crossing_anchors, self.ambiguous_rows
        )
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

/// Where each row of a Capture goes in the Backbone: `Some(j)` inserts it just
/// before Backbone row `j` (or at the end when `j` is the Backbone length), `None`
/// means the row is one side of an Anchor and is written as a Merged row.
///
/// Rows between two Anchors keep their Capture order and stay after the Anchor
/// they follow in that order; within those limits they go by corrected time, never
/// past the next Anchor of the Backbone. `anchors` are (Backbone row, row) pairs.
fn insertion_points(backbone: &[Row], rows: &[Row], anchors: &[(usize, usize)]) -> Vec<Option<usize>> {
    let mut anchor_of_row = vec![None; rows.len()];
    for (backbone_idx, row_idx) in anchors {
        anchor_of_row[*row_idx] = Some(*backbone_idx);
    }
    let mut anchored: Vec<usize> = anchors.iter().map(|(backbone_idx, _)| *backbone_idx).collect();
    anchored.sort_unstable();
    let next_anchor_after = |idx: Option<usize>| -> usize {
        let from = idx.map_or(0, |idx| idx + 1);
        anchored[anchored.partition_point(|anchor| *anchor < from)..]
            .first()
            .copied()
            .unwrap_or(backbone.len())
    };
    let (mut low, mut high) = (0, next_anchor_after(None));
    rows.iter()
        .zip(anchor_of_row)
        .map(|(row, anchor)| {
            if let Some(backbone_idx) = anchor {
                (low, high) = (backbone_idx + 1, next_anchor_after(Some(backbone_idx)));
                return None;
            }
            // Ties go to the Backbone row (tie-break order GNB, UE, MME).
            let offset = backbone[low..high].partition_point(|other| other.corrected_ms <= row.corrected_ms);
            Some(low + offset)
        })
        .collect()
}

/// Number of Anchors whose UE row comes before the UE row of an Anchor earlier in
/// the Backbone: there the gNB order wins over the UE Capture order
fn crossing_anchors(anchors: &[(usize, usize)]) -> usize {
    let mut latest_ue_row = None;
    anchors
        .iter()
        .filter(|(_, ue_row)| {
            let crosses = latest_ue_row.is_some_and(|latest| *ue_row < latest);
            latest_ue_row = latest_ue_row.max(Some(*ue_row));
            crosses
        })
        .count()
}

/// Append one block, with its header prefixed by `prefix`
fn write_block(text: &mut String, prefix: &str, lines: &[&str], row: &Row) {
    text.push_str(prefix);
    text.push_str(" | ");
    text.push_str(lines[row.lines.start]);
    text.push('\n');
    for line in &lines[row.lines.start + 1..row.lines.end] {
        text.push_str(line);
        text.push('\n');
    }
}

/// Prefix of a row: its Node, its line and, for PHY rows, its SFN epoch
fn prefix(row: &Row, phy: Option<&PhyRow<'_>>) -> String {
    let mut prefix = format!("{} line={}", row.node.label(), row.line());
    if let Some(phy) = phy {
        prefix.push_str(&format!(" hfn={}", phy.hfn));
    }
    prefix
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
    let [gnb_lines, ue_lines, mme_lines] = &captures;
    let gnb_rows = read_rows(Node::Gnb, gnb_lines, 0)?;
    let ue_rows = read_rows(Node::Ue, ue_lines, options.ue_offset_ms)?;
    let mme_rows = read_rows(Node::Mme, mme_lines, options.mme_offset_ms)?;

    let [gnb_phy, ue_phy] = <[_; 2]>::try_from(place_on_radio_grid(&[(&gnb_rows, gnb_lines), (&ue_rows, ue_lines)]))
        .unwrap_or_else(|_| unreachable!("one result per Capture"));
    let anchors = find_anchors(&gnb_phy, &ue_phy);
    let mut ue_of_gnb = vec![None; gnb_rows.len()];
    for (gnb_idx, ue_idx) in &anchors.pairs {
        ue_of_gnb[*gnb_idx] = Some(*ue_idx);
    }

    // Rows of the other Captures, grouped by the Backbone row they go before
    let mut inserted: Vec<Vec<(&Row, Option<&PhyRow<'_>>)>> = vec![Vec::new(); gnb_rows.len() + 1];
    let ue_points = insertion_points(&gnb_rows, &ue_rows, &anchors.pairs);
    let mme_points = insertion_points(&gnb_rows, &mme_rows, &[]);
    for (idx, point) in ue_points.into_iter().enumerate() {
        if let Some(point) = point {
            inserted[point].push((&ue_rows[idx], ue_phy[idx].as_ref()));
        }
    }
    for (row, point) in mme_rows.iter().zip(mme_points) {
        if let Some(point) = point {
            inserted[point].push((row, None));
        }
    }

    let inputs = serde_json::json!({
        "ue": basename(ue.name),
        "gnb": basename(gnb.name),
        "mme": basename(mme.name),
        "ue_offset_ms": options.ue_offset_ms,
        "mme_offset_ms": options.mme_offset_ms,
    });
    let mut text = format!("{MARKER}\n# Tramex-Inputs: {inputs}\n");
    for line in gnb_lines.iter().take_while(|line| line.starts_with('#')) {
        if is_radio_comment(line) {
            text.push_str(line);
            text.push('\n');
        }
    }
    for (gnb_idx, group) in inserted.iter_mut().enumerate() {
        group.sort_by_key(|(row, _)| (row.corrected_ms, row.node, row.lines.start));
        for (row, phy) in group.iter() {
            write_block(&mut text, &prefix(row, *phy), &captures[row.node as usize], row);
        }
        let Some(gnb_row) = gnb_rows.get(gnb_idx) else {
            break;
        };
        let gnb_phy_row = gnb_phy[gnb_idx].as_ref();
        let mut gnb_prefix = format!("{} line={}", gnb_row.node.label(), gnb_row.line());
        match (ue_of_gnb[gnb_idx], gnb_phy_row) {
            (Some(ue_idx), Some(gnb_phy_row)) => {
                gnb_prefix.push_str(&format!(" ue_line={} hfn={}", ue_rows[ue_idx].line(), gnb_phy_row.hfn));
                if let Some(ue_phy_row) = &ue_phy[ue_idx] {
                    for (key, value) in extra_fields(&gnb_phy_row.header, &ue_phy_row.header) {
                        gnb_prefix.push_str(&format!(" ue_{key}={value}"));
                    }
                }
            }
            _ => gnb_prefix = prefix(gnb_row, gnb_phy_row),
        }
        write_block(&mut text, &gnb_prefix, gnb_lines, gnb_row);
    }

    let report = MergeReport {
        ue_rows: ue_rows.len(),
        gnb_rows: gnb_rows.len(),
        mme_rows: mme_rows.len(),
        ue_offset_ms: options.ue_offset_ms,
        mme_offset_ms: options.mme_offset_ms,
        anchors_per_channel: anchors.per_channel,
        crossing_anchors: crossing_anchors(&anchors.pairs),
        ambiguous_rows: anchors.ambiguous_rows,
    };
    Ok(MergeOutput { text, report })
}
