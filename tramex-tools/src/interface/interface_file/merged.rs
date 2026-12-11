//! Merged logs: the output of `tramex-merge`.
//!
//! A merged log starts with [`MARKER`]. Every row header carries a prefix
//! `NODE key=value … | ` before the original Amarisoft header, where `NODE` is
//! `UE`, `GNB` or `MME` and `line` (required) is the header's one-based line in
//! the original Capture. Continuation lines are the original ones, unchanged.

use std::ops::Range;

use crate::errors::{ErrorCode, TramexError};
use crate::interface::interface_file::file_index::starts_with_timestamp;
use crate::interface::types::SourceLog;
use crate::tramex_error;

/// First line of every merged log
pub const MARKER: &str = "# TRAMEX-MERGED 1";

/// Separator between the prefix and the original header
const SEPARATOR: &str = " | ";

/// Where a row of a merged log came from
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedContext {
    /// Node that logged the row (`GNB` is [`SourceLog::ENB`])
    pub node: SourceLog,
    /// One-based header line in the original Capture
    pub line: usize,
    /// Other prefix fields, in file order
    pub fields: Vec<(String, String)>,
}

/// Whether these lines are a merged log (marker on the first line)
pub fn is_merged<S: AsRef<str>>(lines: &[S]) -> bool {
    lines.first().is_some_and(|line| line.as_ref().trim_end() == MARKER)
}

/// Node of a prefix label
fn node_of(label: &str) -> Option<SourceLog> {
    match label {
        "UE" => Some(SourceLog::UE),
        "GNB" => Some(SourceLog::ENB),
        "MME" => Some(SourceLog::MME),
        _ => None,
    }
}

/// Whether a line is a prefixed row header (starts with a Node label and a space)
fn looks_prefixed(line: &str) -> bool {
    line.split_once(' ').is_some_and(|(label, _)| node_of(label).is_some())
}

/// Split a prefixed header into its context and the original header
///
/// # Errors
///
/// Fails on a malformed, missing or duplicate field, or a header without timestamp
fn parse_prefix(line: &str) -> Result<(MergedContext, &str), String> {
    let (prefix, header) = line
        .split_once(SEPARATOR)
        .ok_or_else(|| format!("no '{}' after the prefix", SEPARATOR.trim()))?;
    let mut tokens = prefix.split(' ');
    let label = tokens.next().unwrap_or_default();
    let node = node_of(label).ok_or_else(|| format!("unknown node {label:?}"))?;
    let mut line_no = None;
    let mut fields: Vec<(String, String)> = Vec::new();
    for token in tokens {
        let (key, value) = token
            .split_once('=')
            .filter(|(key, value)| !key.is_empty() && !value.is_empty())
            .ok_or_else(|| format!("malformed field {token:?}"))?;
        if key == "line" {
            if line_no.is_some() {
                return Err("duplicate field \"line\"".to_string());
            }
            line_no = Some(
                value
                    .parse::<usize>()
                    .ok()
                    .filter(|line| *line > 0)
                    .ok_or_else(|| format!("invalid line {value:?}"))?,
            );
        } else if fields.iter().any(|(existing, _)| existing == key) {
            return Err(format!("duplicate field {key:?}"));
        } else {
            fields.push((key.to_string(), value.to_string()));
        }
    }
    let line = line_no.ok_or("missing field \"line\"")?;
    if !starts_with_timestamp(header) {
        return Err("original header has no HH:MM:SS.mmm timestamp".to_string());
    }
    Ok((MergedContext { node, line, fields }, header))
}

/// Rows of a merged log, read from its prefixes
#[derive(Debug, Clone, Default)]
pub struct MergedRows {
    /// Line range of each row (header first), in file order
    pub ranges: Vec<Range<usize>>,
    /// Context of each row, parallel to `ranges`
    pub contexts: Vec<MergedContext>,
}

/// Remove the prefix of every row header in place and return the rows.
///
/// A line starting with `UE `, `GNB ` or `MME ` is a row header and must carry a
/// valid prefix; any other line belongs to the row above it.
///
/// # Errors
///
/// Fails on a malformed or duplicate prefix field, or on text before the first row.
pub fn strip_prefixes(lines: &mut [String]) -> Result<MergedRows, TramexError> {
    let mut rows = MergedRows::default();
    for idx in 0..lines.len() {
        let line = &lines[idx];
        if !looks_prefixed(line) {
            let is_comment_or_blank = line.starts_with('#') || line.trim().is_empty();
            if rows.ranges.is_empty() && !is_comment_or_blank {
                return Err(merged_error(idx, "text before the first row".to_string()));
            }
            // The merger prefixes every line that starts with a timestamp.
            if starts_with_timestamp(line) {
                return Err(merged_error(idx, "row without a node prefix".to_string()));
            }
            continue;
        }
        let (context, header) = parse_prefix(line).map_err(|reason| merged_error(idx, reason))?;
        let header = header.to_string();
        lines[idx] = header;
        if let Some(previous) = rows.ranges.last_mut() {
            previous.end = idx;
        }
        rows.ranges.push(idx..lines.len());
        rows.contexts.push(context);
    }
    Ok(rows)
}

/// Error at a zero-based line of a merged log
fn merged_error(idx: usize, reason: String) -> TramexError {
    tramex_error!(format!("Merged log, line {}: {reason}", idx + 1), ErrorCode::FileParsing)
}
