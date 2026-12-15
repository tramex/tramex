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

/// The procedure of an NGAP PDU, which both Nodes must agree on
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Procedure {
    /// Whether the PDU went from the gNB to the core
    uplink: bool,
    /// Message name, such as `Uplink NAS transport`
    name: String,
}

/// One NGAP PDU of a Capture
#[derive(Debug, Clone)]
pub(crate) struct NgapPdu<'a> {
    /// Index of its row in the Capture
    row: usize,
    /// Corrected time, in milliseconds
    corrected_ms: i64,
    /// What it must share with its counterpart
    procedure: Procedure,
    /// Wire bytes, when the Node logged a hex dump
    wire: Option<Vec<u8>>,
    /// Decoded ASN.1 body without whitespace, unless absent or truncated
    body: Option<Vec<String>>,
    /// `key=value` fields of the header
    pub(crate) fields: Vec<(&'a str, &'a str)>,
}

impl<'a> NgapPdu<'a> {
    /// Read the NGAP row at `row`, if it is one. `None` when neither its wire
    /// bytes nor its full decoded body were logged: it can never be shown to be
    /// the same as another PDU.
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
        let mut truncated = false;
        let mut wire: Vec<u8> = Vec::new();
        for line in &lines[range.start + 1..range.end] {
            let trimmed = line.trim();
            if let Some(bytes) = hex_dump_bytes(line) {
                // A dump's text column can end in " ..." (non-printable bytes).
                wire.extend(bytes);
            } else if trimmed == "..." || trimmed.ends_with(" ...") {
                truncated = true;
            } else if !trimmed.is_empty() {
                body.push(trimmed.split_whitespace().collect());
            }
        }
        let wire = (!wire.is_empty()).then_some(wire);
        let body = (!truncated && !body.is_empty()).then_some(body);
        if wire.is_none() && body.is_none() {
            return None;
        }
        Some(Self {
            row,
            corrected_ms: rows[row].corrected_ms,
            procedure: Procedure { uplink, name },
            wire,
            body,
            fields,
        })
    }

    /// Whether the payloads are the same: the wire bytes when both Nodes logged
    /// them, otherwise the full decoded body
    fn same_payload(&self, other: &Self) -> bool {
        match (&self.wire, &other.wire) {
            (Some(one), Some(other)) => one == other,
            _ => self.body.is_some() && self.body == other.body,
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

/// PDUs of one Capture by procedure, in Capture order (so by corrected time)
fn by_procedure<'p, 'a>(pdus: &'p [NgapPdu<'a>]) -> HashMap<&'p Procedure, Vec<&'p NgapPdu<'a>>> {
    let mut buckets: HashMap<&Procedure, Vec<&NgapPdu<'a>>> = HashMap::new();
    for pdu in pdus {
        buckets.entry(&pdu.procedure).or_default().push(pdu);
    }
    buckets
}

/// PDU pairs that are each other's only candidate: same procedure, same payload
/// and, with a `window_ms`, logged that close on the corrected timeline. Also
/// returns the number of gNB PDUs with more than one candidate.
fn reciprocal_pairs<'p, 'a>(
    gnb: &'p [NgapPdu<'a>],
    core: &'p [NgapPdu<'a>],
    window_ms: Option<i64>,
) -> (Vec<(&'p NgapPdu<'a>, &'p NgapPdu<'a>)>, usize) {
    /// Candidates for `pdu` among `others`, sorted by corrected time
    fn candidates<'p, 'a>(pdu: &NgapPdu<'_>, others: &[&'p NgapPdu<'a>], window_ms: Option<i64>) -> Vec<&'p NgapPdu<'a>> {
        let range = match window_ms {
            Some(window_ms) => {
                others.partition_point(|other| other.corrected_ms < pdu.corrected_ms - window_ms)
                    ..others.partition_point(|other| other.corrected_ms <= pdu.corrected_ms + window_ms)
            }
            None => 0..others.len(),
        };
        others[range]
            .iter()
            .filter(|other| pdu.same_payload(other))
            .copied()
            .collect()
    }
    let (gnb_buckets, core_buckets) = (by_procedure(gnb), by_procedure(core));
    let mut pairs = Vec::new();
    let mut ambiguous = 0;
    for (procedure, gnb_pdus) in &gnb_buckets {
        let Some(core_pdus) = core_buckets.get(procedure) else {
            continue;
        };
        for gnb_pdu in gnb_pdus {
            match candidates(gnb_pdu, core_pdus, window_ms)[..] {
                [core_pdu] if candidates(core_pdu, gnb_pdus, window_ms).len() == 1 => pairs.push((*gnb_pdu, core_pdu)),
                [] => {}
                _ => ambiguous += 1,
            }
        }
    }
    (pairs, ambiguous)
}

/// Estimate the offset to add to the core clock to match the gNB clock, from
/// PDUs that are each other's only candidate in the whole Captures, as described
/// in [`offset::estimate`] with at least [`OFFSET_MIN_PDUS`] PDUs.
///
/// # Errors
///
/// Says why no offset can be trusted.
pub(crate) fn estimate_offset(gnb: &[NgapPdu<'_>], core: &[NgapPdu<'_>]) -> Result<OffsetEstimate, String> {
    let (pairs, _) = reciprocal_pairs(gnb, core, None);
    let candidates = pairs
        .into_iter()
        .map(|(gnb_pdu, core_pdu)| OffsetCandidate {
            residual_ms: gnb_pdu.corrected_ms - core_pdu.corrected_ms,
            sent_by_gnb: gnb_pdu.procedure.uplink,
            occasion: u32::try_from(gnb_pdu.row).unwrap_or(u32::MAX),
        })
        .collect();
    offset::estimate(candidates, OFFSET_MIN_PDUS, "NGAP PDUs logged once by each Node", "PDUs")
}

/// NGAP Anchors between the gNB and the core
#[derive(Debug, Default)]
pub(crate) struct NgapAnchors {
    /// The Anchors, by gNB row (counterpart: the core row)
    pub(crate) pairs: Vec<Anchor>,
    /// gNB PDUs left unmerged because more than one core PDU could be theirs
    pub(crate) ambiguous_pdus: usize,
}

/// Find the NGAP Anchors: a gNB PDU and a core PDU of the same procedure and
/// payload, each the only such candidate of the other within
/// [`ANCHOR_WINDOW_MS`] on the corrected timeline
pub(crate) fn find_anchors(gnb: &[NgapPdu<'_>], core: &[NgapPdu<'_>]) -> NgapAnchors {
    let (pairs, ambiguous_pdus) = reciprocal_pairs(gnb, core, Some(ANCHOR_WINDOW_MS));
    let mut pairs: Vec<Anchor> = pairs
        .into_iter()
        .map(|(gnb_pdu, core_pdu)| Anchor {
            gnb: gnb_pdu.row,
            counterpart: core_pdu.row,
        })
        .collect();
    pairs.sort_unstable();
    NgapAnchors { pairs, ambiguous_pdus }
}

/// The PDU at row `row`, if that row is one
pub(crate) fn pdu_at<'p, 'a>(pdus: &'p [NgapPdu<'a>], row: usize) -> Option<&'p NgapPdu<'a>> {
    pdus.binary_search_by_key(&row, |pdu| pdu.row).ok().map(|idx| &pdus[idx])
}
