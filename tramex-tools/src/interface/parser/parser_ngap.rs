//! Parser for NGAP traces
use super::ParsingError;
use super::hex_extractor::extract_binary_from_lines;
use crate::data::{AdditionalInfos, Trace};
use crate::interface::association::TraceRelation;
use std::str::FromStr;

use crate::interface::{layer::Layer, types::Direction};

use super::{FileParser, LayerParser, ParsedHeader};

#[derive(Debug, Clone)]
/// Data structure to store the NGAP message type
pub struct NGAPInfos {
    /// Direction of the message (TO/FROM)
    /// Check direction NGAP: Currently TO = BST -> CN, FROM = CN -> BST
    pub direction: Direction,

    /// Message type (e.g., "UE context release complete", "Initial context setup request")
    pub message_type: String,

    /// Connection info (e.g., "127.0.1.100:38412")
    pub connection_info: Option<String>,
}

/// NGAP Parser
pub struct NGAPParser;

impl FileParser for NGAPParser {
    fn parse_additional_infos(lines: &[String]) -> Result<AdditionalInfos, ParsingError> {
        let line = &lines[0];
        let parts: Vec<&str> = line.split_whitespace().collect();

        // Example: "13:20:58.310 [NGAP] TO 0080 003d 127.0.1.100:38412 UE context release complete"
        // Parts: ["13:20:58.310", "[NGAP]", "TO", "0080", "003d", "127.0.1.100:38412", "UE", "context", "release", "complete"]
        if parts.len() < 6 {
            return Err(ParsingError::new(
                "Could not find enough (6) parameters for NGAP".to_string(),
                1,
            ));
        }

        let direction_result = Direction::from_str(parts[2]);
        let direction = match direction_result {
            Ok(d) => d,
            Err(_) => {
                return Err(ParsingError::new(
                    format!("The direction could not be parsed in the part {:?} of {}", parts[2], line),
                    1,
                ));
            }
        };

        // Connection info is typically at parts[5] (IP:port)
        let connection_info = if parts.len() > 5 && parts[5].contains(':') {
            Some(parts[5].to_string())
        } else {
            None
        };

        // Message type is everything after connection info
        let message_start_idx = if connection_info.is_some() { 6 } else { 5 };
        let message_type = if parts.len() > message_start_idx {
            parts[message_start_idx..].join(" ")
        } else {
            "Unknown".to_string()
        };

        Ok(AdditionalInfos::NGAPInfos(NGAPInfos {
            direction,
            message_type,
            connection_info,
        }))
    }

    fn parse(lines: &[String]) -> Result<Trace, ParsingError> {
        let additional_infos = match Self::parse_additional_infos(lines) {
            Ok(m) => m,
            Err(e) => {
                return Err(e);
            }
        };

        let text = lines.to_vec();
        let binary = extract_binary_from_lines(lines);

        // Parse timestamp from first line
        let timestamp = if let Some(first_line) = lines.first() {
            super::parse_timestamp(first_line)?
        } else {
            0
        };

        let (direction, ue_id, cell) = super::parse_file_radio_header(lines[0].split_whitespace(), &Layer::NGAP);

        let trace = Trace {
            timestamp,
            layer: Layer::NGAP,
            direction,
            ue_id,
            cell,
            additional_infos,
            text: Some(text),
            binary,
            relation: TraceRelation::default(),
        };
        Ok(trace)
    }
}

impl LayerParser for NGAPParser {
    /// Parse NGAP payload lines.
    /// data_lines[0] = "ID1 ID2 IP:PORT message type" (e.g. "00fc 009a 127.0.1.100:38412 UE context release request")
    fn parse_layer(header: &ParsedHeader, data_lines: &[String]) -> Result<AdditionalInfos, ParsingError> {
        if data_lines.is_empty() {
            return Err(ParsingError::new("NGAP: empty data lines".to_string(), 0));
        }
        let first_line = &data_lines[0];
        let parts: Vec<&str> = first_line.split_whitespace().collect();

        // Try to find connection info (IP:port) and message type from the data line
        let mut connection_info = header.connection_info.clone();
        let mut message_start_idx = 0;

        // Look for IP:port pattern in the parts
        for (i, part) in parts.iter().enumerate() {
            if part.contains(':') && part.contains('.') {
                connection_info = Some(part.to_string());
                message_start_idx = i + 1;
                break;
            }
        }

        let message_type = if parts.len() > message_start_idx && message_start_idx > 0 {
            parts[message_start_idx..].join(" ")
        } else if !parts.is_empty() {
            parts.join(" ")
        } else {
            "Unknown".to_string()
        };

        Ok(AdditionalInfos::NGAPInfos(NGAPInfos {
            direction: header.direction.clone(),
            message_type,
            connection_info,
        }))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;

    #[test]
    fn test_parse_ngap_line() {
        let line = "13:20:58.310 [NGAP] TO 0080 003d 127.0.1.100:38412 UE context release complete";
        let lines = vec![line.to_string()];

        let result = NGAPParser::parse_additional_infos(&lines);
        assert!(result.is_ok());

        match result.unwrap() {
            AdditionalInfos::NGAPInfos(infos) => {
                assert_eq!(infos.direction, Direction::TO);
                assert_eq!(infos.message_type, "UE context release complete");
                assert_eq!(infos.connection_info, Some("127.0.1.100:38412".to_string()));
            }
            _ => panic!("Expected NGAPInfos"),
        }
    }

    #[test]
    fn test_parse_ngap_from() {
        let line = "13:20:58.310 [NGAP] FROM 0080 003d 127.0.1.100:38412 Downlink NAS transport";
        let lines = vec![line.to_string()];

        let result = NGAPParser::parse_additional_infos(&lines);
        assert!(result.is_ok());

        match result.unwrap() {
            AdditionalInfos::NGAPInfos(infos) => {
                assert_eq!(infos.direction, Direction::FROM);
                assert_eq!(infos.message_type, "Downlink NAS transport");
            }
            _ => panic!("Expected NGAPInfos"),
        }
    }

    #[test]
    fn test_parse_ngap_no_connection_info() {
        let line = "13:20:58.310 [NGAP] TO 0080 003d UE context release complete";
        let lines = vec![line.to_string()];

        let result = NGAPParser::parse_additional_infos(&lines);
        assert!(result.is_ok());

        match result.unwrap() {
            AdditionalInfos::NGAPInfos(infos) => {
                assert_eq!(infos.connection_info, None);
                assert_eq!(infos.message_type, "UE context release complete");
            }
            _ => panic!("Expected NGAPInfos"),
        }
    }

    #[test]
    fn test_parse_ngap_invalid_direction() {
        let line = "13:20:58.310 [NGAP] INVALID 0080 003d 127.0.1.100:38412 UE context release complete";
        let lines = vec![line.to_string()];

        let result = NGAPParser::parse_additional_infos(&lines);
        assert!(result.is_err());
    }
}
