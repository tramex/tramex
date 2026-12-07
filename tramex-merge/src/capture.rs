//! Byte-preserving node capture scanner.

use tramex_tools::data::Trace;
use tramex_tools::interface::interface_file::utils_file::{NodeContinuations, decode_node_block, node_header};
use tramex_tools::interface::parse_config::FileMetadata;
use tramex_tools::interface::types::SourceLog;

const DAY_MS: i64 = 86_400_000;

/// A scanned node capture, preserving the original bytes for exact raw-block access.
pub struct Capture {
    /// Role assigned by the caller.
    pub source: SourceLog,
    /// Capture basename without directory components.
    pub basename: String,
    /// Metadata parsed from leading capture comments.
    pub metadata: FileMetadata,
    /// Decoded observations in capture order.
    pub events: Vec<Observation>,
    /// Number of nonblank lines not belonging to a well-formed record.
    pub malformed_lines: usize,
    /// Number of rows decoded only through the raw fallback path.
    pub raw_only_rows: usize,
    pub(crate) ul_mu: Option<u8>,
    text: String,
}

/// One decoded log record and its source location.
pub struct Observation {
    /// One-based original header line.
    pub line: usize,
    /// Midnight-unrolled timestamp in milliseconds.
    pub time_ms: i64,
    /// Decoded trace.
    pub trace: Trace,
    raw_range: std::ops::Range<usize>,
}

impl Capture {
    /// Parse a complete plain node capture while preserving exact raw record bytes.
    ///
    /// # Errors
    /// Returns a payload-free error for enriched input, role conflicts, invalid topology metadata, or an empty capture.
    pub fn parse(source: SourceLog, basename: String, mut text: String) -> Result<Self, String> {
        if text.starts_with("# TRAMEX-ENRICHED")
            || text
                .strip_prefix('\u{feff}')
                .is_some_and(|rest| rest.starts_with("# TRAMEX-ENRICHED"))
        {
            return Err("input is an enriched merged log, not a node capture".to_owned());
        }
        if text.starts_with('\u{feff}') {
            text.remove(0);
        }

        let mut preamble = Vec::new();
        let mut blocks: Vec<(usize, std::ops::Range<usize>, Vec<String>)> = Vec::new();
        let mut malformed_lines = 0usize;
        let mut current: Option<(usize, usize, Vec<String>, NodeContinuations)> = None;
        let mut cursor = 0usize;
        let mut line_number = 0usize;
        let mut seen_event = false;

        for piece in text.split_inclusive('\n') {
            line_number += 1;
            let start = cursor;
            cursor += piece.len();
            let without_newline = piece.strip_suffix('\n').unwrap_or(piece);
            let line_text = without_newline.strip_suffix('\r').unwrap_or(without_newline).to_owned();
            let is_header = !line_text.starts_with([' ', '\t']) && node_header(&line_text).is_some();

            if is_header {
                if let Some((line, block_start, lines, _)) = current.take() {
                    blocks.push((line, block_start..start, lines));
                }
                seen_event = true;
                let tag = node_header(&line_text).map_or("", |header| header.layer_tag);
                let continuations = NodeContinuations::new(tag);
                current = Some((line_number, start, vec![line_text], continuations));
            } else if let Some((_, _, lines, continuations)) = current.as_mut()
                && continuations.accepts(&line_text)
            {
                lines.push(line_text);
            } else {
                if let Some((line, block_start, lines, _)) = current.take() {
                    blocks.push((line, block_start..start, lines));
                }
                if !seen_event && line_text.starts_with('#') {
                    preamble.push(line_text);
                } else if !seen_event && (line_text.starts_with([' ', '\t']) || line_text.trim().is_empty()) {
                    // Rotated preambles can contain indented metadata; it is not an event continuation.
                } else if seen_event && line_text.starts_with('#') {
                    // Comments outside the preamble are not event evidence.
                } else if !line_text.trim().is_empty() {
                    malformed_lines += 1;
                }
            }
        }
        if let Some((line, block_start, lines, _)) = current.take() {
            blocks.push((line, block_start..text.len(), lines));
        }

        let metadata = FileMetadata::parse_from_lines(&preamble);
        if metadata.source.is_some_and(|declared| declared != source) {
            return Err("capture metadata source conflicts with the supplied role".to_owned());
        }
        let cells = metadata_json_cells(&preamble);
        let cell_lines = preamble.iter().filter(|line| line.trim_start().starts_with("# Cell")).count();
        if source != SourceLog::MME && (cells.is_some_and(|count| count > 1) || cell_lines > 1) {
            return Err("radio capture declares multiple cells".to_owned());
        }
        let ul_mu = metadata_json_ul_mu(&preamble).or_else(|| cell_ul_mu(&preamble));

        let mut events = Vec::with_capacity(blocks.len());
        let mut raw_only_rows = 0usize;
        let mut high_watermark = None;
        let mut day_offset = 0i64;
        for (line, range, lines) in blocks {
            let (trace, raw_only) =
                decode_node_block(&lines, line, true).map_err(|_| "unable to decode capture record".to_owned())?;
            let raw_day_time = trace.timestamp;
            let mut candidate = raw_day_time + day_offset;
            if let Some(high) = high_watermark {
                if candidate - high > DAY_MS / 2 {
                    candidate -= DAY_MS;
                } else if high - candidate > DAY_MS / 2 {
                    candidate += DAY_MS;
                }
            }
            day_offset = candidate - raw_day_time;
            high_watermark = Some(high_watermark.map_or(candidate, |high: i64| high.max(candidate)));
            raw_only_rows += usize::from(raw_only);
            events.push(Observation {
                line,
                time_ms: candidate,
                trace,
                raw_range: range,
            });
        }
        if events.is_empty() {
            return Err("capture contains no log records".to_owned());
        }
        Ok(Self {
            source,
            basename,
            metadata,
            events,
            malformed_lines,
            raw_only_rows,
            ul_mu,
            text,
        })
    }

    /// Return the exact original bytes of one record, including its terminating newline when present.
    pub fn raw_block(&self, index: usize) -> &str {
        &self.text[self.events[index].raw_range.clone()]
    }
}

fn metadata_json_cells(lines: &[String]) -> Option<usize> {
    let json = metadata_json(lines)?;
    Some(json.get("cells")?.as_object()?.len())
}

fn metadata_json_ul_mu(lines: &[String]) -> Option<u8> {
    let json = metadata_json(lines)?;
    let cells = json.get("cells")?.as_object()?;
    let mut values = cells.values().filter_map(|cell| cell.get("ul_mu")?.as_u64());
    let first = values.next()?;
    u8::try_from(first).ok()
}

fn cell_ul_mu(lines: &[String]) -> Option<u8> {
    lines
        .iter()
        .filter(|line| line.trim_start().starts_with("# Cell"))
        .find_map(|line| {
            line.split_whitespace()
                .find_map(|token| token.strip_prefix("ul_mu="))
                .and_then(|value| value.parse().ok())
        })
}

fn metadata_json(lines: &[String]) -> Option<serde_json::Value> {
    let line = lines.iter().rev().find_map(|line| line.trim().strip_prefix("# Metadata:"))?;
    serde_json::from_str(line.trim()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_preserves_crlf_unknown_hex_and_unrolls_midnight() {
        let text = concat!(
            "# Metadata:{\"src\":\"ENB\",\"cells\":{\"1\":{\"ul_mu\":1}}}\r\n",
            "23:59:59.998 [PHY] DL 019f 01 479f 1023.19 PDSCH: harq=0 k1=2 prb=0:1 symb=0:1 rv_idx=0 tb_len=5\r\n",
            "  continuation\r\n",
            "00:00:00.001 [XYZ] unknown\r\n",
            "00:00:00.000 [Rx] FROM 1.2.3.4:5 x\r\n",
            "  0000  ab cd\r\n",
        );
        let capture = Capture::parse(SourceLog::ENB, "gnb.log".to_owned(), text.to_owned()).unwrap();
        assert_eq!(capture.events.len(), 3);
        assert_eq!(capture.events[0].time_ms, 86_399_998);
        assert_eq!(capture.events[1].time_ms, 86_400_001);
        assert_eq!(capture.events[2].time_ms, 86_400_000);
        assert_eq!(
            capture.raw_block(0),
            "23:59:59.998 [PHY] DL 019f 01 479f 1023.19 PDSCH: harq=0 k1=2 prb=0:1 symb=0:1 rv_idx=0 tb_len=5\r\n  continuation\r\n"
        );
        assert!(capture.raw_block(2).contains("ab cd"));
        assert_eq!(capture.ul_mu, Some(1));
        assert!(Capture::parse(SourceLog::ENB, "x.log".to_owned(), "# TRAMEX-ENRICHED 2\n".to_owned()).is_err());
    }
    #[test]
    fn parse_preserves_bare_prod_json_roots_and_skips_rotated_metadata() {
        let text = concat!(
            "  rotated metadata continuation\n",
            "12:00:00.000 [PROD] IP-SIM\n",
            "{\n",
            "  \"key\": 1\n",
            "}\n",
            "{\n",
            "  \"key\": 2\n",
            "}\n",
            "12:00:00.001 [IMS] next\n",
        );
        let capture = Capture::parse(SourceLog::ENB, "gnb.log".to_owned(), text.to_owned()).unwrap();
        assert_eq!(capture.events.len(), 2);
        assert_eq!(capture.malformed_lines, 0);
        assert_eq!(
            capture.raw_block(0),
            "12:00:00.000 [PROD] IP-SIM\n{\n  \"key\": 1\n}\n{\n  \"key\": 2\n}\n"
        );
        assert_eq!(capture.raw_block(1), "12:00:00.001 [IMS] next\n");
    }
}
