//! Merged logs: the output of `tramex-merge`.
//!
//! A merged log starts with [`MARKER`]. Every row header carries a prefix
//! `NODE key=value … | ` before the original Amarisoft header, where `NODE` is
//! `UE`, `GNB` or `MME` and `line` (required) is the header's one-based line in
//! the original Capture. A Merged row also carries its counterpart's line
//! (`ue_line=` or `mme_line=`) and the counterpart's differing header fields
//! (`ue_<key>=`); PHY rows carry their SFN epoch (`hfn=`). Continuation lines are
//! the original ones, unchanged.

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
    /// For a Merged row: the other Node of the Anchor and its row's line in that
    /// Node's Capture (from `ue_line=` or `mme_line=`)
    pub counterpart: Option<(SourceLog, usize)>,
    /// Other prefix fields, in file order
    pub fields: Vec<(String, String)>,
}

impl MergedContext {
    /// Value of the prefix field `key` (such as `hfn` or `ue_crc`), if the row has one
    pub fn field(&self, key: &str) -> Option<&str> {
        self.fields
            .iter()
            .find_map(|(name, value)| (name == key).then_some(value.as_str()))
    }

    /// Line of this row in the Capture of `node`, if the row belongs to that Node
    pub fn line_in(&self, node: SourceLog) -> Option<usize> {
        if node == self.node {
            return Some(self.line);
        }
        self.counterpart
            .and_then(|(counterpart, line)| (counterpart == node).then_some(line))
    }
}

/// Whether these lines are a merged log (marker on the first line)
pub fn is_merged<S: AsRef<str>>(lines: &[S]) -> bool {
    lines.first().is_some_and(|line| line.as_ref().trim_end() == MARKER)
}

/// Prefix label of each Node
const NODE_LABELS: [(SourceLog, &str); 3] = [(SourceLog::UE, "UE"), (SourceLog::ENB, "GNB"), (SourceLog::MME, "MME")];

/// Prefix label of a Node: `UE`, `GNB` or `MME`
pub fn node_label(node: SourceLog) -> &'static str {
    NODE_LABELS
        .iter()
        .find_map(|(candidate, label)| (*candidate == node).then_some(*label))
        .unwrap_or("GNB")
}

/// Node of a prefix label
fn node_of(label: &str) -> Option<SourceLog> {
    NODE_LABELS
        .iter()
        .find_map(|(node, candidate)| (*candidate == label).then_some(*node))
}

/// Whether a line is a prefixed row header: a Node label, then ` | ` followed by a
/// timestamped header. Body lines that merely start with `UE ` are not headers.
fn looks_prefixed(line: &str) -> bool {
    line.split_once(' ').is_some_and(|(label, _)| node_of(label).is_some())
        && line
            .split_once(SEPARATOR)
            .is_some_and(|(_, header)| starts_with_timestamp(header))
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
    let mut counterpart: Option<(SourceLog, usize)> = None;
    let mut fields: Vec<(String, String)> = Vec::new();
    for token in tokens {
        let (key, value) = token
            .split_once('=')
            .filter(|(key, value)| !key.is_empty() && !value.is_empty())
            .ok_or_else(|| format!("malformed field {token:?}"))?;
        let parse_line_number = || {
            value
                .parse::<usize>()
                .ok()
                .filter(|line| *line > 0)
                .ok_or_else(|| format!("invalid {key} {value:?}"))
        };
        let counterpart_node = match key {
            "ue_line" => Some(SourceLog::UE),
            "mme_line" => Some(SourceLog::MME),
            _ => None,
        };
        if key == "line" {
            if line_no.is_some() {
                return Err("duplicate field \"line\"".to_string());
            }
            line_no = Some(parse_line_number()?);
        } else if let Some(other) = counterpart_node {
            if counterpart.is_some() {
                return Err(format!("more than one counterpart line ({key:?})"));
            }
            if other == node {
                return Err(format!("{key:?} on a row of that same Node"));
            }
            counterpart = Some((other, parse_line_number()?));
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
    Ok((
        MergedContext {
            node,
            line,
            counterpart,
            fields,
        },
        header,
    ))
}

/// One row of a merged log, read from its prefix
#[derive(Debug, Clone)]
pub struct MergedRow {
    /// Line range of the row in the merged log (header first)
    pub lines: Range<usize>,
    /// Where the row came from
    pub context: MergedContext,
}

/// Remove the prefix of every row header in place and return the rows, in file order.
///
/// A line made of a Node label, a prefix and ` | ` before a timestamped header is a
/// row header and its prefix must be valid; any other line belongs to the row above it.
///
/// # Errors
///
/// Fails on a malformed or duplicate prefix field, or on text before the first row.
pub fn strip_prefixes(lines: &mut [String]) -> Result<Vec<MergedRow>, TramexError> {
    let mut rows: Vec<MergedRow> = Vec::new();
    for idx in 0..lines.len() {
        let line = &lines[idx];
        if !looks_prefixed(line) {
            let is_comment_or_blank = line.starts_with('#') || line.trim().is_empty();
            if rows.is_empty() && !is_comment_or_blank {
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
        if let Some(previous) = rows.last_mut() {
            previous.lines.end = idx;
        }
        rows.push(MergedRow {
            lines: idx..lines.len(),
            context,
        });
    }
    Ok(rows)
}

/// Error at a zero-based line of a merged log
fn merged_error(idx: usize, reason: String) -> TramexError {
    tramex_error!(format!("Merged log, line {}: {reason}", idx + 1), ErrorCode::FileParsing)
}
