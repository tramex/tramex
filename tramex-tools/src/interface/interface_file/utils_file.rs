//! utils functions for file interface

use std::str::FromStr;

use crate::errors::ErrorCode;
use crate::interface::parser::{FileParser, parsing_error_to_tramex_error};
use crate::tramex_error;
use crate::{
    data::Trace,
    errors::TramexError,
    interface::{
        layer::Layer,
        parser::{
            eof_error, parser_basic::BasicParser, parser_gtpu::GTPUParser, parser_nas::NASParser, parser_ngap::NGAPParser,
            parser_phy::PHYParser, parser_rrc::RRCParser,
        },
    },
};

/// Header fields shared by plain and enriched node-log scanning.
pub struct NodeHeader<'a> {
    /// Original timestamp in milliseconds since midnight.
    pub timestamp: i64,
    /// Bracketed layer tag without its brackets.
    pub layer_tag: &'a str,
}

/// Parse the timestamp and bracketed layer tag at the start of an original node-log header.
pub fn node_header(line: &str) -> Option<NodeHeader<'_>> {
    let mut parts = line.split_whitespace();
    let time = chrono::NaiveTime::parse_from_str(parts.next()?, "%H:%M:%S%.3f").ok()?;
    let tag = parts.next()?.strip_prefix('[')?.strip_suffix(']')?;
    if tag.is_empty() || tag.chars().any(|c| c.is_control() || matches!(c, '[' | ']')) {
        return None;
    }
    Some(NodeHeader {
        timestamp: crate::interface::parser::time_to_milliseconds(&time),
        layer_tag: tag,
    })
}

/// Stateful continuation matcher for original node blocks.
///
/// Amarisoft PROD rows can pretty-print root JSON braces at column zero. Only those
/// exact bare braces are accepted in addition to ordinary indented or blank continuations.
#[derive(Default)]
pub struct NodeContinuations {
    /// Whether the original layer is the Amarisoft PROD layer.
    prod: bool,
    /// Whether a bare root JSON object is currently open.
    json_open: bool,
}

impl NodeContinuations {
    /// Create a continuation matcher for a bracketed layer tag.
    pub fn new(layer_tag: &str) -> Self {
        Self {
            prod: layer_tag == "PROD",
            ..Self::default()
        }
    }

    /// Whether `line` belongs to the current original record.
    pub fn accepts(&mut self, line: &str) -> bool {
        if line.starts_with(' ') || line.starts_with('\t') || line.trim().is_empty() {
            return true;
        }
        if !self.prod {
            return false;
        }
        if line == "{" && !self.json_open {
            self.json_open = true;
            return true;
        }
        if line == "}" && self.json_open {
            self.json_open = false;
            return true;
        }
        false
    }
}

/// Decode one original node block through the specialized parser for its layer.
///
/// When `allow_raw` is set, unknown layer tags and malformed specialized payloads are
/// preserved as raw navigable rows; plain-file parsing keeps the legacy strict errors.
///
/// # Errors
/// Returns a file parsing error when the header is invalid, when an unknown layer is
/// not allowed, or when the selected parser cannot decode the block in strict mode.
pub fn decode_node_block(lines: &[String], line_index: usize, allow_raw: bool) -> Result<(Trace, bool), TramexError> {
    let Some(first_line) = lines.first() else {
        return Err(eof_error(line_index as u64));
    };
    let header = if allow_raw { node_header(first_line) } else { None };
    if allow_raw && header.is_none() {
        return Err(tramex_error!(
            format!("Invalid node log header (line {})", line_index + 1),
            ErrorCode::FileParsing
        ));
    }

    let mut parts = first_line.split_whitespace();
    let _time_token = parts.next();
    let Some(layer_token) = parts.next() else {
        return Err(tramex_error!(
            format!("Not enough parts in a log header (line {})", line_index + 1),
            ErrorCode::FileParsing
        ));
    };
    let tag = header.map_or_else(
        || layer_token.trim_start_matches('[').trim_end_matches(']'),
        |parsed| parsed.layer_tag,
    );
    let res_layer = Layer::from_str(tag);

    let (layer, unsupported) = match res_layer {
        Ok(layer) => (layer, false),
        Err(()) if allow_raw => (Layer::Other(tag.to_owned()), true),
        Err(()) => {
            return Err(tramex_error!(
                format!(
                    "Unknown message type {:?} in a log header (line {})",
                    layer_token,
                    line_index + 1
                ),
                ErrorCode::ParsingLayerNotImplemented
            ));
        }
    };

    let specialized = match layer {
        Layer::RRC => Some(RRCParser::parse(lines)),
        Layer::NAS => Some(NASParser::parse(lines)),
        Layer::NGAP => Some(NGAPParser::parse(lines)),
        Layer::GTPU => Some(GTPUParser::parse(lines)),
        Layer::PHY => Some(PHYParser::parse(lines)),
        _ => None,
    };

    if let Some(result) = specialized {
        return match result {
            Ok(trace) => Ok((trace, false)),
            Err(_) if allow_raw => BasicParser::parse_with_layer(lines, layer)
                .map(|trace| (trace, true))
                .map_err(|basic_err| parsing_error_to_tramex_error(basic_err, line_index as u64)),
            Err(err) => Err(parsing_error_to_tramex_error(err, line_index as u64)),
        };
    }

    BasicParser::parse_with_layer(lines, layer)
        .map(|trace| (trace, unsupported))
        .map_err(|err| parsing_error_to_tramex_error(err, line_index as u64))
}

/// Function that parses one log
/// # Arguments
/// * `lines` - The lines to parse
/// * `ix` - The index of the current line
/// # Returns
/// * `Result<Trace, TramexError>` - The parsed trace or an error
/// # Note
/// Should receive only one block instead of the full remaining text ?
///
/// # Errors
///
/// Fails on parsing failure
pub fn parse_one_block(lines: &[String], ix: &mut usize) -> Result<Trace, TramexError> {
    // no more lines to read
    if lines.is_empty() {
        return Err(eof_error(*ix as u64));
    }

    // 1. Block Boundary Detection
    let mut start_line = 0;
    let mut end_line = 0;
    let mut should_stop = false;
    for one_line in lines.iter() {
        end_line += 1;
        if one_line.starts_with('#') {
            start_line += 1;
            continue; // Skip comments
        } else if one_line.starts_with(' ') || one_line.starts_with('\t') || one_line.trim().is_empty() {
            continue; // Keep continuation lines
        } else {
            if should_stop {
                end_line -= 1;
                break;
            }
            should_stop = true;
        }
    }

    if end_line == 1 && (lines[0].starts_with(' ') || lines[0].starts_with('\t') || lines[0].trim().is_empty()) {
        return Err(eof_error(*ix as u64));
    }

    // 2. Extract lines to parse
    let lines_to_parse = &lines[start_line..end_line];
    let copy_ix = *ix + start_line;
    *ix += end_line;

    // 3. Parse the first line and dispatch to its layer decoder
    decode_node_block(lines_to_parse, copy_ix, false).map(|(trace, _)| trace)
}
