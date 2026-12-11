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

    // 3. Parse the block
    parse_block(lines_to_parse, copy_ix, false)
}

/// Parse one block (header line first) into a trace.
///
/// `header_idx` is the zero-based line of the header, used in error messages.
/// With `keep_unknown_layers`, a bracketed layer tag with no parser gives a raw
/// [`Layer::Other`] row instead of an error (merged logs only).
///
/// # Errors
///
/// Fails on parsing failure
pub fn parse_block(lines_to_parse: &[String], header_idx: usize, keep_unknown_layers: bool) -> Result<Trace, TramexError> {
    let copy_ix = header_idx;
    match lines_to_parse.first() {
        Some(first_line) => {
            let parts: Vec<&str> = first_line.split_whitespace().collect();
            if parts.len() < 2 {
                return Err(tramex_error!(
                    format!("Not enough parts in the line {:?} (line {})", first_line, copy_ix as u64 + 1),
                    ErrorCode::FileParsing
                ));
            }

            // Determine layer from [LAYER] tag
            let tag = parts[1];
            let res_layer = Layer::from_str(tag.trim_start_matches('[').trim_end_matches(']'));

            // 4. Parse the trace
            match res_layer {
                Ok(Layer::RRC) => RRCParser::parse(lines_to_parse),
                Ok(Layer::NAS) => NASParser::parse(lines_to_parse),
                Ok(Layer::NGAP) => NGAPParser::parse(lines_to_parse),
                Ok(Layer::GTPU) => GTPUParser::parse(lines_to_parse),
                Ok(Layer::PHY) => PHYParser::parse(lines_to_parse),
                Ok(layer) => BasicParser::parse_with_layer(lines_to_parse, layer),
                Err(()) if keep_unknown_layers && tag.len() > 2 && tag.starts_with('[') && tag.ends_with(']') => {
                    BasicParser::parse_with_layer(lines_to_parse, Layer::Other(tag[1..tag.len() - 1].to_string()))
                }
                Err(()) => {
                    return Err(tramex_error!(
                        format!(
                            "Unknown message type {:?} in {:?} (line {})",
                            parts[1],
                            first_line,
                            copy_ix + 1
                        ),
                        ErrorCode::ParsingLayerNotImplemented
                    ));
                }
            }
            .map_err(|err| parsing_error_to_tramex_error(err, copy_ix as u64))
        }
        None => Err(eof_error(copy_ix as u64)),
    }
}
