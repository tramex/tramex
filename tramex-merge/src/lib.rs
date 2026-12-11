//! Merge a UE, a gNB and a core Capture into one Tramex merged log.
//!
//! The gNB Capture is the Backbone: its Capture order is the order of the
//! merged log. The UE clock offset is estimated from the PHY rows unless given,
//! the gNB header must describe its cell, and a UE header that describes one
//! must describe the same cell. A PDSCH, PUSCH,
//! PDCCH, PUCCH or PRACH logged by both the UE and the gNB is an Anchor and
//! becomes one Merged row: the gNB block, with `ue_line=` and the UE header fields
//! the gNB lacks or reports differently (`ue_<key>=`). Other UE and core rows are
//! placed between gNB rows by corrected timestamp, each in its own Capture order,
//! and UE rows never move past the next Anchor. Every row header gets a
//! `NODE line=<n> … | ` prefix (`hfn=` on PHY rows: the SFN epoch); the original
//! blocks are otherwise copied unchanged.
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
mod cell;
mod phy;

use std::fmt;
use std::path::Path;

use tramex_tools::interface::interface_file::merged::MARKER;

use capture::{Node, Row, read_rows};
use phy::{Anchor, PhyRow, estimate_offset, extra_fields, find_anchors, place_on_radio_grid};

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
    /// Added to every UE timestamp, in milliseconds; estimated from the PHY rows
    /// when `None`
    pub ue_offset_ms: Option<i64>,
    /// Added to every core timestamp, in milliseconds
    pub mme_offset_ms: i64,
}

/// Where a clock offset came from
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OffsetProvenance {
    /// The Capture has no rows: there is nothing to align
    #[default]
    NotNeeded,
    /// Given by the user
    Manual,
    /// Worked out from rows both Nodes logged
    Estimated {
        /// Rows whose time difference supports the offset
        supporting_rows: usize,
    },
}

impl fmt::Display for OffsetProvenance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OffsetProvenance::NotNeeded => write!(f, "no rows"),
            OffsetProvenance::Manual => write!(f, "manual"),
            OffsetProvenance::Estimated { supporting_rows } => write!(f, "estimated from {supporting_rows} rows"),
        }
    }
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
    /// Where the UE offset came from
    pub ue_offset: OffsetProvenance,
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
        writeln!(
            f,
            "offsets: ue={} ms ({}), mme={} ms",
            self.ue_offset_ms, self.ue_offset, self.mme_offset_ms
        )?;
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
    /// The gNB Capture's header does not describe its cell
    MissingCell {
        /// The value it lacks
        missing: &'static str,
    },
    /// The UE and gNB Captures do not describe the same supported cell
    DifferentCells {
        /// What differs
        reason: String,
    },
    /// Two Captures cannot be put on one timeline
    NoClockOffset {
        /// The two Nodes, such as `UE↔gNB`
        link: &'static str,
        /// What the estimate found
        reason: String,
        /// Option that sets the offset by hand
        option: &'static str,
    },
}

impl fmt::Display for MergeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MergeError::UnreadableLine { node, line } => {
                write!(f, "{node} capture, line {line}: not part of a timestamped log row")
            }
            MergeError::MissingCell { missing } => write!(
                f,
                "gNB capture: its header does not give the cell's {missing} (\"# Cell\" or \"# Metadata:\" line)"
            ),
            MergeError::DifferentCells { reason } => write!(f, "UE and gNB captures do not match: {reason}"),
            MergeError::NoClockOffset { link, reason, option } => {
                write!(f, "{link}: no reliable clock offset ({reason}); set it with {option}")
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
/// means the row is the UE side of an Anchor and is written in its Merged row.
///
/// Rows between two Anchors keep their Capture order and stay after the Anchor
/// they follow in that order; within those limits they go by corrected time, never
/// past the next Anchor of the Backbone. Without Anchors, rows go by time only.
fn insertion_points(backbone: &[Row], rows: &[Row], anchors: &[Anchor]) -> Vec<Option<usize>> {
    let mut anchor_of_row = vec![None; rows.len()];
    for anchor in anchors {
        anchor_of_row[anchor.ue] = Some(anchor.gnb);
    }
    let mut anchored: Vec<usize> = anchors.iter().map(|anchor| anchor.gnb).collect();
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

/// Prefix of a row: its Node, its line, the line of its UE counterpart for a
/// Merged row and, for PHY rows, its SFN epoch
fn prefix(row: &Row, ue_counterpart: Option<&Row>, phy: Option<&PhyRow<'_>>) -> String {
    let mut prefix = format!("{} line={}", row.node.label(), row.line());
    if let Some(ue_row) = ue_counterpart {
        prefix.push_str(&format!(" ue_line={}", ue_row.line()));
    }
    if let Some(phy) = phy {
        prefix.push_str(&format!(" hfn={}", phy.hfn));
    }
    prefix
}

/// Put rows on the gNB clock by adding a clock offset
fn shift(rows: &mut [Row], offset_ms: i64) {
    for row in rows {
        row.corrected_ms += offset_ms;
    }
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
    let gnb_rows = read_rows(Node::Gnb, gnb_lines)?;
    let mut ue_rows = read_rows(Node::Ue, ue_lines)?;
    let mut mme_rows = read_rows(Node::Mme, mme_lines)?;
    cell::check_same_cell(ue_lines, gnb_lines)?;
    let (ue_offset_ms, ue_offset) = match options.ue_offset_ms {
        Some(offset_ms) => (offset_ms, OffsetProvenance::Manual),
        None if ue_rows.is_empty() => (0, OffsetProvenance::NotNeeded),
        None => {
            let estimate = estimate_offset((&gnb_rows, gnb_lines), (&ue_rows, ue_lines)).map_err(|reason| {
                MergeError::NoClockOffset {
                    link: "UE↔gNB",
                    reason,
                    option: "--ue-offset-ms",
                }
            })?;
            (
                estimate.offset_ms,
                OffsetProvenance::Estimated {
                    supporting_rows: estimate.supporting_rows,
                },
            )
        }
    };
    shift(&mut ue_rows, ue_offset_ms);
    shift(&mut mme_rows, options.mme_offset_ms);

    let (gnb_phy, ue_phy) = place_on_radio_grid((&gnb_rows, gnb_lines), (&ue_rows, ue_lines));
    let anchors = find_anchors(&gnb_phy, &ue_phy);
    let ue_of_gnb = anchors.ue_of_gnb(gnb_rows.len());

    // UE and core rows, grouped by the Backbone row they go before
    let mut before_backbone_row: Vec<Vec<(&Row, Option<&PhyRow<'_>>)>> = vec![Vec::new(); gnb_rows.len() + 1];
    let ue_rows_placed =
        ue_rows
            .iter()
            .zip(ue_phy.iter().map(Option::as_ref))
            .zip(insertion_points(&gnb_rows, &ue_rows, &anchors.pairs));
    let mme_rows_placed = mme_rows
        .iter()
        .zip(std::iter::repeat(None))
        .zip(insertion_points(&gnb_rows, &mme_rows, &[]));
    for ((row, phy), point) in ue_rows_placed.chain(mme_rows_placed) {
        if let Some(point) = point {
            before_backbone_row[point].push((row, phy));
        }
    }

    let inputs = serde_json::json!({
        "ue": basename(ue.name),
        "gnb": basename(gnb.name),
        "mme": basename(mme.name),
        "ue_offset_ms": ue_offset_ms,
        "mme_offset_ms": options.mme_offset_ms,
    });
    let mut text = format!("{MARKER}\n# Tramex-Inputs: {inputs}\n");
    for line in gnb_lines.iter().take_while(|line| line.starts_with('#')) {
        if is_radio_comment(line) {
            text.push_str(line);
            text.push('\n');
        }
    }
    for (gnb_idx, group) in before_backbone_row.iter_mut().enumerate() {
        group.sort_by_key(|(row, _)| (row.corrected_ms, row.node, row.lines.start));
        for (row, phy) in group.iter() {
            write_block(&mut text, &prefix(row, None, *phy), &captures[row.node as usize], row);
        }
        let Some(gnb_row) = gnb_rows.get(gnb_idx) else {
            break;
        };
        let gnb_phy_row = gnb_phy[gnb_idx].as_ref();
        let ue_phy_row = ue_of_gnb[gnb_idx].and_then(|ue_idx| ue_phy[ue_idx].as_ref());
        let mut gnb_prefix = prefix(gnb_row, ue_of_gnb[gnb_idx].map(|ue_idx| &ue_rows[ue_idx]), gnb_phy_row);
        if let (Some(gnb_phy_row), Some(ue_phy_row)) = (gnb_phy_row, ue_phy_row) {
            for (key, value) in extra_fields(&gnb_phy_row.header, &ue_phy_row.header) {
                gnb_prefix.push_str(&format!(" ue_{key}={value}"));
            }
        }
        write_block(&mut text, &gnb_prefix, gnb_lines, gnb_row);
    }

    let report = MergeReport {
        ue_rows: ue_rows.len(),
        gnb_rows: gnb_rows.len(),
        mme_rows: mme_rows.len(),
        ue_offset_ms,
        ue_offset,
        mme_offset_ms: options.mme_offset_ms,
        crossing_anchors: anchors.crossing(),
        anchors_per_channel: anchors.per_channel,
        ambiguous_rows: anchors.ambiguous_rows,
    };
    Ok(MergeOutput { text, report })
}
