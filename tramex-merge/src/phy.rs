//! PHY rows: their radio position and the Anchors between the UE and gNB Captures.

use std::collections::HashMap;

use crate::capture::Row;

/// Length of one radio frame, in milliseconds
const FRAME_MS: f64 = 10.0;

/// Number of SFN values before the SFN wraps (one SFN epoch is 10.24 s)
const SFN_CYCLE: i64 = 1024;

/// Largest corrected-time gap between the two rows of an Anchor, in milliseconds
const ANCHOR_WINDOW_MS: i64 = 10;

/// Channels whose rows can be Anchors in this version
const ANCHOR_CHANNELS: [&str; 2] = ["PDSCH", "PUSCH"];

/// Header fields that identify a PDSCH/PUSCH transmission (CRC, ACK, power and
/// code rate are observations, not identity)
const IDENTITY_FIELDS: [&str; 5] = ["prb", "symb", "harq", "rv_idx", "tb_len"];

/// The parts of a `[PHY]` header line that matter for matching
#[derive(Debug, Clone)]
pub(crate) struct PhyHeader<'a> {
    /// `DL` or `UL`
    direction: &'a str,
    /// RNTI, when the row has one
    rnti: Option<u32>,
    /// System frame number
    frame: u16,
    /// Slot within the frame
    slot: u8,
    /// Channel name, such as `PDSCH`
    pub(crate) channel: &'a str,
    /// `key=value` fields after the channel, in header order
    pub(crate) fields: Vec<(&'a str, &'a str)>,
}

impl<'a> PhyHeader<'a> {
    /// Read a `HH:MM:SS.mmm [PHY] DIR ue_id cell rnti sfn.slot CHANNEL: key=value …` header
    pub(crate) fn parse(header: &'a str) -> Option<Self> {
        let mut tokens = header.split_whitespace();
        let _time = tokens.next()?;
        if tokens.next()? != "[PHY]" {
            return None;
        }
        let direction = tokens.next().filter(|dir| matches!(*dir, "DL" | "UL"))?;
        let (_ue_id, _cell) = (tokens.next()?, tokens.next()?);
        let rnti = u32::from_str_radix(tokens.next()?, 16).ok();
        let (frame, slot) = tokens.next()?.split_once('.')?;
        let (frame, slot) = (frame.parse().ok()?, slot.parse().ok()?);
        let channel = tokens.next()?.strip_suffix(':')?;
        let fields = tokens.filter_map(|token| token.split_once('=')).collect();
        Some(Self {
            direction,
            rnti,
            frame,
            slot,
            channel,
            fields,
        })
    }

    /// Value of the first field with this key
    fn field(&self, key: &str) -> Option<&'a str> {
        self.fields.iter().find_map(|(name, value)| (*name == key).then_some(*value))
    }
}

/// Where the SFN count starts: one PHY row's corrected time and frame
#[derive(Debug, Clone, Copy)]
struct FrameReference {
    /// Corrected time of the reference row, in milliseconds
    corrected_ms: i64,
    /// Frame of the reference row
    frame: u16,
}

impl FrameReference {
    /// SFN epoch of a frame logged at this corrected time: the epoch that puts the
    /// frame closest to where the clock says it should be. Clocks only need to agree
    /// within ±5 s, far wider than any logging jitter.
    fn hfn(self, frame: u16, corrected_ms: i64) -> i64 {
        let expected = f64::from(self.frame) + (corrected_ms - self.corrected_ms) as f64 / FRAME_MS;
        ((expected - f64::from(frame)) / SFN_CYCLE as f64).round() as i64
    }
}

/// What identifies one PDSCH/PUSCH transmission on both sides of the radio link
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Signature<'a> {
    /// `DL` or `UL`
    direction: &'a str,
    /// `PDSCH` or `PUSCH`
    channel: &'a str,
    /// RNTI
    rnti: u32,
    /// SFN epoch
    hfn: i64,
    /// System frame number
    frame: u16,
    /// Slot
    slot: u8,
    /// Values of [`IDENTITY_FIELDS`]
    identity: [Option<&'a str>; IDENTITY_FIELDS.len()],
}

impl<'a> Signature<'a> {
    /// Signature of a row that can be an Anchor
    fn of(phy: &PhyHeader<'a>, hfn: i64) -> Option<Self> {
        if !ANCHOR_CHANNELS.contains(&phy.channel) {
            return None;
        }
        Some(Self {
            direction: phy.direction,
            channel: phy.channel,
            rnti: phy.rnti?,
            hfn,
            frame: phy.frame,
            slot: phy.slot,
            identity: IDENTITY_FIELDS.map(|key| phy.field(key)),
        })
    }
}

/// A PHY row of one Capture, placed on the radio grid
pub(crate) struct PhyRow<'a> {
    /// The header
    pub(crate) header: PhyHeader<'a>,
    /// SFN epoch, counted from the first PHY row of the Backbone
    pub(crate) hfn: i64,
    /// Corrected time of the row, in milliseconds
    corrected_ms: i64,
}

/// The PHY rows of the gNB and UE Captures (`None` for other rows), counted on
/// the same SFN epochs: epoch 0 holds the first PHY row of the gNB, or of the UE
/// when the gNB has none.
pub(crate) fn place_on_radio_grid<'a>(
    gnb: (&[Row], &[&'a str]),
    ue: (&[Row], &[&'a str]),
) -> (Vec<Option<PhyRow<'a>>>, Vec<Option<PhyRow<'a>>>) {
    /// Headers of the PHY rows of one Capture
    fn headers<'a>((rows, lines): (&[Row], &[&'a str])) -> Vec<Option<PhyHeader<'a>>> {
        rows.iter().map(|row| PhyHeader::parse(lines[row.lines.start])).collect()
    }
    /// The first PHY row of one Capture
    fn first(rows: &[Row], headers: &[Option<PhyHeader<'_>>]) -> Option<FrameReference> {
        rows.iter().zip(headers).find_map(|(row, header)| {
            header.as_ref().map(|header| FrameReference {
                corrected_ms: row.corrected_ms,
                frame: header.frame,
            })
        })
    }
    /// Resolve the SFN epoch of every PHY row of one Capture
    fn resolve<'a>(
        rows: &[Row],
        headers: Vec<Option<PhyHeader<'a>>>,
        reference: Option<FrameReference>,
    ) -> Vec<Option<PhyRow<'a>>> {
        rows.iter()
            .zip(headers)
            .map(|(row, header)| {
                let header = header?;
                let hfn = reference?.hfn(header.frame, row.corrected_ms);
                Some(PhyRow {
                    header,
                    hfn,
                    corrected_ms: row.corrected_ms,
                })
            })
            .collect()
    }
    let (gnb_headers, ue_headers) = (headers(gnb), headers(ue));
    let reference = first(gnb.0, &gnb_headers).or_else(|| first(ue.0, &ue_headers));
    (resolve(gnb.0, gnb_headers, reference), resolve(ue.0, ue_headers, reference))
}

/// One Anchor: a gNB row and a UE row that record the same transmission
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Anchor {
    /// Index of the gNB row
    pub(crate) gnb: usize,
    /// Index of the UE row
    pub(crate) ue: usize,
}

/// Anchors between the gNB and UE Captures
#[derive(Debug, Default)]
pub(crate) struct Anchors {
    /// The Anchors, by gNB row
    pub(crate) pairs: Vec<Anchor>,
    /// Number of Anchors per channel
    pub(crate) per_channel: Vec<(String, usize)>,
    /// Rows left unmerged because their signature is not unique on one side
    pub(crate) ambiguous_rows: usize,
}

/// Find the Anchors: rows whose signature is unique on both sides, logged within
/// [`ANCHOR_WINDOW_MS`] of each other on the corrected timeline
pub(crate) fn find_anchors(gnb: &[Option<PhyRow<'_>>], ue: &[Option<PhyRow<'_>>]) -> Anchors {
    /// Rows of one Capture by signature
    fn buckets<'a>(rows: &[Option<PhyRow<'a>>]) -> HashMap<Signature<'a>, Vec<usize>> {
        let mut buckets: HashMap<Signature<'a>, Vec<usize>> = HashMap::new();
        for (idx, phy) in rows.iter().enumerate() {
            if let Some(phy) = phy
                && let Some(signature) = Signature::of(&phy.header, phy.hfn)
            {
                buckets.entry(signature).or_default().push(idx);
            }
        }
        buckets
    }
    let (gnb_buckets, ue_buckets) = (buckets(gnb), buckets(ue));
    let mut anchors = Anchors::default();
    let mut per_channel: HashMap<&str, usize> = HashMap::new();
    for (signature, gnb_rows) in &gnb_buckets {
        let Some(ue_rows) = ue_buckets.get(signature) else {
            continue;
        };
        let (&[gnb_idx], &[ue_idx]) = (&gnb_rows[..], &ue_rows[..]) else {
            anchors.ambiguous_rows += gnb_rows.len() + ue_rows.len();
            continue;
        };
        let corrected_ms = |rows: &[Option<PhyRow<'_>>], idx: usize| rows[idx].as_ref().map_or(0, |phy| phy.corrected_ms);
        if (corrected_ms(gnb, gnb_idx) - corrected_ms(ue, ue_idx)).abs() <= ANCHOR_WINDOW_MS {
            anchors.pairs.push(Anchor {
                gnb: gnb_idx,
                ue: ue_idx,
            });
            *per_channel.entry(signature.channel).or_default() += 1;
        }
    }
    anchors.pairs.sort_unstable();
    anchors.per_channel = per_channel
        .into_iter()
        .map(|(channel, count)| (channel.to_string(), count))
        .collect();
    anchors.per_channel.sort();
    anchors
}

impl Anchors {
    /// For each of `gnb_rows` gNB rows, the UE row it is anchored to
    pub(crate) fn ue_of_gnb(&self, gnb_rows: usize) -> Vec<Option<usize>> {
        let mut ue_of_gnb = vec![None; gnb_rows];
        for anchor in &self.pairs {
            ue_of_gnb[anchor.gnb] = Some(anchor.ue);
        }
        ue_of_gnb
    }

    /// Number of Anchors whose UE row comes before the UE row of an Anchor earlier
    /// in the Backbone: there the gNB order wins over the UE Capture order
    pub(crate) fn crossing(&self) -> usize {
        let mut latest_ue_row = None;
        self.pairs
            .iter()
            .filter(|anchor| {
                let crosses = latest_ue_row.is_some_and(|latest| anchor.ue < latest);
                latest_ue_row = latest_ue_row.max(Some(anchor.ue));
                crosses
            })
            .count()
    }
}

/// Header fields of the counterpart that the Backbone header lacks or reports
/// differently. A key the counterpart repeats is left out rather than guessed.
pub(crate) fn extra_fields<'a>(backbone: &PhyHeader<'_>, counterpart: &PhyHeader<'a>) -> Vec<(&'a str, &'a str)> {
    counterpart
        .fields
        .iter()
        .filter(|(key, value)| {
            !key.is_empty()
                && !value.is_empty()
                && !value.contains('|')
                && counterpart.fields.iter().filter(|(other, _)| other == key).count() == 1
                && backbone.field(key) != Some(*value)
        })
        .copied()
        .collect()
}
