//! Enriched merged-log codec and validation.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::net::SocketAddr;
use std::str::FromStr;

use crate::data::{AdditionalInfos, Trace};
use crate::errors::{ErrorCode, TramexError};
use crate::interface::association::{AssociationStatus, TraceRelation};
use crate::interface::interface_file::file_index::{FileIndex, LogMetadata};
use crate::interface::interface_file::utils_file::{NodeContinuations, decode_node_block, node_header};
use crate::interface::layer::Layer;
use crate::interface::parse_config::FileMetadata;
use crate::interface::parser::parser_phy::{PHYChannelData, PHYChannelType, PHYInfos};
use crate::interface::types::{Direction, SourceLog};
use crate::tramex_error;

/// Exact enriched format marker for version 1.
pub const MAGIC: &str = "# TRAMEX-ENRICHED 1";

/// Header comment prefix carrying the JSON input manifest.
pub const INPUTS_PREFIX: &str = "# Tramex-Inputs:";

/// Enriched file footer marker.
pub const END: &str = "# TRAMEX-END";

/// Input lineage recorded in the enriched manifest.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrichedInputs {
    /// UE capture basename.
    pub ue: String,
    /// gNB capture basename.
    pub gnb: String,
    /// MME capture basename.
    pub mme: String,
    /// Additive correction applied to the UE clock, in milliseconds.
    pub ue_offset_ms: i64,
    /// Additive correction applied to the MME clock, in milliseconds.
    pub mme_offset_ms: i64,
    /// Number of events in the artifact.
    pub event_count: usize,
}

/// Structured source prefix prepended to every retained event header.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnrichedPrefix {
    /// Source capture that produced the retained block.
    pub source: SourceLog,
    /// Unique positive event identifier in this artifact.
    pub id: u64,
    /// Nonnegative elapsed time on the combined timeline.
    pub t_ms: i64,
    /// One-based header line in the retained source file.
    pub line: usize,
    /// Matching UE observation line, when present.
    pub ue_line: Option<usize>,
    /// Matching MME observation line, when present.
    pub mme_line: Option<usize>,
    /// Capture-relative SFN epoch for a resolved PHY position.
    pub hfn: Option<u32>,
    /// Containment or carrier event identifiers.
    pub parents: Vec<u64>,
    /// PDSCH event identifiers targeted by this feedback occasion.
    ///
    /// The timing link does not assert successful decoding or one particular bit value.
    pub feedback_for: Vec<u64>,
    /// Whether the writer considered the event ambiguous.
    pub ambiguous: bool,
    /// UE receiver verdict for a DL PDSCH.
    pub ue_crc: Option<String>,
    /// Raw UE feedback bits for an UL PUCCH/PUSCH.
    pub ue_harq_tx: Option<String>,
    /// Explicitly reported gNB endpoint on a matched NGAP observation.
    pub gnb_addr: Option<String>,
    /// Explicitly reported core endpoint on a matched NGAP observation.
    pub mme_self_addr: Option<String>,
}

/// File-only enriched context attached to a decoded trace.
#[derive(Debug, Clone)]
pub struct EnrichedTrace {
    /// Parsed source prefix.
    pub prefix: EnrichedPrefix,
    /// Resolved indices of the PDSCH targets of this feedback event.
    pub feedback_indices: Vec<usize>,
    /// Whether the row is exposed only through its preserved raw block.
    pub raw_only: bool,
}

impl fmt::Display for EnrichedPrefix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} id={} t_ms={} line={}",
            source_label(self.source),
            self.id,
            self.t_ms,
            self.line
        )?;
        if let Some(value) = self.ue_line {
            write!(f, " ue_line={value}")?;
        }
        if let Some(value) = self.mme_line {
            write!(f, " mme_line={value}")?;
        }
        if let Some(value) = self.hfn {
            write!(f, " hfn={value}")?;
        }
        if !self.parents.is_empty() {
            write!(f, " parents={}", format_id_list(&self.parents))?;
        }
        if !self.feedback_for.is_empty() {
            write!(f, " feedback_for={}", format_id_list(&self.feedback_for))?;
        }
        if self.ambiguous {
            write!(f, " ambiguous=1")?;
        }
        if let Some(value) = &self.ue_crc {
            write!(f, " ue_crc={value}")?;
        }
        if let Some(value) = &self.ue_harq_tx {
            write!(f, " ue_harq_tx={value}")?;
        }
        if let Some(value) = &self.gnb_addr {
            write!(f, " gnb_addr={value}")?;
        }
        if let Some(value) = &self.mme_self_addr {
            write!(f, " mme_self_addr={value}")?;
        }
        Ok(())
    }
}

/// Format a nonempty wire identifier list without spaces.
fn format_id_list(ids: &[u64]) -> String {
    ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",")
}

/// Display label used by the enriched format for a capture source.
pub fn source_label(source: SourceLog) -> &'static str {
    match source {
        SourceLog::UE => "UE",
        SourceLog::ENB => "GNB",
        SourceLog::MME => "MME",
    }
}

/// Detect whether a file belongs to the enriched marker family or is a corrupted enriched artifact.
pub fn is_enriched(lines: &[String]) -> bool {
    if lines
        .first()
        .is_some_and(|line| line.trim_start_matches('\u{feff}').starts_with("# TRAMEX-ENRICHED"))
    {
        return true;
    }

    let mut saw_inputs = false;
    for line in lines {
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            if trimmed.starts_with(INPUTS_PREFIX) {
                saw_inputs = true;
            }
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        if saw_inputs {
            return true;
        }
        let mut parts = trimmed.split_ascii_whitespace();
        let source_matches = matches!(parts.next(), Some("UE" | "GNB" | "MME"));
        let id_like = parts
            .next()
            .is_some_and(|part| part.strip_prefix("id=").is_some_and(|value| !value.is_empty()));
        return source_matches && id_like && trimmed.contains(" | ");
    }
    saw_inputs
}

/// Build a file parsing error without embedding artifact contents.
fn error(message: impl Into<String>) -> TramexError {
    tramex_error!(message.into(), ErrorCode::FileParsing)
}

/// Build a line-scoped enriched parsing error.
fn line_error(line_number: usize, message: &str) -> TramexError {
    error(format!("Invalid enriched log at line {line_number}: {message}"))
}

/// Build an event-scoped enriched validation error.
fn event_error(id: u64, message: &str) -> TramexError {
    error(format!("Invalid enriched event id {id}: {message}"))
}

/// Parse an unsigned ASCII decimal integer, optionally requiring it to be nonzero.
fn parse_u64_decimal(value: &str, positive: bool) -> Option<u64> {
    if value.is_empty() || !value.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let parsed = value.parse::<u64>().ok()?;
    if positive && parsed == 0 { None } else { Some(parsed) }
}

/// Parse an unsigned ASCII decimal integer as `usize`.
fn parse_usize_decimal(value: &str, positive: bool) -> Option<usize> {
    usize::try_from(parse_u64_decimal(value, positive)?).ok()
}

/// Check the character rules for opaque prefix strings.
fn valid_token_string(value: &str) -> bool {
    !value.is_empty() && value.chars().all(|c| !c.is_whitespace() && c != '|' && !c.is_control())
}

/// Parse a nonempty comma-separated list of positive event identifiers.
fn parse_id_list(value: &str) -> Option<Vec<u64>> {
    if value.is_empty() {
        return None;
    }
    let mut result = Vec::new();
    for part in value.split(',') {
        result.push(parse_u64_decimal(part, true)?);
    }
    Some(result)
}

/// Parse the strict structured prefix before the first event separator.
///
/// # Errors
/// Returns an error when a token, required field, or value is invalid.
fn parse_prefix(metadata: &str, line_number: usize) -> Result<EnrichedPrefix, TramexError> {
    let mut parts = metadata.split_ascii_whitespace();
    let source = match parts.next() {
        Some("UE") => SourceLog::UE,
        Some("GNB") => SourceLog::ENB,
        Some("MME") => SourceLog::MME,
        _ => return Err(line_error(line_number, "event must start with UE, GNB, or MME")),
    };

    let mut id = None;
    let mut t_ms = None;
    let mut line = None;
    let mut ue_line = None;
    let mut mme_line = None;
    let mut hfn = None;
    let mut parents = Vec::new();
    let mut feedback_for = Vec::new();
    let mut ambiguous = false;
    let mut ue_crc = None;
    let mut ue_harq_tx = None;
    let mut gnb_addr = None;
    let mut mme_self_addr = None;
    let mut seen = HashSet::new();

    for token in parts {
        let Some((key, value)) = token.split_once('=') else {
            return Err(line_error(line_number, "metadata tokens must be key=value"));
        };
        if !seen.insert(key) {
            return Err(line_error(line_number, "duplicate metadata field"));
        }
        if value.is_empty() || value.contains('=') {
            return Err(line_error(line_number, "invalid metadata value"));
        }
        match key {
            "id" => {
                id = Some(parse_u64_decimal(value, true).ok_or_else(|| line_error(line_number, "invalid id"))?);
            }
            "t_ms" => {
                t_ms = Some(parse_u64_decimal(value, false).ok_or_else(|| line_error(line_number, "invalid t_ms"))?);
            }
            "line" => {
                line = Some(parse_usize_decimal(value, true).ok_or_else(|| line_error(line_number, "invalid source line"))?);
            }
            "ue_line" => {
                ue_line = Some(parse_usize_decimal(value, true).ok_or_else(|| line_error(line_number, "invalid ue_line"))?);
            }
            "mme_line" => {
                mme_line =
                    Some(parse_usize_decimal(value, true).ok_or_else(|| line_error(line_number, "invalid mme_line"))?);
            }
            "hfn" => {
                let value64 = parse_u64_decimal(value, false).ok_or_else(|| line_error(line_number, "invalid hfn"))?;
                hfn = Some(u32::try_from(value64).map_err(|_| line_error(line_number, "invalid hfn"))?);
            }
            "parents" => {
                parents = parse_id_list(value).ok_or_else(|| line_error(line_number, "invalid parents list"))?;
            }
            "feedback_for" => {
                feedback_for = parse_id_list(value).ok_or_else(|| line_error(line_number, "invalid feedback list"))?;
            }
            "ambiguous" => {
                if value != "1" {
                    return Err(line_error(line_number, "ambiguous must be 1 when present"));
                }
                ambiguous = true;
            }
            "ue_crc" => {
                if !valid_token_string(value) {
                    return Err(line_error(line_number, "invalid ue_crc"));
                }
                ue_crc = Some(value.to_string());
            }
            "ue_harq_tx" => {
                if value.is_empty() || !value.chars().all(|c| matches!(c, '0' | '1')) {
                    return Err(line_error(line_number, "invalid ue_harq_tx"));
                }
                ue_harq_tx = Some(value.to_string());
            }
            "gnb_addr" => {
                if SocketAddr::from_str(value).is_err() {
                    return Err(line_error(line_number, "invalid gnb_addr"));
                }
                gnb_addr = Some(value.to_string());
            }
            "mme_self_addr" => {
                if SocketAddr::from_str(value).is_err() {
                    return Err(line_error(line_number, "invalid mme_self_addr"));
                }
                mme_self_addr = Some(value.to_string());
            }
            _ => return Err(line_error(line_number, "unknown metadata field")),
        }
    }

    let (Some(id), Some(t_ms), Some(line)) = (id, t_ms, line) else {
        return Err(line_error(line_number, "missing required id, t_ms, or line field"));
    };

    Ok(EnrichedPrefix {
        source,
        id,
        t_ms: i64::try_from(t_ms).map_err(|_| line_error(line_number, "invalid t_ms"))?,
        line,
        ue_line,
        mme_line,
        hfn,
        parents,
        feedback_for,
        ambiguous,
        ue_crc,
        ue_harq_tx,
        gnb_addr,
        mme_self_addr,
    })
}

/// Validate one manifest input basename.
fn validate_basename(value: &str) -> bool {
    !value.is_empty() && value != "." && value != ".." && value.chars().all(|c| !c.is_control() && c != '/' && c != '\\')
}

/// Borrow decoded PHY information when present.
fn phy_infos(trace: &Trace) -> Option<&PHYInfos> {
    match &trace.additional_infos {
        AdditionalInfos::PHYInfos(infos) => Some(infos),
        _ => None,
    }
}

/// Borrow feedback bits decoded from the original gNB PHY row.
fn phy_feedback_bits(trace: &Trace) -> Option<&str> {
    let AdditionalInfos::PHYInfos(infos) = &trace.additional_infos else {
        return None;
    };
    match &infos.channel_data {
        PHYChannelData::Pusch { ack, .. } | PHYChannelData::Pucch { ack, .. } => ack.as_deref(),
        _ => None,
    }
}

/// Extract the original positive PDSCH k1 value exactly once.
///
/// # Errors
/// Returns a static validation error when k1 is absent, malformed, zero, overflowing, or duplicated.
fn extract_k1(trace: &Trace) -> Result<u16, &'static str> {
    let Some(first) = trace.text.as_ref().and_then(|text| text.first()) else {
        return Err("missing original header");
    };
    let values = first
        .split_ascii_whitespace()
        .filter_map(|token| token.strip_prefix("k1="))
        .collect::<Vec<_>>();
    match values.as_slice() {
        [] => Err("missing k1"),
        [value] => {
            let value = value.parse::<u16>().map_err(|_| "malformed or overflowing k1")?;
            if value == 0 { Err("k1 must be positive") } else { Ok(value) }
        }
        _ => Err("duplicate k1"),
    }
}

/// Raw PHY endpoint facts used for feedback provenance validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PhyEndpoint {
    /// Capture-local UE identifier.
    ue: u64,
    /// Capture-local cell identifier.
    cell: u64,
    /// Unicast radio network temporary identifier.
    rnti: u16,
}

/// Parse a nonempty hexadecimal integer token.
fn hex_u64(token: &str) -> Option<u64> {
    if token.is_empty() || !token.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(token, 16).ok()
}

/// Extract validated local UE, cell, and unicast RNTI fields from a raw PHY header.
fn phy_endpoint(trace: &Trace) -> Option<PhyEndpoint> {
    let first = trace.text.as_ref()?.first()?;
    let mut parts = first.split_ascii_whitespace();
    let ue = parts.nth(3).and_then(hex_u64)?;
    let cell = parts.next().and_then(hex_u64)?;
    let rnti = u16::try_from(parts.next().and_then(hex_u64)?).ok()?;
    if rnti == 0 || rnti == u16::MAX {
        return None;
    }
    Some(PhyEndpoint { ue, cell, rnti })
}

/// Check same-node endpoint equality or confirmed cross-node RNTI provenance.
fn valid_feedback_provenance(feedback: &DecodedRow, target: &DecodedRow) -> bool {
    let (Some(feedback_endpoint), Some(target_endpoint)) = (phy_endpoint(&feedback.trace), phy_endpoint(&target.trace))
    else {
        return false;
    };
    if feedback.prefix.source == target.prefix.source {
        return feedback_endpoint == target_endpoint;
    }
    let gnb_row = match (feedback.prefix.source, target.prefix.source) {
        (SourceLog::ENB, SourceLog::UE) => feedback,
        (SourceLog::UE, SourceLog::ENB) => target,
        _ => return false,
    };
    gnb_row.prefix.ue_line.is_some() && feedback_endpoint.rnti == target_endpoint.rnti
}

/// Convert HFN, frame, and slot to an absolute slot position.
fn absolute_slot(infos: &PHYInfos, hfn: u32, slots_per_frame: u64) -> u64 {
    ((u64::from(hfn) * 1024 + u64::from(infos.frame)) * slots_per_frame) + u64::from(infos.slot)
}

/// Intermediate decoded event row before saved links are attached.
struct DecodedRow {
    /// Parsed enriched prefix.
    prefix: EnrichedPrefix,
    /// Decoded original event.
    trace: Trace,
    /// Whether decoding fell back to the raw representation.
    raw_only: bool,
    /// Zero-based prefix line in the enriched file.
    start_line: usize,
    /// Exclusive end line in the enriched file.
    end_line: usize,
}

/// Decode and validate a complete enriched artifact.
///
/// # Errors
/// Returns a file parsing error when the envelope, metadata, event encoding, or saved links are invalid.
pub fn decode(lines: &[String]) -> Result<(FileMetadata, FileIndex, Vec<Trace>), TramexError> {
    let Some(first_line) = lines.first() else {
        return Err(error("Invalid enriched log: empty file"));
    };
    if first_line.strip_prefix('\u{feff}').unwrap_or(first_line) != MAGIC {
        return Err(error("Invalid enriched log: missing or unsupported format marker"));
    }

    let Some(end_line) = lines.iter().rposition(|line| !line.trim().is_empty()) else {
        return Err(error("Invalid enriched log: empty file"));
    };
    if lines[end_line] != END {
        return Err(error("Invalid enriched log: missing footer"));
    }

    let Some(first_event_line) = lines
        .iter()
        .enumerate()
        .skip(1)
        .take(end_line)
        .find_map(|(index, line)| (!line.trim().is_empty() && !line.starts_with('#')).then_some(index))
    else {
        return Err(error("Invalid enriched log: no events"));
    };

    let manifest_lines: Vec<usize> = lines[1..first_event_line]
        .iter()
        .enumerate()
        .filter_map(|(offset, line)| line.starts_with(INPUTS_PREFIX).then_some(offset + 1))
        .collect();
    if manifest_lines.len() != 1 {
        return Err(error("Invalid enriched log: input manifest must appear exactly once"));
    }
    let manifest_line = manifest_lines[0];
    let manifest_json = lines[manifest_line]
        .strip_prefix(INPUTS_PREFIX)
        .map(str::trim)
        .ok_or_else(|| line_error(manifest_line + 1, "invalid input manifest"))?;
    let inputs: EnrichedInputs =
        serde_json::from_str(manifest_json).map_err(|_| line_error(manifest_line + 1, "malformed input manifest"))?;
    if inputs.event_count == 0 {
        return Err(line_error(manifest_line + 1, "event count must be positive"));
    }
    if !validate_basename(&inputs.ue) || !validate_basename(&inputs.gnb) || !validate_basename(&inputs.mme) {
        return Err(line_error(manifest_line + 1, "invalid input basename"));
    }

    let mut rows = Vec::new();
    let mut cursor = first_event_line;
    while cursor < end_line {
        let line = &lines[cursor];
        if line.trim().is_empty() {
            return Err(line_error(cursor + 1, "blank line outside an event continuation"));
        }
        if line.starts_with('#') {
            return Err(line_error(cursor + 1, "comment after the first event"));
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            return Err(line_error(cursor + 1, "continuation without an event header"));
        }

        let Some((metadata, original)) = line.split_once(" | ") else {
            return Err(line_error(cursor + 1, "missing event separator"));
        };
        if metadata.is_empty()
            || metadata.starts_with(char::is_whitespace)
            || metadata.ends_with(char::is_whitespace)
            || original.starts_with(char::is_whitespace)
        {
            return Err(line_error(
                cursor + 1,
                "event separator must be exactly one pipe surrounded by single spaces",
            ));
        }
        let prefix = parse_prefix(metadata, cursor + 1)?;
        if node_header(original).is_none() {
            return Err(line_error(cursor + 1, "invalid original event header"));
        }

        let block_start = cursor;
        cursor += 1;
        let continuation_start = cursor;
        let scan_tag = node_header(original).map_or("", |header| header.layer_tag);
        let mut scan_continuations = NodeContinuations::new(scan_tag);
        while cursor < end_line && scan_continuations.accepts(&lines[cursor]) {
            cursor += 1;
        }

        let mut block = Vec::with_capacity(cursor - block_start);
        block.push(original.to_string());
        block.extend(lines[continuation_start..cursor].iter().cloned());
        let (trace, raw_only) = decode_node_block(&block, block_start, true)
            .map_err(|_| line_error(block_start + 1, "event payload could not be decoded"))?;
        rows.push(DecodedRow {
            prefix,
            trace,
            raw_only,
            start_line: block_start,
            end_line: cursor,
        });
    }

    if rows.len() != inputs.event_count {
        return Err(error("Invalid enriched log: event count does not match the input manifest"));
    }
    if rows.first().is_none_or(|row| row.prefix.t_ms != 0) {
        return Err(error("Invalid enriched log: first event must start at t_ms=0"));
    }
    if rows.windows(2).any(|pair| pair[1].prefix.t_ms < pair[0].prefix.t_ms) {
        return Err(error("Invalid enriched log: event times must be nondecreasing"));
    }

    let mut id_to_index = HashMap::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        if id_to_index.insert(row.prefix.id, index).is_some() {
            return Err(event_error(row.prefix.id, "duplicate event id"));
        }
    }

    let leading_comments = lines[1..first_event_line]
        .iter()
        .filter(|line| line.starts_with('#'))
        .cloned()
        .collect::<Vec<_>>();
    let mut metadata = FileMetadata::parse_from_lines(&leading_comments);
    let slots_per_frame = match metadata.dl_mu {
        Some(0) => Some(10_u64),
        Some(1) => Some(20_u64),
        _ => None,
    };
    validate_rows(&rows, slots_per_frame)?;
    let relations = resolve_relations(&rows, &id_to_index)?;
    let feedback_indices = resolve_feedback(&rows, &id_to_index, slots_per_frame)?;

    let mut events = Vec::with_capacity(rows.len());
    let mut log_metadata = Vec::with_capacity(rows.len());
    for ((mut row, relation), feedback_indices) in rows.into_iter().zip(relations).zip(feedback_indices) {
        row.trace.relation = relation;
        log_metadata.push(LogMetadata {
            start_line: row.start_line,
            end_line: row.end_line,
            timestamp: row.prefix.t_ms,
            layer: row.trace.layer.clone(),
        });
        row.trace.enriched = Some(Box::new(EnrichedTrace {
            prefix: row.prefix,
            feedback_indices,
            raw_only: row.raw_only,
        }));
        events.push(row.trace);
    }

    metadata.source = None;
    metadata.enriched = Some(inputs);

    Ok((
        metadata,
        FileIndex {
            total_count: log_metadata.len(),
            log_metadata,
        },
        events,
    ))
}

/// Validate per-row source, counterpart, endpoint, PHY, and copied-fact invariants.
///
/// # Errors
/// Returns an error when a row violates an enriched invariant.
fn validate_rows(rows: &[DecodedRow], slots_per_frame: Option<u64>) -> Result<(), TramexError> {
    let mut observations = HashSet::new();

    for row in rows {
        let prefix = &row.prefix;
        let primary_key = (source_label(prefix.source), prefix.line);
        if !observations.insert(primary_key) {
            return Err(event_error(prefix.id, "duplicate original observation"));
        }
        for (label, line) in [("UE", prefix.ue_line), ("MME", prefix.mme_line)] {
            if let Some(line) = line
                && !observations.insert((label, line))
            {
                return Err(event_error(prefix.id, "duplicate original observation reference"));
            }
        }

        if prefix.source != SourceLog::ENB && (prefix.ue_line.is_some() || prefix.mme_line.is_some()) {
            return Err(event_error(prefix.id, "counterpart references are only valid on GNB events"));
        }

        let is_ngap = row.trace.layer == Layer::NGAP;
        if prefix.mme_line.is_some() && !matches!(row.trace.layer, Layer::NGAP | Layer::NAS) {
            return Err(event_error(prefix.id, "an MME counterpart is only valid on NGAP or NAS"));
        }
        if (prefix.gnb_addr.is_some() || prefix.mme_self_addr.is_some()) && !(is_ngap && prefix.mme_line.is_some()) {
            return Err(event_error(prefix.id, "endpoint facts require a matched NGAP observation"));
        }

        let phy = phy_infos(&row.trace);
        if let Some(hfn) = prefix.hfn {
            let Some(infos) = phy else {
                return Err(event_error(prefix.id, "hfn requires decoded PHY information"));
            };
            let Some(slots) = slots_per_frame else {
                return Err(event_error(prefix.id, "hfn requires numerology 0 or 1 metadata"));
            };
            if infos.frame >= 1024 || u64::from(infos.slot) >= slots {
                return Err(event_error(prefix.id, "PHY frame or slot is outside the configured grid"));
            }
            if hfn >= u32::MAX / (1024 * 20) {
                return Err(event_error(prefix.id, "hfn is too large for timeline arithmetic"));
            }
        }

        if prefix.ue_crc.is_some() {
            let valid = prefix.ue_line.is_some()
                && phy.is_some_and(|infos| infos.direction == Direction::DL && infos.channel_type == PHYChannelType::PDSCH);
            if !valid {
                return Err(event_error(prefix.id, "ue_crc requires a UE-matched DL PDSCH"));
            }
        }
        if prefix.ue_harq_tx.is_some() {
            let valid = prefix.ue_line.is_some()
                && phy.is_some_and(|infos| {
                    infos.direction == Direction::UL
                        && matches!(infos.channel_type, PHYChannelType::PUSCH | PHYChannelType::PUCCH)
                });
            if !valid {
                return Err(event_error(prefix.id, "ue_harq_tx requires a UE-matched UL PUSCH or PUCCH"));
            }
        }
    }
    Ok(())
}

/// Validate containment links, reject cycles, and resolve both relation directions once.
///
/// # Errors
/// Returns an error for duplicate, self, dangling, excessive-carrier, or cyclic links.
fn resolve_relations(rows: &[DecodedRow], id_to_index: &HashMap<u64, usize>) -> Result<Vec<TraceRelation>, TramexError> {
    let count = rows.len();
    let mut parent_indices: Vec<Vec<usize>> = vec![Vec::new(); count];
    let mut child_indices: Vec<Vec<usize>> = vec![Vec::new(); count];
    let mut indegree = vec![0usize; count];

    for (child, row) in rows.iter().enumerate() {
        let mut seen = HashSet::new();
        let mut phy_carriers = 0usize;
        for &parent_id in &row.prefix.parents {
            if parent_id == row.prefix.id {
                return Err(event_error(row.prefix.id, "self containment link"));
            }
            if !seen.insert(parent_id) {
                return Err(event_error(row.prefix.id, "duplicate containment link"));
            }
            let Some(&parent) = id_to_index.get(&parent_id) else {
                return Err(event_error(row.prefix.id, "dangling containment link"));
            };
            if rows[parent].trace.layer == Layer::PHY {
                phy_carriers += 1;
            }
            parent_indices[child].push(parent);
            child_indices[parent].push(child);
            indegree[child] += 1;
        }
        if phy_carriers > 1 {
            return Err(event_error(row.prefix.id, "more than one PHY carrier is not supported"));
        }
    }

    let mut queue: VecDeque<usize> = indegree
        .iter()
        .enumerate()
        .filter_map(|(index, degree)| (*degree == 0).then_some(index))
        .collect();
    let mut visited = 0usize;
    while let Some(index) = queue.pop_front() {
        visited += 1;
        for &child in &child_indices[index] {
            indegree[child] -= 1;
            if indegree[child] == 0 {
                queue.push_back(child);
            }
        }
    }
    if visited != count {
        return Err(error("Invalid enriched log: cyclic containment links"));
    }

    Ok(parent_indices
        .into_iter()
        .zip(child_indices)
        .map(|(parents, children)| TraceRelation {
            parent: if parents.is_empty() {
                AssociationStatus::NotFound
            } else {
                AssociationStatus::Found(parents)
            },
            child: if children.is_empty() {
                AssociationStatus::NotFound
            } else {
                AssociationStatus::Found(children)
            },
        })
        .collect())
}

/// Validate and resolve HARQ feedback targets outside protocol containment relations.
///
/// # Errors
/// Returns an error when feedback events, targets, or timing are invalid.
fn resolve_feedback(
    rows: &[DecodedRow],
    id_to_index: &HashMap<u64, usize>,
    slots_per_frame: Option<u64>,
) -> Result<Vec<Vec<usize>>, TramexError> {
    let mut resolved = vec![Vec::new(); rows.len()];
    for (feedback_index, row) in rows.iter().enumerate() {
        if row.prefix.feedback_for.is_empty() {
            continue;
        }
        let feedback_phy =
            phy_infos(&row.trace).ok_or_else(|| event_error(row.prefix.id, "feedback row is not decoded PHY"))?;
        if feedback_phy.direction != Direction::UL
            || !matches!(feedback_phy.channel_type, PHYChannelType::PUCCH | PHYChannelType::PUSCH)
        {
            return Err(event_error(row.prefix.id, "feedback row must be UL PUCCH or PUSCH"));
        }
        if phy_feedback_bits(&row.trace).is_none() && row.prefix.ue_harq_tx.is_none() {
            return Err(event_error(row.prefix.id, "feedback row has no reported feedback bits"));
        }
        let Some(feedback_hfn) = row.prefix.hfn else {
            return Err(event_error(row.prefix.id, "feedback row has no resolved grid position"));
        };
        let Some(slots_per_frame) = slots_per_frame else {
            return Err(event_error(row.prefix.id, "feedback grid numerology is unsupported"));
        };
        let feedback_position = absolute_slot(feedback_phy, feedback_hfn, slots_per_frame);

        let mut seen = HashSet::new();
        for &target_id in &row.prefix.feedback_for {
            if target_id == row.prefix.id {
                return Err(event_error(row.prefix.id, "self feedback link"));
            }
            if !seen.insert(target_id) {
                return Err(event_error(row.prefix.id, "duplicate feedback link"));
            }
            let Some(&target_index) = id_to_index.get(&target_id) else {
                return Err(event_error(row.prefix.id, "dangling feedback link"));
            };
            let target = &rows[target_index];
            let target_phy =
                phy_infos(&target.trace).ok_or_else(|| event_error(row.prefix.id, "feedback target is not decoded PHY"))?;
            if target_phy.direction != Direction::DL || target_phy.channel_type != PHYChannelType::PDSCH {
                return Err(event_error(row.prefix.id, "feedback target must be DL PDSCH"));
            }
            if row.trace.ue_id.is_none() || target.trace.ue_id.is_none() || !valid_feedback_provenance(row, target) {
                return Err(event_error(
                    row.prefix.id,
                    "feedback provenance, endpoint, or UE identity is invalid or unresolved",
                ));
            }
            let Some(target_hfn) = target.prefix.hfn else {
                return Err(event_error(row.prefix.id, "feedback target has no resolved grid position"));
            };
            let target_position = absolute_slot(target_phy, target_hfn, slots_per_frame);
            let k1 = extract_k1(&target.trace).map_err(|err| event_error(row.prefix.id, err))?;
            if target_position.checked_add(u64::from(k1)) != Some(feedback_position) {
                return Err(event_error(row.prefix.id, "feedback timing does not match target k1"));
            }
            resolved[feedback_index].push(target_index);
        }
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;

    #[test]
    fn enriched_prefix_display_uses_wire_format() {
        let prefix = EnrichedPrefix {
            source: SourceLog::ENB,
            id: 17,
            t_ms: 0,
            line: 42,
            ue_line: Some(12),
            mme_line: Some(77),
            hfn: Some(1),
            parents: vec![2, 3],
            feedback_for: vec![4],
            ambiguous: true,
            ue_crc: Some("OK".into()),
            ue_harq_tx: Some("011".into()),
            gnb_addr: Some("127.0.0.1:38412".into()),
            mme_self_addr: Some("127.0.0.2:38412".into()),
        };
        assert_eq!(
            prefix.to_string(),
            "GNB id=17 t_ms=0 line=42 ue_line=12 mme_line=77 hfn=1 parents=2,3 feedback_for=4 ambiguous=1 ue_crc=OK ue_harq_tx=011 gnb_addr=127.0.0.1:38412 mme_self_addr=127.0.0.2:38412"
        );
    }
}
