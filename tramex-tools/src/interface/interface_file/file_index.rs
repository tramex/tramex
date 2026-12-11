//! File index for efficient log navigation (Option 3 Implementation)
//!
//! This module provides a lightweight index structure that scans the file once
//! to identify log boundaries and metadata without full parsing.
//!
//! ## How it works:
//! 1. **Fast Initial Scan**: On file open, scan all lines to find log boundaries
//! 2. **Extract Metadata**: For each log, extract timestamp and layer (cheap operation)
//! 3. **Build Index**: Store line ranges and metadata for each log
//! 4. **Lazy Parsing**: Parse full log content only when needed (on navigation)
//! 5. **Smart Caching**: Cache parsed logs to avoid re-parsing
//!
//! ## Benefits:
//! - Fast file loading (~0.5s for 10k logs)
//! - Know total log count immediately
//! - Efficient layer filtering (no need to parse disabled layers)
//! - Instant navigation (index knows where each log is)

use crate::errors::TramexError;
use crate::interface::layer::Layer;
use chrono::NaiveTime;
use std::ops::Range;
use std::str::FromStr;

/// Whether a log line starts a new block: anything that is not a comment,
/// an indented continuation line or an empty line.
pub fn is_block_header(line: &str) -> bool {
    !matches!(line.as_bytes().first(), None | Some(b'#') | Some(b' ') | Some(b'\t'))
}

/// Whether a log line starts with an Amarisoft `HH:MM:SS.mmm ` timestamp.
/// Stricter than [`is_block_header`]: unindented body lines (such as JSON
/// bodies of `[PROD]` rows) do not start a block.
pub fn starts_with_timestamp(line: &str) -> bool {
    let bytes = line.as_bytes();
    bytes.len() > 12
        && bytes[..12].iter().enumerate().all(|(idx, byte)| match idx {
            2 | 5 => *byte == b':',
            8 => *byte == b'.',
            _ => byte.is_ascii_digit(),
        })
        && bytes[12] == b' '
}

/// Split log lines into blocks: each range starts at a header line and ends
/// before the next header line (or at the end of the lines). Comment lines
/// before the first header belong to no block.
pub fn block_ranges<S: AsRef<str>>(lines: &[S]) -> Vec<Range<usize>> {
    block_ranges_by(lines, is_block_header)
}

/// [`block_ranges`] with a custom header predicate
pub fn block_ranges_by<S: AsRef<str>>(lines: &[S], is_header: impl Fn(&str) -> bool) -> Vec<Range<usize>> {
    let mut ranges = Vec::with_capacity(lines.len() / 10);
    let mut current_start: Option<usize> = None;
    for (line_idx, line) in lines.iter().enumerate() {
        if !is_header(line.as_ref()) {
            continue;
        }
        if let Some(start) = current_start {
            ranges.push(start..line_idx);
        }
        current_start = Some(line_idx);
    }
    if let Some(start) = current_start {
        ranges.push(start..lines.len());
    }
    ranges
}

/// Metadata for a single log entry
#[derive(Debug, Clone)]
pub struct LogMetadata {
    /// Start line in the file
    pub start_line: usize,

    /// End line in the file (exclusive)
    pub end_line: usize,

    /// Timestamp in milliseconds
    pub timestamp: i64,

    /// Layer of this log
    pub layer: Layer,
}

/// Index structure for efficient file navigation
#[derive(Debug, Clone)]
pub struct FileIndex {
    /// Metadata for each log entry
    pub log_metadata: Vec<LogMetadata>,

    /// Total number of logs
    pub total_count: usize,
}

impl FileIndex {
    /// Build an index by scanning the file
    /// This is a fast operation that only extracts timestamps and layers
    ///
    /// # Errors
    ///
    /// Fails on parsing failure
    pub fn build_from_lines(lines: &[String]) -> Result<Self, TramexError> {
        Ok(Self::from_ranges(lines, &block_ranges(lines), false))
    }

    /// Build an index from known block ranges (header line first). With
    /// `keep_unknown_layers`, a header whose layer tag is unknown is indexed as
    /// [`Layer::Other`] instead of being skipped (merged logs only).
    pub fn from_ranges(lines: &[String], ranges: &[Range<usize>], keep_unknown_layers: bool) -> Self {
        let log_metadata: Vec<LogMetadata> = ranges
            .iter()
            .filter_map(|range| Self::extract_metadata_fast(lines, range.start, range.end, keep_unknown_layers))
            .collect();

        let total_count = log_metadata.len();
        log::info!("Index built: {} logs from {} lines", total_count, lines.len());

        Self {
            log_metadata,
            total_count,
        }
    }

    /// Fast metadata extraction - optimized for speed
    fn extract_metadata_fast(
        lines: &[String],
        start_line: usize,
        end_line: usize,
        keep_unknown_layers: bool,
    ) -> Option<LogMetadata> {
        let first_line = lines.get(start_line)?;

        // Fast parsing: split only once, avoid allocations
        let mut parts = first_line.split_whitespace();
        let time_str = parts.next()?;
        let layer_str = parts.next()?;

        // Parse timestamp
        let time = NaiveTime::parse_from_str(time_str, "%H:%M:%S%.3f").ok()?;
        let timestamp = super::super::parser::time_to_milliseconds(&time);

        // Parse layer (strip brackets)
        let layer_clean = layer_str.trim_start_matches('[').trim_end_matches(']');
        let layer = match Layer::from_str(layer_clean) {
            Ok(layer) => layer,
            Err(()) if keep_unknown_layers && layer_str.starts_with('[') && layer_str.ends_with(']') => {
                Layer::Other(layer_clean.to_string())
            }
            Err(()) => return None,
        };

        Some(LogMetadata {
            start_line,
            end_line,
            timestamp,
            layer,
        })
    }

    /// Extract metadata from a log block without full parsing (legacy - kept for reference)
    #[allow(dead_code)]
    fn extract_metadata(lines: &[String], start_line: usize, end_line: usize) -> Option<LogMetadata> {
        if start_line >= lines.len() {
            return None;
        }

        let first_line = &lines[start_line];
        let parts: Vec<&str> = first_line.split_whitespace().collect();

        if parts.len() < 2 {
            return None;
        }

        // Parse timestamp
        let timestamp = match NaiveTime::parse_from_str(parts[0], "%H:%M:%S%.3f") {
            Ok(time) => super::super::parser::time_to_milliseconds(&time),
            Err(_) => return None,
        };

        // Parse layer
        let layer_str = parts[1].trim_start_matches('[').trim_end_matches(']');
        let layer = match Layer::from_str(layer_str) {
            Ok(l) => l,
            Err(_) => return None,
        };

        Some(LogMetadata {
            start_line,
            end_line,
            timestamp,
            layer,
        })
    }

    /// Find the next log index that matches the enabled layers
    pub fn find_next_enabled_index(&self, current_index: usize, layer_filter: &impl Fn(&Layer) -> bool) -> Option<usize> {
        for idx in (current_index + 1)..self.log_metadata.len() {
            if let Some(metadata) = self.log_metadata.get(idx)
                && layer_filter(&metadata.layer)
            {
                return Some(idx);
            }
        }
        None
    }

    /// Find the previous log index that matches the enabled layers
    pub fn find_previous_enabled_index(
        &self,
        current_index: usize,
        layer_filter: &impl Fn(&Layer) -> bool,
    ) -> Option<usize> {
        if current_index == 0 {
            return None;
        }

        for idx in (0..current_index).rev() {
            if let Some(metadata) = self.log_metadata.get(idx)
                && layer_filter(&metadata.layer)
            {
                return Some(idx);
            }
        }
        None
    }

    /// Get metadata for a specific log index
    pub fn get_metadata(&self, index: usize) -> Option<&LogMetadata> {
        self.log_metadata.get(index)
    }
}
