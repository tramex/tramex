//! PHY layer parser for PDSCH/PUSCH traces

use super::ParsingError;
use super::hex_extractor::extract_binary_from_lines;
use crate::data::{AdditionalInfos, Trace};
use crate::interface::association::TraceRelation;
use crate::interface::{layer::Layer, types::Direction};

use super::{FileParser, LayerParser, ParsedHeader};

/// PHY channel type for resource grid visualization
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PHYChannelType {
    /// Physical Downlink Shared Channel
    PDSCH,
    /// Physical Uplink Shared Channel
    PUSCH,
    /// Physical Uplink Control Channel
    PUCCH,
    /// Physical Downlink Control Channel
    PDCCH,
    /// Physical Random Access Channel
    PRACH,
    /// Other PHY channel (not displayed in resource grid)
    Other,
}

/// Channel-specific data extracted from PHY traces
#[derive(Debug, Clone)]
pub enum PHYChannelData {
    /// PDCCH scheduling info (DCI 0_1 or 1_1)
    Pdcch {
        /// DCI format (e.g. "0_1", "1_1")
        dci: String,
        /// Search space id (3GPP `searchSpaceId`; 0 = CORESET0 / SIB1 scheduling)
        ss_id: Option<u8>,
        /// First CCE of the PDCCH
        cce_index: Option<u16>,
        /// Aggregation level (number of CCEs)
        al: Option<u8>,
        /// Slots from this PDCCH to the PUSCH it schedules (DCI 0_x only)
        k2: Option<u8>,
        /// Entry of the time domain allocation list used by the scheduled data
        time_domain_rsc: Option<u8>,
        /// HARQ process number
        harq_process: Option<u8>,
        /// New Data Indicator
        ndi: Option<u8>,
        /// Redundancy version index
        rv_idx: Option<u8>,
        /// HARQ feedback timing (DCI 1_1 only)
        harq_feedback_timing: Option<u8>,
        /// Signal measurements, when the receiving UE logs any
        measurements: Measurements,
    },
    /// PDSCH downlink shared channel data
    Pdsch {
        /// Slots from this PDSCH to the slot of its HARQ feedback
        k1: Option<u8>,
        /// Retransmission count
        retx: Option<u8>,
        /// Redundancy version index
        rv_idx: Option<u8>,
        /// CRC result the UE logged for the transport block (true = OK, false =
        /// KO/FAIL/...); the gNB does not log one
        crc: Option<bool>,
        /// Signal measurements, when the receiving UE logs any
        measurements: Measurements,
    },
    /// PUSCH uplink shared channel data
    Pusch {
        /// Retransmission count
        retx: Option<u8>,
        /// Redundancy version index
        rv_idx: Option<u8>,
        /// CRC result of the PUSCH data (true = OK, false = KO/FAIL/...)
        crc: Option<bool>,
        /// Raw HARQ-ACK bit string multiplexed on PUSCH (e.g. "1", "11", "101")
        ack: Option<String>,
        /// Signal measurements the receiving gNB logs
        measurements: Measurements,
    },
    /// PUCCH uplink control channel data
    Pucch {
        /// PUCCH format (1, 2, etc.)
        format: Option<u8>,
        /// Raw HARQ-ACK bit string (e.g. "1", "11", "101")
        ack: Option<String>,
        /// Signal measurements the receiving gNB logs
        measurements: Measurements,
    },
    /// No channel-specific data
    None,
}

/// Signal measurements logged on a PHY trace: by the gNB on what it receives
/// (PUSCH, PUCCH), by the UE on what it receives (PDSCH, PDCCH)
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Measurements {
    /// Energy Per Resource Element (dB)
    pub epre: Option<f32>,
    /// Signal-to-Noise Ratio (dB)
    pub snr: Option<f32>,
    /// Timing Advance (µs)
    pub ta: Option<f32>,
    /// Channel State Information, decoded from its binary representation
    /// (e.g. `csi=0101` -> 5)
    pub csi: Option<u32>,
}

/// PHY layer information extracted from trace lines
#[derive(Debug, Clone)]
pub struct PHYInfos {
    /// Direction (UL or DL)
    pub direction: Direction,
    /// Cell the trace was logged on
    pub cell: Option<u64>,
    /// RNTI of the UE the trace is for
    pub rnti: Option<u64>,
    /// Channel type (PDSCH, PUSCH, etc.)
    pub channel_type: PHYChannelType,
    /// Frame number
    pub frame: u16,
    /// Slot number within frame
    pub slot: u8,
    /// PRB start position
    pub prb_start: u16,
    /// PRB length (number of PRBs)
    pub prb_length: u16,
    /// Symbol start position within slot
    pub symb_start: u8,
    /// Symbol length (number of symbols)
    pub symb_length: u8,
    /// HARQ process number (0-15 typically)
    pub harq: Option<u8>,
    /// True if harq=si (MIB/SIB carry, not a real HARQ process)
    pub harq_si: bool,
    /// Channel-specific parsed data
    pub channel_data: PHYChannelData,
}

/// PHY layer parser
pub struct PHYParser;

impl PHYParser {
    /// Parse PHY layer traces
    fn parse_lines(lines: &[String]) -> Vec<String> {
        lines.to_vec()
    }
}

impl FileParser for PHYParser {
    fn parse_additional_infos(lines: &[String]) -> Result<AdditionalInfos, ParsingError> {
        if lines.is_empty() {
            return Ok(AdditionalInfos::None);
        }

        let first_line = &lines[0];

        // Determine direction from the line
        let direction = if first_line.contains(" DL ") {
            Direction::DL
        } else if first_line.contains(" UL ") {
            Direction::UL
        } else {
            Direction::DL // Default to DL
        };

        // Try to parse PHY info (pass all lines for multi-line PDCCH parsing)
        match parse_phy_lines(lines, direction) {
            Some(phy_infos) => {
                // Store info for PDCCH/PDSCH/PUSCH/PUCCH/PRACH channels
                if matches!(
                    phy_infos.channel_type,
                    PHYChannelType::PDCCH
                        | PHYChannelType::PDSCH
                        | PHYChannelType::PUSCH
                        | PHYChannelType::PUCCH
                        | PHYChannelType::PRACH
                ) {
                    Ok(AdditionalInfos::PHYInfos(phy_infos))
                } else {
                    Ok(AdditionalInfos::None)
                }
            }
            None => Ok(AdditionalInfos::None),
        }
    }

    fn parse(lines: &[String]) -> Result<Trace, ParsingError> {
        let additional_infos = match Self::parse_additional_infos(lines) {
            Ok(m) => m,
            Err(e) => {
                return Err(e);
            }
        };

        let text = Self::parse_lines(lines);

        let binary = extract_binary_from_lines(lines);

        // Parse timestamp from first line
        let timestamp = if let Some(first_line) = lines.first() {
            super::parse_timestamp(first_line)?
        } else {
            0
        };

        let (direction, ue_id) = super::parse_file_direction_and_ue(&lines[0], &Layer::PHY);

        let trace = Trace {
            timestamp,
            layer: Layer::PHY,
            direction,
            ue_id,
            additional_infos,
            text: Some(text),
            binary,
            relation: TraceRelation::default(),
            merged: None,
        };
        Ok(trace)
    }
}

/// Parse a PHY layer trace line and extract RB & HARQ information
/// Accepts all lines of a PHY trace (first line + optional indented continuation
/// lines for PDCCH). Extracts frame/slot, PRB, symbol, HARQ, and channel-specific data.
///
/// Example trace formats:
/// - 5G PDSCH: `10:32:34.715 [PHY] DL 0001 01 4601  431.16 PDSCH: harq=0 prb=50 symb=1:13 k1=12...`
/// - 4G PDSCH: `10:37:50.654 [PHY] DL 0001 01 003d   421.0 PDSCH: harq=0 k1=4 prb=23:2...` (no symb)
///
/// # Arguments
/// * `lines` - All lines of the PHY trace (first line + indented fields)
/// * `direction` - Direction (UL/DL) parsed from the trace header
///
/// # Returns
/// * `Some(PHYInfos)` for handled channels (PDCCH, PDSCH, PUSCH, PUCCH, PRACH)
/// * `None` for other PHY channels or if parsing fails
pub fn parse_phy_lines(lines: &[String], direction: Direction) -> Option<PHYInfos> {
    if lines.is_empty() {
        return None;
    }
    let first_line = &lines[0];

    // Detect channel type from first line
    let channel_type = if first_line.contains("PDSCH:") {
        PHYChannelType::PDSCH
    } else if first_line.contains("PUSCH:") {
        PHYChannelType::PUSCH
    } else if first_line.contains("PUCCH:") {
        PHYChannelType::PUCCH
    } else if first_line.contains("PDCCH:") {
        PHYChannelType::PDCCH
    } else if first_line.contains("PRACH:") {
        PHYChannelType::PRACH
    } else {
        PHYChannelType::Other
    };

    // Parse frame and slot from the "frame.slot" field (e.g., "421.0")
    let (frame, slot) = parse_frame_slot(first_line)?;

    // Parse prb field — PDCCH has no prb= on first line
    let (prb_start, prb_length) = if matches!(channel_type, PHYChannelType::PDCCH) {
        (0, 0)
    } else {
        parse_prb(first_line)?
    };

    // Parse symb field — if missing, assume full slot (0:14)
    let (symb_start, symb_length) = parse_symb(first_line).unwrap_or((0, 14));

    // Parse harq field: "harq=2" -> (Some(2), false), "harq=si" -> (None, true)
    let (harq, harq_si) = parse_harq(first_line);

    // Parse channel-specific data
    let channel_data = match channel_type {
        PHYChannelType::PDCCH => parse_pdcch_data(lines),
        PHYChannelType::PDSCH => parse_pdsch_data(first_line),
        PHYChannelType::PUSCH => parse_pusch_data(first_line),
        PHYChannelType::PUCCH => parse_pucch_data(first_line),
        _ => PHYChannelData::None,
    };

    let (cell, rnti) = parse_cell_rnti(first_line);
    Some(PHYInfos {
        direction,
        cell,
        rnti,
        channel_type,
        frame,
        slot,
        prb_start,
        prb_length,
        symb_start,
        symb_length,
        harq,
        harq_si,
        channel_data,
    })
}

impl LayerParser for PHYParser {
    /// Parse PHY payload from WebSocket data lines + ParsedHeader metadata.
    /// header provides: direction, frame, slot, channel
    /// data_lines contain key=value fields (e.g. ["ss_id=2 cce_index=12 al=2 dci=0_1 k2=4", "ndi=0", ...])
    fn parse_layer(header: &ParsedHeader, data_lines: &[String]) -> Result<AdditionalInfos, ParsingError> {
        let channel_name = header.channel.as_deref().unwrap_or("");
        let channel_type = match channel_name {
            "PDSCH" => PHYChannelType::PDSCH,
            "PUSCH" => PHYChannelType::PUSCH,
            "PUCCH" => PHYChannelType::PUCCH,
            "PDCCH" => PHYChannelType::PDCCH,
            "PRACH" => PHYChannelType::PRACH,
            _ => PHYChannelType::Other,
        };

        if matches!(channel_type, PHYChannelType::Other) {
            return Ok(AdditionalInfos::None);
        }

        let frame = header.frame.unwrap_or(0);
        let slot = header.slot.unwrap_or(0);

        // For WebSocket, the first data line may contain key=value pairs on one line
        // Concatenate first line with remaining lines to build a unified view for helpers
        let first_line = data_lines.first().map(|s| s.as_str()).unwrap_or("");

        // Parse prb from the data lines (PDCCH has no prb)
        let (prb_start, prb_length) = if matches!(channel_type, PHYChannelType::PDCCH) {
            (0, 0)
        } else {
            parse_prb(first_line).unwrap_or((0, 0))
        };

        let (symb_start, symb_length) = parse_symb(first_line).unwrap_or((0, 14));
        let (harq, harq_si) = parse_harq(first_line);

        // Parse channel-specific data from all data lines
        let channel_data = match channel_type {
            PHYChannelType::PDCCH => parse_pdcch_data(data_lines),
            PHYChannelType::PDSCH => parse_pdsch_data(first_line),
            PHYChannelType::PUSCH => parse_pusch_data(first_line),
            PHYChannelType::PUCCH => parse_pucch_data(first_line),
            _ => PHYChannelData::None,
        };

        Ok(AdditionalInfos::PHYInfos(PHYInfos {
            direction: header.direction.clone(),
            cell: header.cell,
            rnti: header.rnti,
            channel_type,
            frame,
            slot,
            prb_start,
            prb_length,
            symb_start,
            symb_length,
            harq,
            harq_si,
            channel_data,
        }))
    }
}

/// Convenience wrapper for single-line parsing (used in tests)
pub fn parse_phy_line(line: &str, direction: Direction) -> Option<PHYInfos> {
    parse_phy_lines(&[line.to_string()], direction)
}

/// Parse the frame.slot field from the trace line
///
/// The frame.slot appears after the UE ID fields, e.g.:
/// `[PHY] DL 0001 01 003d   421.0 PDSCH:`
///                                 ^^^^^
fn parse_frame_slot(line: &str) -> Option<(u16, u8)> {
    // Look for a pattern like "  421.0 " or "  431.16 "
    // The frame.slot is typically after the layer/direction/UE fields

    // Split by whitespace and look for a decimal number that looks like frame.slot
    let parts: Vec<&str> = line.split_whitespace().collect();

    for part in &parts {
        // Check if part contains a dot and both parts are numeric
        if let Some(dot_pos) = part.find('.') {
            let frame_part = &part[..dot_pos];
            let slot_part = &part[dot_pos + 1..];

            // Make sure there's no trailing punctuation on slot_part
            let slot_part: String = slot_part.chars().take_while(|c| c.is_ascii_digit()).collect();

            if let (Ok(frame), Ok(slot)) = (frame_part.parse::<u16>(), slot_part.parse::<u8>()) {
                // Sanity check: frame < 1024 (0-1023), slot < 20
                if slot < 20 {
                    return Some((frame, slot));
                }
            }
        }
    }

    None
}

/// Cell and RNTI of a file-format PHY header:
/// `time [PHY] DIR ue_id cell rnti frame.slot CHANNEL: ...`, both hexadecimal
fn parse_cell_rnti(line: &str) -> (Option<u64>, Option<u64>) {
    let mut fields = line.split_whitespace().skip_while(|field| *field != "[PHY]").skip(3);
    let mut hex = || fields.next().and_then(|field| u64::from_str_radix(field, 16).ok());
    (hex(), hex())
}

/// Parse the harq field from the trace line
///
/// Format: "harq=2" -> (Some(2), false), "harq=si" -> (None, true)
/// Returns (None, false) if the harq field is not present
fn parse_harq(line: &str) -> (Option<u8>, bool) {
    let harq_start_idx = match line.find("harq=") {
        Some(idx) => idx,
        None => return (None, false),
    };
    let harq_value_start = harq_start_idx + 5; // Skip "harq="

    let value_part: String = line[harq_value_start..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect();

    if value_part == "si" {
        return (None, true);
    }

    (value_part.parse::<u8>().ok(), false)
}

/// Extract a u8 value from a "key=value" field in a line
fn extract_field_u8(line: &str, prefix: &str) -> Option<u8> {
    let start = line.find(prefix)? + prefix.len();
    let value: String = line[start..].chars().take_while(|c| c.is_ascii_digit()).collect();
    value.parse::<u8>().ok()
}

/// Extract a string value from a "key=value" field in a line (until whitespace)
fn extract_field_str(line: &str, prefix: &str) -> Option<String> {
    let start = line.find(prefix)? + prefix.len();
    let value: String = line[start..].chars().take_while(|c| !c.is_whitespace()).collect();
    if value.is_empty() { None } else { Some(value) }
}

/// Parse PDCCH channel-specific data from multi-line trace
///
/// First line: `... PDCCH: ss_id=2 cce_index=6 al=2 dci=0_1 k2=4`
/// Subsequent indented lines: `harq_process=0`, `ndi=1`, `rv_idx=0`, etc.
fn parse_pdcch_data(lines: &[String]) -> PHYChannelData {
    let first_line = &lines[0];
    let dci = extract_field_str(first_line, "dci=").unwrap_or_default();
    let is_dci_1_1 = dci == "1_1";

    let mut time_domain_rsc = None;
    let mut harq_process = None;
    let mut ndi = None;
    let mut rv_idx = None;
    let mut harq_feedback_timing = None;

    for line in lines.iter().skip(1) {
        let trimmed = line.trim();
        if let Some(trimmed_prefix) = trimmed.strip_prefix("harq_process=") {
            harq_process = trimmed_prefix.split_whitespace().next().and_then(|v| v.parse::<u8>().ok());
        } else if let Some(trimmed_prefix) = trimmed.strip_prefix("time_domain_rsc=") {
            time_domain_rsc = trimmed_prefix.split_whitespace().next().and_then(|v| v.parse::<u8>().ok());
        } else if is_dci_1_1 {
            // DCI 1_1 (DL grant): ndi1, rv_idx1, harq_feedback_timing
            if let Some(trimmed_prefix) = trimmed.strip_prefix("ndi1=") {
                ndi = trimmed_prefix.split_whitespace().next().and_then(|v| v.parse::<u8>().ok());
            } else if let Some(trimmed_prefix) = trimmed.strip_prefix("rv_idx1=") {
                rv_idx = trimmed_prefix.split_whitespace().next().and_then(|v| v.parse::<u8>().ok());
            } else if let Some(trimmed_prefix) = trimmed.strip_prefix("harq_feedback_timing=") {
                harq_feedback_timing = trimmed_prefix.split_whitespace().next().and_then(|v| v.parse::<u8>().ok());
            }
        } else {
            // DCI 0_1 (UL grant): ndi, rv_idx
            if let Some(trimmed_prefix) = trimmed.strip_prefix("ndi=") {
                ndi = trimmed_prefix.split_whitespace().next().and_then(|v| v.parse::<u8>().ok());
            } else if let Some(trimmed_prefix) = trimmed.strip_prefix("rv_idx=") {
                rv_idx = trimmed_prefix.split_whitespace().next().and_then(|v| v.parse::<u8>().ok());
            }
        }
    }

    PHYChannelData::Pdcch {
        dci,
        ss_id: extract_field_u8(first_line, "ss_id="),
        cce_index: extract_field_str(first_line, "cce_index=").and_then(|v| v.parse().ok()),
        al: extract_field_u8(first_line, "al="),
        k2: extract_field_u8(first_line, " k2="),
        time_domain_rsc,
        harq_process,
        ndi,
        rv_idx,
        harq_feedback_timing,
        measurements: parse_measurements(first_line),
    }
}

/// Parse PDSCH channel-specific data from the first line
fn parse_pdsch_data(line: &str) -> PHYChannelData {
    let retx = extract_field_u8(line, "retx=");
    let rv_idx = extract_field_u8(line, "rv_idx=");
    let crc = extract_field_str(line, "crc=").map(|s| s == "OK");
    PHYChannelData::Pdsch {
        k1: extract_field_u8(line, " k1="),
        retx,
        rv_idx,
        crc,
        measurements: parse_measurements(line),
    }
}

/// Parse PUSCH channel-specific data from the first line
fn parse_pusch_data(line: &str) -> PHYChannelData {
    let retx = extract_field_u8(line, "retx=");
    let rv_idx = extract_field_u8(line, "rv_idx=");
    let crc = extract_field_str(line, "crc=").map(|s| s == "OK");
    let ack = parse_ack_bits(line);
    PHYChannelData::Pusch {
        retx,
        rv_idx,
        crc,
        ack,
        measurements: parse_measurements(line),
    }
}

/// Parse the `ack=` HARQ-ACK field as its raw digit string, one digit per bit
/// (e.g. "111", "00"); each bit's value is kept as reported by the gNB.
///
/// Future feature: link each bit to the PDSCH it acknowledges, using the k1
/// (PDSCH-to-HARQ feedback timing) and the HARQ-ACK codebook configuration.
fn parse_ack_bits(line: &str) -> Option<String> {
    extract_field_str(line, "ack=").filter(|s| s.chars().all(|c| c.is_ascii_digit()))
}

/// Parse `epre=`, `ta=` and `csi=` fields shared by PUSCH / PUCCH traces
fn parse_measurements(line: &str) -> Measurements {
    Measurements::from_fields(|key| extract_field_str(line, &format!("{key}=")))
}

impl Measurements {
    /// Measurements read with `field`, which gives the value of a key such as
    /// `epre` (from a header line, or from the `ue_` fields of a merged row)
    pub fn from_fields(field: impl Fn(&str) -> Option<String>) -> Self {
        Self {
            epre: field("epre").and_then(|s| s.parse::<f32>().ok()),
            snr: field("snr").and_then(|s| s.parse::<f32>().ok()),
            ta: field("ta").and_then(|s| s.parse::<f32>().ok()),
            csi: field("csi").and_then(|s| u32::from_str_radix(&s, 2).ok()),
        }
    }
}

impl PHYChannelData {
    /// Signal measurements of the trace, for the channels that can carry them
    pub fn measurements(&self) -> Option<&Measurements> {
        match self {
            Self::Pdcch { measurements, .. }
            | Self::Pdsch { measurements, .. }
            | Self::Pusch { measurements, .. }
            | Self::Pucch { measurements, .. } => Some(measurements),
            Self::None => None,
        }
    }
}

/// Parse PUCCH channel-specific data from the first line
///
/// `ack` may be absent (e.g. `sr` only, or CSI-only formats).
fn parse_pucch_data(line: &str) -> PHYChannelData {
    let format = extract_field_u8(line, "format=");
    let ack = parse_ack_bits(line);
    PHYChannelData::Pucch {
        format,
        ack,
        measurements: parse_measurements(line),
    }
}

/// Parse the prb field from the trace line
///
/// Formats:
/// - "prb=50" → (50, 1)
/// - "prb=23:2" → (23, 2)
/// - "prb=2:4" → (2, 4)
fn parse_prb(line: &str) -> Option<(u16, u16)> {
    // Find "prb=" in the line
    let prb_start_idx = line.find("prb=")?;
    let prb_value_start = prb_start_idx + 4; // Skip "prb="

    // Extract the value part
    let value_part: String = line[prb_value_start..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == ':' || *c == ' ')
        .collect();

    let value_trimmed = value_part.trim();

    if let Some(colon_pos) = value_trimmed.find(':') {
        // Format: start:length
        let start = value_trimmed[..colon_pos].parse::<u16>().ok()?;
        let length = value_trimmed[colon_pos + 1..].parse::<u16>().ok()?;
        Some((start, length))
    } else {
        // Format: single value = start:1
        let start = value_trimmed.parse::<u16>().ok()?;
        Some((start, 1))
    }
}

/// Parse the symb field from the trace line
///
/// Formats:
/// - "symb=0:13" → (0, 13)
/// - "symb=1:13" → (1, 13)
/// - "symb=0:14" → (0, 14)
///
/// Returns None if the symb field is not present
fn parse_symb(line: &str) -> Option<(u8, u8)> {
    // Find "symb=" in the line
    let symb_start_idx = line.find("symb=")?;
    let symb_value_start = symb_start_idx + 5; // Skip "symb="

    // Extract the value part
    let value_part: String = line[symb_value_start..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == ':' || *c == ' ')
        .collect();

    let value_trimmed = value_part.trim();

    if let Some(colon_pos) = value_trimmed.find(':') {
        // Format: start:length
        let start = value_trimmed[..colon_pos].parse::<u8>().ok()?;
        let length = value_trimmed[colon_pos + 1..].parse::<u8>().ok()?;
        Some((start, length))
    } else {
        // Format: single value = start:1
        let start = value_trimmed.parse::<u8>().ok()?;
        Some((start, 1))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;

    #[test]
    fn a_phy_trace_keeps_its_cell_its_rnti_and_the_pdsch_k1() {
        let lines = |line: &str| vec![line.to_string()];
        let pdsch = lines(
            "10:34:59.077 [PHY] DL 01a1 01 47a1  981.10 PDSCH: harq=1 prb=0:2 symb=1:13 k1=8 CW0: tb_len=32 mod=2 rv_idx=0 cr=0.47 retx=0",
        );
        let pucch = lines("10:34:59.084 [PHY] UL 01a1 0a 47a1  981.18 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 ack=11");
        let AdditionalInfos::PHYInfos(pdsch) = PHYParser::parse_additional_infos(&pdsch).unwrap() else {
            panic!()
        };
        let AdditionalInfos::PHYInfos(pucch) = PHYParser::parse_additional_infos(&pucch).unwrap() else {
            panic!()
        };
        assert_eq!((pdsch.cell, pdsch.rnti), (Some(0x01), Some(0x47a1)));
        assert_eq!((pucch.cell, pucch.rnti), (Some(0x0a), Some(0x47a1)));
        assert!(matches!(pdsch.channel_data, PHYChannelData::Pdsch { k1: Some(8), .. }));
    }

    #[test]
    fn downlink_channels_carry_the_measurements_the_ue_logs() {
        let pdsch = "10:34:51.342 [PHY] DL 019f 00 479f   208.1 PDSCH: harq=6 prb=0:2 symb=1:13 CW0: tb_len=241 mod=8 rv_idx=0 cr=0.91 crc=OK snr=32.5 epre=-85.7";
        let pdcch = "10:34:51.342 [PHY] DL 019f 00 479f   208.1 PDCCH: ss_id=2 cce_index=6 al=2 dci=1_1 epre=-80.5";
        for (line, epre, snr) in [(pdsch, -85.7, Some(32.5)), (pdcch, -80.5, None)] {
            let info = parse_phy_line(line, Direction::DL).unwrap();
            assert_eq!(
                info.channel_data.measurements(),
                Some(&Measurements {
                    epre: Some(epre),
                    snr,
                    ta: None,
                    csi: None
                }),
                "{line}"
            );
        }
    }

    #[test]
    fn test_parse_5g_pdsch() {
        let line = "10:32:34.715 [PHY] DL 0001 01 4601  431.16 PDSCH: harq=0 prb=50 symb=1:13 k1=12 CW0: tb_len=133 mod=8 rv_idx=0 cr=0.94 retx=0";
        let info = parse_phy_line(line, Direction::DL).unwrap();

        assert_eq!(info.frame, 431);
        assert_eq!(info.slot, 16);
        assert_eq!(info.prb_start, 50);
        assert_eq!(info.prb_length, 1);
        assert_eq!(info.symb_start, 1);
        assert_eq!(info.symb_length, 13);
        assert!(matches!(info.channel_type, PHYChannelType::PDSCH));
        assert_eq!(info.harq, Some(0));
        assert!(!info.harq_si);
        assert!(matches!(
            info.channel_data,
            PHYChannelData::Pdsch {
                retx: Some(0),
                rv_idx: Some(0),
                crc: None,
                ..
            }
        ));
    }

    #[test]
    fn test_parse_4g_pdsch_no_symb() {
        let line = "10:37:50.654 [PHY] DL 0001 01 003d   421.0 PDSCH: harq=0 k1=4 prb=23:2 tx=port0 CW0: tb_len=185 mod=6 rv_idx=0 retx=0";
        let info = parse_phy_line(line, Direction::DL).unwrap();

        assert_eq!(info.frame, 421);
        assert_eq!(info.slot, 0);
        assert_eq!(info.prb_start, 23);
        assert_eq!(info.prb_length, 2);
        assert_eq!(info.symb_start, 0);
        assert_eq!(info.symb_length, 14); // Default for missing symb
        assert!(matches!(info.channel_type, PHYChannelType::PDSCH));
        assert_eq!(info.harq, Some(0));
    }

    #[test]
    fn test_parse_pusch() {
        let line = "10:37:38.884 [PHY] UL 0001 01 003d   267.5 PUSCH: harq=3 prb=2:4 symb=0:13 CW0: tb_len=11 mod=2 rv_idx=0 retx=0 crc=OK snr=26.2 epre=-35.6 ta=0.1 ack=1";
        let info = parse_phy_line(line, Direction::UL).unwrap();
        // println!("{:?}", info);
        assert_eq!(info.frame, 267);
        assert_eq!(info.slot, 5);
        assert_eq!(info.prb_start, 2);
        assert_eq!(info.prb_length, 4);
        assert_eq!(info.symb_start, 0);
        assert_eq!(info.symb_length, 13);
        assert!(matches!(info.channel_type, PHYChannelType::PUSCH));
        assert_eq!(info.harq, Some(3));
        match &info.channel_data {
            PHYChannelData::Pusch {
                retx,
                rv_idx,
                crc,
                ack,
                measurements,
            } => {
                assert_eq!(*retx, Some(0));
                assert_eq!(*rv_idx, Some(0));
                assert_eq!(*crc, Some(true));
                assert_eq!(ack.as_deref(), Some("1"));
                assert_eq!(measurements.epre, Some(-35.6));
                assert_eq!(measurements.ta, Some(0.1));
                assert_eq!(measurements.csi, None);
            }
            _ => panic!("Expected Pusch channel data"),
        }
    }

    #[test]
    fn test_parse_pusch_measurements_with_csi() {
        let line = "13:20:46.485 [PHY] UL 003d 01 4644   820.9 PUSCH: harq=0 prb=2 symb=0:14 CW0: tb_len=141 mod=8 rv_idx=0 cr=0.92 retx=0 crc=KO snr=24.4 epre=-45.4 ta=0.1 csi=0101";
        let info = parse_phy_line(line, Direction::UL).unwrap();
        match &info.channel_data {
            PHYChannelData::Pusch { measurements, .. } => {
                assert_eq!(measurements.epre, Some(-45.4));
                assert_eq!(measurements.ta, Some(0.1));
                assert_eq!(measurements.csi, Some(5));
            }
            _ => panic!("Expected Pusch channel data"),
        }
    }

    #[test]
    fn test_parse_pusch_crc_ko() {
        let line = "10:32:34.569 [PHY] UL 0001 01 4601  416.19 PUSCH: harq=0 prb=2 symb=0:14 CW0: tb_len=145 mod=8 rv_idx=0 cr=0.94 retx=0 crc=KO snr=37.1 epre=-86.9 ta=-0.5";
        let info = parse_phy_line(line, Direction::UL).unwrap();
        assert!(matches!(info.channel_data, PHYChannelData::Pusch { crc: Some(false), .. }));
    }

    #[test]
    fn test_parse_pusch_crc_fail_keeps_ack_bits() {
        let line = "10:34:51.349 [PHY] UL 019f 01 479f   208.8 PUSCH: harq=0 prb=3 symb=0:14 CW0: tb_len=141 mod=8 rv_idx=0 cr=0.92 retx=0 crc=FAIL snr=26.2 epre=-90.2 ta=-0.1 ack=111";
        let info = parse_phy_line(line, Direction::UL).unwrap();
        match &info.channel_data {
            PHYChannelData::Pusch { crc, ack, .. } => {
                assert_eq!(*crc, Some(false));
                assert_eq!(ack.as_deref(), Some("111"));
            }
            _ => panic!("Expected Pusch channel data"),
        }
    }

    #[test]
    fn test_parse_pusch_unknown_crc() {
        let line = "10:34:51.349 [PHY] UL 019f 01 479f   208.8 PUSCH: harq=0 prb=3 symb=0:14 crc=MAYBE";
        let info = parse_phy_line(line, Direction::UL).unwrap();
        assert!(matches!(info.channel_data, PHYChannelData::Pusch { crc: Some(false), .. }));
    }

    #[test]
    fn test_parse_pucch_multi_bit_ack_kept_raw() {
        for bits in ["00", "11", "111", "101", "22"] {
            let line = format!(
                "10:34:51.305 [PHY] UL 019f 01 479f  203.19 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 ack={bits} snr=29.2 epre=-90.3"
            );
            let info = parse_phy_line(&line, Direction::UL).unwrap();
            match &info.channel_data {
                PHYChannelData::Pucch { ack, .. } => assert_eq!(ack.as_deref(), Some(bits)),
                _ => panic!("Expected Pucch channel data"),
            }
        }
    }

    #[test]
    fn test_parse_prb_single() {
        let line = "10:37:50.654 [PHY] DL 0001 01 003d   421.0 PDSCH: prb=50 symb=1:13";
        let info = parse_phy_line(line, Direction::DL).unwrap();
        assert_eq!(info.prb_start, 50);
        assert_eq!(info.prb_length, 1);
    }

    #[test]
    fn test_parse_pdcch_dci_0_1() {
        let lines: Vec<String> = vec![
            "10:32:29.584 [PHY] DL 0001 01 4601  942.15 PDCCH: ss_id=2 cce_index=6 al=2 dci=0_1 k2=4".into(),
            "\t\trb_alloc=0x30".into(),
            "\t\ttime_domain_rsc=1".into(),
            "\t\tmcs=27".into(),
            "\t\tndi=1".into(),
            "\t\trv_idx=0".into(),
            "\t\tharq_process=0".into(),
            "\t\tdai=3".into(),
            "\t\ttpc_command=1".into(),
            "\t\tantenna_ports=0".into(),
            "\t\tsrs_request=0".into(),
            "\t\tdmrs_seq_init=0".into(),
            "\t\tul_sch_indicator=1".into(),
        ];
        let info = parse_phy_lines(&lines, Direction::DL).unwrap();
        assert!(matches!(info.channel_type, PHYChannelType::PDCCH));
        assert_eq!(info.frame, 942);
        assert_eq!(info.slot, 15);
        assert_eq!(info.prb_start, 0); // PDCCH has no prb on first line
        match &info.channel_data {
            PHYChannelData::Pdcch {
                dci,
                ss_id,
                cce_index,
                al,
                harq_process,
                ndi,
                rv_idx,
                harq_feedback_timing,
                ..
            } => {
                assert_eq!(dci, "0_1");
                assert_eq!((*ss_id, *cce_index, *al), (Some(2), Some(6), Some(2)));
                assert_eq!(*harq_process, Some(0));
                assert_eq!(*ndi, Some(1));
                assert_eq!(*rv_idx, Some(0));
                assert_eq!(*harq_feedback_timing, None);
            }
            _ => panic!("Expected Pdcch channel data"),
        }
    }

    #[test]
    fn test_parse_pdcch_dci_1_1() {
        let lines: Vec<String> = vec![
            "10:32:22.293 [PHY] DL 0001 01 4601  213.13 PDCCH: ss_id=2 cce_index=4 al=2 dci=1_1".into(),
            "\t\trb_alloc=0x32".into(),
            "\t\tmcs1=27".into(),
            "\t\tndi1=0".into(),
            "\t\trv_idx1=0".into(),
            "\t\tharq_process=0".into(),
            "\t\tharq_feedback_timing=2".into(),
        ];
        let info = parse_phy_lines(&lines, Direction::DL).unwrap();
        match &info.channel_data {
            PHYChannelData::Pdcch {
                dci,
                harq_process,
                ndi,
                rv_idx,
                harq_feedback_timing,
                ..
            } => {
                assert_eq!(dci, "1_1");
                assert_eq!(*harq_process, Some(0));
                assert_eq!(*ndi, Some(0));
                assert_eq!(*rv_idx, Some(0));
                assert_eq!(*harq_feedback_timing, Some(2));
            }
            _ => panic!("Expected Pdcch channel data"),
        }
    }

    #[test]
    fn test_parse_pucch_ack() {
        let line = "10:32:22.299 [PHY] UL 0001 01 4601  213.19 PUCCH: format=1 prb=50 prb2=0 symb=0:14 cs=1 occ=0 ack=1 snr=35.7 epre=-88.5";
        let info = parse_phy_line(line, Direction::UL).unwrap();
        assert!(matches!(info.channel_type, PHYChannelType::PUCCH));
        match &info.channel_data {
            PHYChannelData::Pucch {
                format,
                ack,
                measurements,
            } => {
                assert_eq!(*format, Some(1));
                assert_eq!(ack.as_deref(), Some("1"));
                assert_eq!(measurements.epre, Some(-88.5));
                assert_eq!(measurements.ta, None);
            }
            _ => panic!("Expected Pucch channel data"),
        }
    }

    #[test]
    fn test_parse_pucch_sr() {
        let line = "13:20:47.884 [PHY] UL 003d 01 4644   960.8 PUCCH: format=1 prb=50 prb2=0 symb=0:14 cs=9 occ=2 sr=1 snr=18.9 epre=-53.8";
        let info = parse_phy_line(line, Direction::UL).unwrap();
        match &info.channel_data {
            PHYChannelData::Pucch { format, ack, .. } => {
                assert_eq!(*format, Some(1));
                assert_eq!(*ack, None); // sr present, not ack
            }
            _ => panic!("Expected Pucch channel data"),
        }
    }

    #[test]
    fn test_parse_harq_si() {
        let line = "13:20:47.877 [PHY] DL    - 01 ffff   960.0 PDSCH: harq=si prb=41:7 symb=2:12 CW0: tb_len=84 mod=2 rv_idx=0 cr=0.44";
        let info = parse_phy_line(line, Direction::DL).unwrap();
        assert_eq!(info.harq, None);
        assert!(info.harq_si);
        assert!(matches!(info.channel_type, PHYChannelType::PDSCH));
    }

    #[test]
    fn test_parse_pucch_format2_no_ack() {
        let line = "13:20:47.885 [PHY] UL 003d 01 4644   960.9 PUCCH: format=2 prb=1 prb2=49 symb=8:2 csi=0101 epre=-51.3";
        let info = parse_phy_line(line, Direction::UL).unwrap();
        match &info.channel_data {
            PHYChannelData::Pucch {
                format,
                ack,
                measurements,
            } => {
                assert_eq!(*format, Some(2));
                assert_eq!(*ack, None); // format=2 has no ack
                assert_eq!(measurements.csi, Some(5));
                assert_eq!(measurements.epre, Some(-51.3));
            }
            _ => panic!("Expected Pucch channel data"),
        }
    }
}
