//! NGAP PDUs logged by both the gNB and the core: the Anchors between their
//! Captures and the clock offset they give.

use std::collections::HashMap;

use crate::Anchor;
use crate::capture::{Node, Row};
use crate::offset::{self, OffsetCandidate, OffsetEstimate};

/// Largest corrected-time gap between the two rows of an NGAP Anchor, in milliseconds
const ANCHOR_WINDOW_MS: i64 = 20;

/// Fewest distinct PDU pairs that must support the core offset
const OFFSET_MIN_PDUS: usize = 3;

/// Characters a hex dump line gives to its bytes after `XXXX:  `: 16 bytes of
/// `hh `, with one extra space after the eighth
const HEX_COLUMNS: usize = 49;

/// What identifies one NGAP PDU on both sides of the N2 link
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PduKey {
    /// Whether the PDU went from the gNB to the core
    uplink: bool,
    /// Message name, such as `Uplink NAS transport`
    name: String,
    /// Decoded ASN.1 body, without the hex dump and without whitespace
    body: Vec<String>,
}

/// One NGAP PDU of a Capture
#[derive(Debug, Clone)]
pub(crate) struct NgapPdu<'a> {
    /// Index of its row in the Capture
    row: usize,
    /// Corrected time, in milliseconds
    corrected_ms: i64,
    /// What it must share with its counterpart
    key: PduKey,
    /// Wire bytes, when the Node logged a hex dump
    wire: Option<Vec<u8>>,
    /// `key=value` fields of the header
    pub(crate) fields: Vec<(&'a str, &'a str)>,
}

impl<'a> NgapPdu<'a> {
    /// Read the NGAP row at `row`, if it is one. `None` for a truncated PDU: it
    /// can never be shown to be the same as another.
    fn parse(node: Node, row: usize, rows: &[Row], lines: &[&'a str]) -> Option<Self> {
        let range = rows[row].lines.clone();
        let mut tokens = lines[range.start].split_whitespace();
        let _time = tokens.next()?;
        if tokens.next()? != "[NGAP]" {
            return None;
        }
        // The gNB sends with TO, the core receives with FROM.
        let uplink = match (node, tokens.next()?) {
            (Node::Gnb, "TO") | (Node::Mme, "FROM") => true,
            (Node::Gnb, "FROM") | (Node::Mme, "TO") => false,
            _ => return None,
        };
        // AMF UE id, RAN UE id and peer socket identify the connection, not the PDU.
        let (_amf_id, _ran_id, _peer) = (tokens.next()?, tokens.next()?, tokens.next()?);
        let rest: Vec<&'a str> = tokens.collect();
        let fields = rest.iter().filter_map(|token| token.split_once('=')).collect();
        let name = rest
            .iter()
            .filter(|token| !token.contains('='))
            .copied()
            .collect::<Vec<_>>()
            .join(" ");
        let mut body = Vec::new();
        let mut wire: Vec<u8> = Vec::new();
        for line in &lines[range.start + 1..range.end] {
            let trimmed = line.trim();
            if let Some(bytes) = hex_dump_bytes(line) {
                // A dump's text column can end in " ..." (non-printable bytes).
                wire.extend(bytes);
            } else if trimmed == "..." || trimmed.ends_with(" ...") {
                return None;
            } else if !trimmed.is_empty() {
                body.push(trimmed.split_whitespace().collect());
            }
        }
        if body.is_empty() {
            return None;
        }
        Some(Self {
            row,
            corrected_ms: rows[row].corrected_ms,
            key: PduKey { uplink, name, body },
            wire: (!wire.is_empty()).then_some(wire),
            fields,
        })
    }

    /// Whether the wire bytes agree, where both Nodes logged them
    fn same_wire(&self, other: &Self) -> bool {
        match (&self.wire, &other.wire) {
            (Some(one), Some(other)) => one == other,
            _ => true,
        }
    }
}

/// Bytes of a hex dump line (`    0000:  00 2e 40 41 …  ..@A…`), or `None` for
/// another line
fn hex_dump_bytes(line: &str) -> Option<Vec<u8>> {
    let trimmed = line.trim_start();
    let (address, rest) = trimmed.split_once(":  ")?;
    if address.len() != 4 || !address.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let columns = rest.get(..HEX_COLUMNS.min(rest.len()))?;
    columns
        .split_whitespace()
        .map(|byte| (byte.len() == 2).then(|| u8::from_str_radix(byte, 16).ok()).flatten())
        .collect()
}

/// The NGAP PDUs of one Capture
pub(crate) fn pdus<'a>(node: Node, rows: &[Row], lines: &[&'a str]) -> Vec<NgapPdu<'a>> {
    (0..rows.len())
        .filter_map(|row| NgapPdu::parse(node, row, rows, lines))
        .collect()
}

/// PDUs of one Capture by key
fn buckets<'p, 'a>(pdus: &'p [NgapPdu<'a>]) -> HashMap<&'p PduKey, Vec<&'p NgapPdu<'a>>> {
    let mut buckets: HashMap<&PduKey, Vec<&NgapPdu<'a>>> = HashMap::new();
    for pdu in pdus {
        buckets.entry(&pdu.key).or_default().push(pdu);
    }
    buckets
}

/// Estimate the offset to add to the core clock to match the gNB clock, from
/// PDUs logged once by each Node with the same payload, as described in
/// [`offset::estimate`] with at least [`OFFSET_MIN_PDUS`] PDUs.
///
/// # Errors
///
/// Says why no offset can be trusted.
pub(crate) fn estimate_offset(gnb: &[NgapPdu<'_>], core: &[NgapPdu<'_>]) -> Result<OffsetEstimate, String> {
    let core_buckets = buckets(core);
    let candidates = buckets(gnb)
        .into_iter()
        .filter_map(|(key, gnb_pdus)| {
            let ([gnb_pdu], Some([core_pdu])) = (&gnb_pdus[..], core_buckets.get(key).map(Vec::as_slice)) else {
                return None;
            };
            gnb_pdu.same_wire(core_pdu).then(|| OffsetCandidate {
                residual_ms: gnb_pdu.corrected_ms - core_pdu.corrected_ms,
                downlink: !key.uplink,
                place: u32::try_from(gnb_pdu.row).unwrap_or(u32::MAX),
            })
        })
        .collect();
    offset::estimate(candidates, OFFSET_MIN_PDUS, "NGAP PDUs logged once by each Node", "PDUs")
}

/// NGAP Anchors between the gNB and the core
#[derive(Debug, Default)]
pub(crate) struct NgapAnchors {
    /// The Anchors, by gNB row (counterpart: the core row)
    pub(crate) pairs: Vec<Anchor>,
    /// PDUs left unmerged because more than one counterpart was in the window
    pub(crate) ambiguous_pdus: usize,
}

/// Find the NGAP Anchors: a gNB PDU and a core PDU with the same key and
/// compatible wire bytes, each the only such candidate of the other within
/// [`ANCHOR_WINDOW_MS`] on the corrected timeline
pub(crate) fn find_anchors(gnb: &[NgapPdu<'_>], core: &[NgapPdu<'_>]) -> NgapAnchors {
    let core_buckets = buckets(core);
    let gnb_buckets = buckets(gnb);
    let candidates = |pdu: &NgapPdu<'_>, others: Option<&Vec<&NgapPdu<'_>>>| -> Vec<usize> {
        others
            .into_iter()
            .flatten()
            .filter(|other| (other.corrected_ms - pdu.corrected_ms).abs() <= ANCHOR_WINDOW_MS && pdu.same_wire(other))
            .map(|other| other.row)
            .collect()
    };
    let mut anchors = NgapAnchors::default();
    for (key, gnb_pdus) in &gnb_buckets {
        let Some(core_pdus) = core_buckets.get(key) else {
            continue;
        };
        for gnb_pdu in gnb_pdus {
            let core_candidates = candidates(gnb_pdu, Some(core_pdus));
            let [core_row] = core_candidates[..] else {
                if core_candidates.len() > 1 {
                    anchors.ambiguous_pdus += 1;
                }
                continue;
            };
            let core_pdu = core_pdus.iter().find(|pdu| pdu.row == core_row).copied();
            let gnb_candidates = core_pdu.map(|core_pdu| candidates(core_pdu, gnb_buckets.get(key)));
            if gnb_candidates.as_deref() == Some(&[gnb_pdu.row]) {
                anchors.pairs.push(Anchor {
                    gnb: gnb_pdu.row,
                    counterpart: core_row,
                });
            } else {
                anchors.ambiguous_pdus += 1;
            }
        }
    }
    anchors.pairs.sort_unstable();
    anchors
}

/// The PDU at row `row`, if that row is one
pub(crate) fn pdu_at<'p, 'a>(pdus: &'p [NgapPdu<'a>], row: usize) -> Option<&'p NgapPdu<'a>> {
    pdus.binary_search_by_key(&row, |pdu| pdu.row).ok().map(|idx| &pdus[idx])
}
