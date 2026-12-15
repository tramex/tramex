//! Merge a gNB Capture with a UE Capture, a core Capture or both into one
//! Tramex merged log.
//!
//! The gNB Capture is the Backbone: its Capture order is the order of the
//! merged log. The gNB header must describe its cell, and a UE header that
//! describes one must describe the same cell. The UE and core clock offsets are
//! estimated from the PHY rows and the NGAP PDUs unless given.
//!
//! A PDSCH, PUSCH, PDCCH, PUCCH or PRACH logged by both the UE and the gNB is an
//! Anchor and becomes one Merged row: the gNB block, with `ue_line=` and the UE
//! header fields the gNB lacks or reports differently (`ue_<key>=`). An NGAP PDU
//! logged by both the gNB and the core likewise gets `mme_line=` and `mme_<key>=`.
//! Other UE and core rows are placed between gNB rows by corrected timestamp, each
//! in its own Capture order, never past the next Anchor. Every row header gets a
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
mod ngap;
mod offset;
mod phy;

use std::fmt;
use std::path::Path;

use tramex_tools::interface::interface_file::merged::MARKER;

use capture::{Node, Row, read_rows};
use offset::OffsetEstimate;
use phy::{PhyRow, place_on_radio_grid};

/// One Anchor: a gNB row and the row of another Node that record the same event
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Anchor {
    /// Index of the gNB row
    pub(crate) gnb: usize,
    /// Index of the other Node's row
    pub(crate) counterpart: usize,
}

/// The other row of an Anchor, as written into its Merged row
#[derive(Clone)]
struct Counterpart<'a> {
    /// The other Node's row
    row: &'a Row,
    /// Its header fields that the gNB header lacks or reports differently
    extra_fields: Vec<(&'a str, &'a str)>,
}

impl<'a> Counterpart<'a> {
    /// The counterpart `row`, given both rows' header fields (`None` when a row
    /// has none to compare)
    fn new(row: &'a Row, gnb_fields: Option<&[(&str, &str)]>, fields: Option<&[(&'a str, &'a str)]>) -> Self {
        let extra_fields = match (gnb_fields, fields) {
            (Some(gnb_fields), Some(fields)) => extra_fields(gnb_fields, fields),
            _ => Vec::new(),
        };
        Self { row, extra_fields }
    }
}

/// Header fields of the counterpart that the Backbone header lacks or reports
/// differently. A key the counterpart repeats is left out rather than guessed.
fn extra_fields<'a>(backbone: &[(&str, &str)], counterpart: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let value_in = |fields: &[(&str, &str)], key: &str| {
        fields
            .iter()
            .find_map(|(name, value)| (*name == key).then_some(*value).map(str::to_string))
    };
    counterpart
        .iter()
        .filter(|(key, value)| {
            !key.is_empty()
                && !value.is_empty()
                && !value.contains('|')
                && counterpart.iter().filter(|(other, _)| other == key).count() == 1
                && value_in(backbone, key).as_deref() != Some(*value)
        })
        .copied()
        .collect()
}

/// The link between the gNB and another Node, as named in a failed merge
#[derive(Debug, Clone, Copy)]
struct ClockLink {
    /// The two Nodes, such as `UE↔gNB`
    name: &'static str,
    /// Option that sets the offset by hand
    option: &'static str,
}

/// The UE↔gNB link
const UE_LINK: ClockLink = ClockLink {
    name: "UE↔gNB",
    option: "--ue-offset-ms",
};

/// The gNB↔core link
const MME_LINK: ClockLink = ClockLink {
    name: "gNB↔MME",
    option: "--mme-offset-ms",
};

/// Number of Anchors whose counterpart row comes before the counterpart row of an
/// Anchor earlier in the Backbone: there the gNB order wins over the other Capture
/// order. `anchors` are sorted by gNB row.
fn crossing(anchors: &[Anchor]) -> usize {
    let mut latest = None;
    anchors
        .iter()
        .filter(|anchor| {
            let crosses = latest.is_some_and(|latest| anchor.counterpart < latest);
            latest = latest.max(Some(anchor.counterpart));
            crosses
        })
        .count()
}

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
    /// Added to every core timestamp, in milliseconds; estimated from the NGAP
    /// PDUs when `None`
    pub mme_offset_ms: Option<i64>,
}

/// Where a clock offset came from
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OffsetProvenance {
    /// The Capture has no rows: there is nothing to align
    #[default]
    NotNeeded,
    /// No Capture of that Node was given
    NoCapture,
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
            OffsetProvenance::NoCapture => write!(f, "no capture"),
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
    /// Where the core offset came from
    pub mme_offset: OffsetProvenance,
    /// gNB↔core NGAP Anchors
    pub ngap_anchors: usize,
    /// NGAP PDUs left unmerged because more than one counterpart was in the window
    pub ambiguous_pdus: usize,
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
        let offset = |offset_ms: i64, provenance: &OffsetProvenance| match provenance {
            OffsetProvenance::NoCapture => format!("- ({provenance})"),
            _ => format!("{offset_ms} ms ({provenance})"),
        };
        writeln!(
            f,
            "offsets: ue={}, mme={}",
            offset(self.ue_offset_ms, &self.ue_offset),
            offset(self.mme_offset_ms, &self.mme_offset)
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
        )?;
        write!(
            f,
            "\ngnb-mme anchors: NGAP={}, ambiguous NGAP PDUs left unmerged: {}",
            self.ngap_anchors, self.ambiguous_pdus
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
/// means the row is the counterpart of an Anchor and is written in its Merged row.
///
/// Rows between two Anchors keep their Capture order and stay after the Anchor
/// they follow in that order; within those limits they go by corrected time, never
/// past the next Anchor of the Backbone. Without Anchors, rows go by time only.
fn insertion_points(backbone: &[Row], rows: &[Row], anchors: &[Anchor]) -> Vec<Option<usize>> {
    let mut anchor_of_row = vec![None; rows.len()];
    for anchor in anchors {
        anchor_of_row[anchor.counterpart] = Some(anchor.gnb);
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

/// Prefix of a row: its Node and its line; for a Merged row, its counterpart's
/// line (`ue_line=`, `mme_line=`); for PHY rows, the SFN epoch; then the
/// counterpart's extra fields (`ue_<key>=`, `mme_<key>=`)
fn prefix(row: &Row, counterpart: Option<&Counterpart<'_>>, phy: Option<&PhyRow<'_>>) -> String {
    let mut prefix = format!("{} line={}", row.node.label(), row.line());
    if let Some(counterpart) = counterpart {
        let node = counterpart.row.node.field_prefix();
        prefix.push_str(&format!(" {node}_line={}", counterpart.row.line()));
    }
    if let Some(phy) = phy {
        prefix.push_str(&format!(" hfn={}", phy.hfn));
    }
    if let Some(counterpart) = counterpart {
        let node = counterpart.row.node.field_prefix();
        for (key, value) in &counterpart.extra_fields {
            prefix.push_str(&format!(" {node}_{key}={value}"));
        }
    }
    prefix
}

/// Put rows on the gNB clock by adding a clock offset
fn shift(rows: &mut [Row], offset_ms: i64) {
    for row in rows {
        row.corrected_ms += offset_ms;
    }
}

/// The clock offset of one Capture: the user's, none for an empty Capture, or
/// the estimate
///
/// # Errors
///
/// Fails when the Capture has rows, no offset was given and none can be estimated.
fn clock_offset(
    given: bool,
    manual: Option<i64>,
    rows: &[Row],
    estimate: impl FnOnce() -> Result<OffsetEstimate, String>,
    link: ClockLink,
) -> Result<(i64, OffsetProvenance), MergeError> {
    if !given {
        return Ok((0, OffsetProvenance::NoCapture));
    }
    match manual {
        Some(offset_ms) => Ok((offset_ms, OffsetProvenance::Manual)),
        None if rows.is_empty() => Ok((0, OffsetProvenance::NotNeeded)),
        None => {
            let estimate = estimate().map_err(|reason| MergeError::NoClockOffset {
                link: link.name,
                reason,
                option: link.option,
            })?;
            Ok((
                estimate.offset_ms,
                OffsetProvenance::Estimated {
                    supporting_rows: estimate.supporting_rows,
                },
            ))
        }
    }
}

/// Merge the gNB Capture with the UE and core Captures, either of which may be
/// left out (`None`): the merged log then has no rows of that Node and needs no
/// clock offset for it.
///
/// # Errors
///
/// Fails when a Capture cannot be read as an Amarisoft log.
pub fn merge(
    ue: Option<CaptureInput<'_>>,
    gnb: CaptureInput<'_>,
    mme: Option<CaptureInput<'_>>,
    options: &MergeOptions,
) -> Result<MergeOutput, MergeError> {
    let (ue_given, mme_given) = (ue.is_some(), mme.is_some());
    let absent = CaptureInput { name: "", text: "" };
    let (ue, mme) = (ue.unwrap_or(absent), mme.unwrap_or(absent));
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
    let (ue_offset_ms, ue_offset) = clock_offset(
        ue_given,
        options.ue_offset_ms,
        &ue_rows,
        || phy::estimate_offset((&gnb_rows, gnb_lines), (&ue_rows, ue_lines)),
        UE_LINK,
    )?;
    let gnb_pdus = ngap::pdus(Node::Gnb, &gnb_rows, gnb_lines);
    let (mme_offset_ms, mme_offset) = clock_offset(
        mme_given,
        options.mme_offset_ms,
        &mme_rows,
        || ngap::estimate_offset(&gnb_pdus, &ngap::pdus(Node::Mme, &mme_rows, mme_lines)),
        MME_LINK,
    )?;
    shift(&mut ue_rows, ue_offset_ms);
    shift(&mut mme_rows, mme_offset_ms);

    let (gnb_phy, ue_phy) = place_on_radio_grid((&gnb_rows, gnb_lines), (&ue_rows, ue_lines));
    let phy_anchors = phy::find_anchors(&gnb_phy, &ue_phy);
    let mme_pdus = ngap::pdus(Node::Mme, &mme_rows, mme_lines);
    let ngap_anchors = ngap::find_anchors(&gnb_pdus, &mme_pdus);

    // The counterpart of each gNB row that is one side of an Anchor
    let mut counterpart_of_gnb: Vec<Option<Counterpart<'_>>> = vec![None; gnb_rows.len()];
    for anchor in &phy_anchors.pairs {
        counterpart_of_gnb[anchor.gnb] = Some(Counterpart::new(
            &ue_rows[anchor.counterpart],
            gnb_phy[anchor.gnb].as_ref().map(|phy| &phy.header.fields[..]),
            ue_phy[anchor.counterpart].as_ref().map(|phy| &phy.header.fields[..]),
        ));
    }
    for anchor in &ngap_anchors.pairs {
        counterpart_of_gnb[anchor.gnb] = Some(Counterpart::new(
            &mme_rows[anchor.counterpart],
            ngap::pdu_at(&gnb_pdus, anchor.gnb).map(|pdu| &pdu.fields[..]),
            ngap::pdu_at(&mme_pdus, anchor.counterpart).map(|pdu| &pdu.fields[..]),
        ));
    }

    // UE and core rows, grouped by the Backbone row they go before
    let mut before_backbone_row: Vec<Vec<(&Row, Option<&PhyRow<'_>>)>> = vec![Vec::new(); gnb_rows.len() + 1];
    let ue_rows_placed =
        ue_rows
            .iter()
            .zip(ue_phy.iter().map(Option::as_ref))
            .zip(insertion_points(&gnb_rows, &ue_rows, &phy_anchors.pairs));
    let mme_rows_placed =
        mme_rows
            .iter()
            .zip(std::iter::repeat(None))
            .zip(insertion_points(&gnb_rows, &mme_rows, &ngap_anchors.pairs));
    for ((row, phy), point) in ue_rows_placed.chain(mme_rows_placed) {
        if let Some(point) = point {
            before_backbone_row[point].push((row, phy));
        }
    }

    let inputs = serde_json::json!({
        "ue": ue_given.then(|| basename(ue.name)),
        "gnb": basename(gnb.name),
        "mme": mme_given.then(|| basename(mme.name)),
        "ue_offset_ms": ue_given.then_some(ue_offset_ms),
        "mme_offset_ms": mme_given.then_some(mme_offset_ms),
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
        let gnb_prefix = prefix(gnb_row, counterpart_of_gnb[gnb_idx].as_ref(), gnb_phy_row);
        write_block(&mut text, &gnb_prefix, gnb_lines, gnb_row);
    }

    let report = MergeReport {
        ue_rows: ue_rows.len(),
        gnb_rows: gnb_rows.len(),
        mme_rows: mme_rows.len(),
        ue_offset_ms,
        ue_offset,
        mme_offset_ms,
        mme_offset,
        crossing_anchors: crossing(&phy_anchors.pairs),
        anchors_per_channel: phy_anchors.per_channel,
        ambiguous_rows: phy_anchors.ambiguous_rows,
        ngap_anchors: ngap_anchors.pairs.len(),
        ambiguous_pdus: ngap_anchors.ambiguous_pdus,
    };
    Ok(MergeOutput { text, report })
}
