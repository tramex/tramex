//! Parser for RRC traces
use super::ParsingError;
use super::hex_extractor::extract_binary_from_lines;
use crate::data::{AdditionalInfos, Trace};
use crate::interface::association::TraceRelation;
use std::str::FromStr;

use crate::interface::{layer::Layer, types::Direction};

use super::{FileParser, LayerParser, ParsedHeader};

#[derive(Debug, Clone)]
/// Data structure to store the message type (from the amarisoft API)
pub struct RRCInfos {
    /// Direction of the message.
    pub direction: Direction,

    /// canal of the message.
    pub canal: String,

    /// Message of the canal.
    pub canal_msg: String,
}

/// RRC Parser
pub struct RRCParser;

impl RRCParser {
    /// Parse the lines
    fn parse_lines(lines: &[String]) -> Vec<String> {
        lines.to_vec()
    }

    /// RRC infos from the `CANAL: message` text of a trace.
    ///
    /// A trace with no direction and no canal is a note the Node logged about its RRC
    /// layer (e.g. `NR band combinations`), not a message: it has no RRC infos.
    /// `None` when a message has no canal or no canal message.
    fn infos(direction: Direction, text: &str) -> Option<AdditionalInfos> {
        let mut parts = text.split(':');
        match (parts.next(), parts.next()) {
            (Some(canal), Some(canal_msg)) if !canal.is_empty() && !canal_msg.is_empty() => {
                Some(AdditionalInfos::RRCInfos(RRCInfos {
                    direction,
                    canal: canal.to_owned(),
                    canal_msg: canal_msg.trim_start().to_owned(),
                }))
            }
            (_, None) if direction == Direction::NA => Some(AdditionalInfos::None),
            _ => None,
        }
    }
}

impl FileParser for RRCParser {
    fn parse_additional_infos(lines: &[String]) -> Result<AdditionalInfos, ParsingError> {
        let line = &lines[0];
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 5 {
            return Err(ParsingError::new("Could not find enough (5) parameters".to_string(), 1));
        }
        let direction_result = Direction::from_str(parts[2]);
        let binding: String = parts[5..].join(" ");
        let direction = match direction_result {
            Ok(d) => d,
            Err(_) => {
                return Err(ParsingError::new(
                    format!("The direction could not be parsed in the part {:?} of {}", parts[2], line),
                    1,
                ));
            }
        };
        Self::infos(direction, &binding)
            .ok_or_else(|| ParsingError::new("The canal and/or canal message could not be parsed".to_string(), 1))
    }

    fn parse(lines: &[String]) -> Result<Trace, ParsingError> {
        let mtype = match Self::parse_additional_infos(lines) {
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

        let (direction, ue_id) = super::parse_file_direction_and_ue(&lines[0], &Layer::RRC);

        let trace = Trace {
            timestamp,
            layer: Layer::RRC,
            direction,
            ue_id,
            additional_infos: mtype,
            text: Some(text),
            binary,
            relation: TraceRelation::default(),
            merged: None,
        };
        Ok(trace)
    }
}

impl LayerParser for RRCParser {
    /// Parse RRC payload lines.
    /// data_lines[0] should be "CANAL: message" (e.g. "DCCH-NR: RRC release")
    fn parse_layer(header: &ParsedHeader, data_lines: &[String]) -> Result<AdditionalInfos, ParsingError> {
        if data_lines.is_empty() {
            return Err(ParsingError::new("RRC: empty data lines".to_string(), 0));
        }
        let first_line = &data_lines[0];
        Self::infos(header.direction.clone(), first_line)
            .ok_or_else(|| ParsingError::new(format!("RRC: cannot parse canal:message from '{}'", first_line), 0))
    }
}

/// Counting Brackets
#[inline]
pub fn count_brackets(hay: &str) -> i16 {
    let mut count: i16 = 0;
    for ch in hay.chars() {
        match ch {
            '{' => count += 1,
            '}' => count -= 1,
            _ => (),
        }
    }
    count
}

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;

    fn parse(text: &str) -> Result<Trace, ParsingError> {
        RRCParser::parse(&text.lines().map(str::to_string).collect::<Vec<_>>())
    }

    #[test]
    fn a_note_without_direction_or_canal_is_kept_without_rrc_infos() {
        for note in ["NR band combinations", "EUTRA band combinations", "Changing UE_ID to 0x1"] {
            let trace = parse(&format!("10:34:59.115 [RRC] -  01a1 01 {note}\n        [\n        ]")).unwrap();
            assert!(matches!(trace.additional_infos, AdditionalInfos::None), "{note}");
            assert_eq!((trace.direction, trace.ue_id), (Direction::NA, Some(0x01a1)));
            assert_eq!(trace.text.unwrap().len(), 3);
        }
    }

    #[test]
    fn a_message_still_needs_its_canal() {
        assert!(parse("11:01:08.348 [RRC] DL    - 01 BCCH").is_err());
        let trace = parse("10:34:59.115 [RRC] DL 01a1 01 DCCH-NR: RRC reconfiguration").unwrap();
        let AdditionalInfos::RRCInfos(infos) = trace.additional_infos else {
            panic!("no RRC infos")
        };
        assert_eq!(
            (infos.canal.as_str(), infos.canal_msg.as_str()),
            ("DCCH-NR", "RRC reconfiguration")
        );
    }
}
