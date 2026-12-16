//! Connection type and file metadata parsing

use std::fmt;

use crate::interface::types::SourceLog;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
/// Technology enum
pub enum Technology {
    /// LTE (4G) connection
    LTE,
    /// NR (5G) connection
    NR,
    /// Unknown connection type
    #[default]
    Unknown,
}

impl fmt::Display for Technology {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Technology::LTE => write!(f, "LTE (4G)"),
            Technology::NR => write!(f, "NR (5G)"),
            Technology::Unknown => write!(f, "--"),
        }
    }
}

/// What to add to each Node's timestamps in a merged log to get the gNB's clock, in ms.
/// All 0 outside merged logs, where every row has the same clock.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClockOffsets {
    /// Offset of the UE's clock
    pub ue_ms: i64,
    /// Offset of the core's clock
    pub mme_ms: i64,
}

impl ClockOffsets {
    /// Offsets of a `# Tramex-Inputs:` header line; 0 for a Capture that was not given
    fn from_merge_inputs(json: &serde_json::Value) -> Self {
        let offset = |key: &str| json.get(key).and_then(serde_json::Value::as_i64).unwrap_or(0);
        Self {
            ue_ms: offset("ue_offset_ms"),
            mme_ms: offset("mme_offset_ms"),
        }
    }

    /// Offset of the clock of `node`
    pub fn of(&self, node: Option<SourceLog>) -> i64 {
        match node {
            Some(SourceLog::UE) => self.ue_ms,
            Some(SourceLog::MME) => self.mme_ms,
            _ => 0,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
/// File metadata extracted from header comments
pub struct FileMetadata {
    /// Technology (LTE or NR)
    pub technology: Technology,

    /// Cell information (raw line)
    pub cell_info: Option<String>,

    /// Version information
    pub version: Option<String>,

    /// Started timestamp
    pub started_on: Option<String>,

    /// Rotated timestamp
    pub rotated_on: Option<String>,

    /// Physical Cell ID (PCI)
    pub pci: Option<u16>,

    /// Mode (TDD or FDD)
    pub mode: Option<String>,

    /// Frequency (ARFCN - nr_arfcn or earfcn)
    pub arfcn: Option<u32>,

    /// Number of resource blocks
    pub n_rb: Option<u16>,

    /// Downlink numerology; slots per subframe are 2 raised to this value.
    pub dl_mu: Option<u8>,

    /// SSB numerology
    pub ssb_mu: Option<u8>,

    /// CORESET0 PRBs as (start, length)
    pub coreset0_prb: Option<(u16, u16)>,

    /// CORESET0 index (MIB `controlResourceSetZero`)
    pub coreset0_idx: Option<u8>,

    /// IO mode (based on the n_layer_ul & n_layer_dl)
    pub io_mode: Option<String>,

    /// SSB configuration lines from header comments (multiple SSBs possible)
    pub ssb_info: Vec<String>,

    /// Node that produced the logs (perspective for association search)
    pub source: Option<SourceLog>,

    /// Clock offsets of the Nodes of a merged log
    pub clock_offsets: ClockOffsets,
}

impl FileMetadata {
    /// Parse file metadata from header lines (lines starting with #)
    pub fn parse_from_lines(lines: &[String]) -> Self {
        let mut metadata = FileMetadata::default();
        // "# Metadata:{json}" line: values take priority over everything else
        let mut metadata_json: Option<String> = None;

        for line in lines {
            // println!("Line: {}", line);
            let trimmed = line.trim();

            // Stop parsing when we hit a non-comment line
            if !trimmed.starts_with('#') {
                break;
            }

            // Amarisoft JSON metadata line (kept aside, applied after the loop)
            if let Some(json) = trimmed.strip_prefix("# Metadata:") {
                metadata_json = Some(json.trim().to_string());
            }

            // Clock offsets of a merged log
            if let Some(json) = trimmed.strip_prefix("# Tramex-Inputs:") {
                match serde_json::from_str(json) {
                    Ok(json) => metadata.clock_offsets = ClockOffsets::from_merge_inputs(&json),
                    Err(err) => log::warn!("Invalid JSON in '# Tramex-Inputs:' header line: {}", err),
                }
            }

            // Parse connection type from Cell line
            if trimmed.starts_with("# Cell") {
                metadata.cell_info = Some(trimmed.to_string());

                // Parse technology
                if trimmed.contains("nr_arfcn") {
                    metadata.technology = Technology::NR;
                } else if trimmed.contains("earfcn") {
                    metadata.technology = Technology::LTE;
                }

                // Parse PCI
                if let Some(pci_value) = Self::extract_value(trimmed, "pci=") {
                    metadata.pci = pci_value.parse().ok();
                }

                // Parse mode (TDD/FDD)
                if let Some(mode_value) = Self::extract_value(trimmed, "mode=") {
                    metadata.mode = Some(mode_value.to_uppercase());
                }

                // Parse ARFCN (try nr_arfcn first, then earfcn)
                if let Some(arfcn_value) = Self::extract_value(trimmed, "nr_arfcn=") {
                    metadata.arfcn = arfcn_value.parse().ok();
                } else if let Some(arfcn_value) = Self::extract_value(trimmed, "earfcn=") {
                    metadata.arfcn = arfcn_value.parse().ok();
                }

                // Parse n_rb
                if let Some(n_rb_value) = Self::extract_value(trimmed, "n_rb_dl=") {
                    metadata.n_rb = n_rb_value.parse().ok();
                    if let Some(n_rb_ul_value) = Self::extract_value(trimmed, "n_rb_ul=")
                        && n_rb_ul_value != n_rb_value
                    {
                        log::error!(
                            "n_rb_dl and n_rb_ul are different: {} and {}, this is not supported n_rb_dl has been used",
                            n_rb_value,
                            n_rb_ul_value
                        );
                    }
                }

                // Parse dl_mu for N_slots_per_subframe = 2^dl_mu
                metadata.dl_mu = Self::extract_value(trimmed, "dl_mu=").and_then(|value| value.parse().ok());
                metadata.ssb_mu = Self::extract_value(trimmed, "ssb_mu=").and_then(|value| value.parse().ok());
                metadata.coreset0_prb = Self::extract_value(trimmed, "coreset0_prb=").and_then(Self::parse_range);
                metadata.coreset0_idx = Self::extract_value(trimmed, "coreset0_idx=").and_then(|value| value.parse().ok());

                // Parse IO mode
                if let Some(dl_layers) = Self::extract_value(trimmed, "n_layer_dl=")
                    && let Some(ul_layers) = Self::extract_value(trimmed, "n_layer_ul=")
                    && let (Ok(dl_layers), Ok(ul_layers)) = (dl_layers.parse::<u64>(), ul_layers.parse::<u64>())
                {
                    metadata.io_mode = Some(Self::io_mode(dl_layers, ul_layers));
                }
            }

            // Parse SSB header lines (collect all, not just first)
            if trimmed.starts_with("# SSB:") {
                metadata.ssb_info.push(trimmed.to_string());
            }

            // Node that produced the logs (perspective for association search)
            if trimmed.starts_with("# lteue version") {
                metadata.source = Some(SourceLog::UE);
            } else if trimmed.starts_with("# lteenb version") {
                metadata.source = Some(SourceLog::ENB);
            } else if trimmed.starts_with("# ltemme version") || trimmed.starts_with("# mme version") {
                metadata.source = Some(SourceLog::MME);
            }

            // Parse version
            if trimmed.starts_with("# lteenb version")
                || trimmed.starts_with("# lteue version")
                || trimmed.starts_with("# ltemme version")
                || trimmed.starts_with("# mme version")
            {
                metadata.version = Some(trimmed.trim_start_matches('#').trim().to_string());
            }

            // Parse started timestamp
            if trimmed.starts_with("# Started on") {
                metadata.started_on = Some(trimmed.trim_start_matches("# Started on").trim().to_string());
            }

            // Parse started timestamp
            if trimmed.starts_with("# Rotated on") {
                metadata.rotated_on = Some(trimmed.trim_start_matches("# Rotated on").trim().to_string());
            }
        }

        // The JSON "# Metadata:" line wins over every other header line,
        // whatever its position in the header
        if let Some(json_text) = metadata_json {
            match serde_json::from_str::<serde_json::Value>(&json_text) {
                Ok(json) => metadata.apply_json_metadata(&json),
                Err(err) => log::warn!("Invalid JSON in '# Metadata:' header line: {}", err),
            }
        }

        log::info!("Parsed file metadata: {:#?}", metadata);
        metadata
    }

    /// Apply the values of an Amarisoft "# Metadata:" JSON line.
    ///
    /// JSON values take priority over everything parsed from the other header
    /// lines: only fields present and valid in the JSON are applied, the rest
    /// keep whatever the header lines produced.
    fn apply_json_metadata(&mut self, json: &serde_json::Value) {
        // Version: "{model} version {version}" (or just the version)
        if let Some(version) = json.get("version").and_then(|v| v.as_str()) {
            self.version = Some(match json.get("model").and_then(|v| v.as_str()) {
                Some(model) => format!("{} version {}", model, version),
                None => version.to_string(),
            });
        }

        // Source: "src", else "model" — GNB counts as ENB
        if let Some(src) = json.get("src").or_else(|| json.get("model")).and_then(|v| v.as_str()) {
            match src.to_ascii_uppercase().as_str() {
                "UE" => self.source = Some(SourceLog::UE),
                "ENB" | "GNB" => self.source = Some(SourceLog::ENB),
                "MME" => self.source = Some(SourceLog::MME),
                _ => (),
            }
        }

        // First cell by key order; without cells only top-level fields apply
        let Some((cell_key, cell)) = json
            .get("cells")
            .and_then(|c| c.as_object())
            .and_then(|cells| cells.iter().next())
        else {
            return;
        };

        // Technology: "rat", else "type", else "is_nr"
        if let Some(rat) = cell.get("rat").and_then(|v| v.as_str()) {
            if rat.eq_ignore_ascii_case("nr") {
                self.technology = Technology::NR;
            } else if rat.eq_ignore_ascii_case("lte") {
                self.technology = Technology::LTE;
            }
        } else if let Some(cell_type) = cell.get("type").and_then(|v| v.as_str()) {
            if cell_type.eq_ignore_ascii_case("nr") {
                self.technology = Technology::NR;
            } else if cell_type.eq_ignore_ascii_case("lte") {
                self.technology = Technology::LTE;
            }
        } else if let Some(is_nr) = cell.get("is_nr").and_then(|v| v.as_bool()) {
            self.technology = if is_nr { Technology::NR } else { Technology::LTE };
        }

        if let Some(pci) = cell.get("pci").and_then(|v| v.as_u64())
            && let Ok(pci) = u16::try_from(pci)
        {
            self.pci = Some(pci);
        }

        if let Some(mode) = cell.get("mode").and_then(|v| v.as_str()) {
            self.mode = Some(mode.to_uppercase());
        }

        for key in ["nr_arfcn", "dl_nr_arfcn", "dl_earfcn", "earfcn"] {
            if let Some(arfcn) = cell.get(key).and_then(|v| v.as_u64())
                && let Ok(arfcn) = u32::try_from(arfcn)
            {
                self.arfcn = Some(arfcn);
                break;
            }
        }

        if let Some(n_rb) = cell.get("n_rb_dl").and_then(|v| v.as_u64()) {
            if let Ok(n_rb_value) = u16::try_from(n_rb) {
                self.n_rb = Some(n_rb_value);
            }
            if let Some(n_rb_ul) = cell.get("n_rb_ul").and_then(|v| v.as_u64())
                && n_rb_ul != n_rb
            {
                log::error!(
                    "n_rb_dl and n_rb_ul are different: {} and {}, this is not supported n_rb_dl has been used",
                    n_rb,
                    n_rb_ul
                );
            }
        }

        if let Some(dl_mu) = cell.get("dl_mu").and_then(|v| v.as_u64())
            && let Ok(dl_mu) = u8::try_from(dl_mu)
        {
            self.dl_mu = Some(dl_mu);
        }

        let as_u8 = |key: &str| cell.get(key).and_then(|v| v.as_u64()).and_then(|v| u8::try_from(v).ok());
        self.ssb_mu = as_u8("ssb_mu").or(self.ssb_mu);
        self.coreset0_idx = as_u8("coreset0_idx").or(self.coreset0_idx);
        self.coreset0_prb = cell
            .get("coreset0_prb")
            .and_then(|v| v.as_str())
            .and_then(Self::parse_range)
            .or(self.coreset0_prb);

        if let (Some(dl_layers), Some(ul_layers)) = (
            cell.get("n_layer_dl").and_then(|v| v.as_u64()),
            cell.get("n_layer_ul").and_then(|v| v.as_u64()),
        ) {
            self.io_mode = Some(Self::io_mode(dl_layers, ul_layers));
        }

        // SSB list in the JSON replaces the "# SSB:" header lines
        if let Some(ssb) = cell.get("ssb").and_then(|v| v.as_array())
            && !ssb.is_empty()
        {
            self.ssb_info = ssb.iter().map(Self::format_ssb_line).collect();
        }

        // UE exports have no "# Cell" line: synthesize a short summary
        if self.cell_info.is_none() {
            self.cell_info = Some(Self::summarize_cell(cell_key, cell));
        }
    }

    /// IO mode from the number of layers.
    /// MI = Multiple Input (ul_layers > 1), SI = Single Input (ul_layers == 1)
    /// MO = Multiple Output (dl_layers > 1), SO = Single Output (dl_layers == 1)
    fn io_mode(dl_layers: u64, ul_layers: u64) -> String {
        let input = if ul_layers > 1 { "MI" } else { "SI" };
        let output = if dl_layers > 1 { "MO" } else { "SO" };
        format!("{}{}", input, output)
    }

    /// Format a JSON SSB entry as a "# SSB:" header line, the format consumed
    /// by `parse_ssb_config` (prb=[a,b] → "a:b", symb → first value).
    fn format_ssb_line(entry: &serde_json::Value) -> String {
        let mut line = String::from("# SSB:");
        for key in ["id", "arfcn", "mu", "L", "period", "offset", "k_ssb"] {
            if let Some(value) = entry.get(key) {
                line.push_str(&format!(" {}={}", key, value));
            }
        }
        if let Some(prb) = entry.get("prb").and_then(|v| v.as_array())
            && let Some(first) = prb.first()
        {
            match prb.get(1) {
                Some(second) => line.push_str(&format!(" prb={}:{}", first, second)),
                None => line.push_str(&format!(" prb={}", first)),
            }
        }
        if let Some(symb) = entry.get("symb").and_then(|v| v.as_array())
            && let Some(first) = symb.first()
        {
            line.push_str(&format!(" symb={}", first));
        }
        line
    }

    /// Short "Cell" summary used as cell_info when no "# Cell" line exists
    fn summarize_cell(key: &str, cell: &serde_json::Value) -> String {
        // Strings without their JSON quotes, other values as-is
        let fmt = |v: &serde_json::Value| v.as_str().map_or_else(|| v.to_string(), str::to_owned);
        let mut summary = format!("Cell {}:", key);
        for k in ["rat", "pci"] {
            if let Some(value) = cell.get(k) {
                summary.push_str(&format!(" {}={}", k, fmt(value)));
            }
        }
        for k in ["nr_arfcn", "dl_nr_arfcn", "dl_earfcn", "earfcn"] {
            if let Some(value) = cell.get(k) {
                summary.push_str(&format!(" arfcn={}", fmt(value)));
                break;
            }
        }
        for k in ["mode", "n_rb_dl"] {
            if let Some(value) = cell.get(k) {
                summary.push_str(&format!(" {}={}", k, fmt(value)));
            }
        }
        summary
    }

    /// Parse a "start:length" range
    fn parse_range(value: &str) -> Option<(u16, u16)> {
        let (start, length) = value.split_once(':')?;
        Some((start.parse().ok()?, length.parse().ok()?))
    }

    /// Extract a value from a key=value pair in a string
    fn extract_value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
        line.find(key).map(|start| {
            let value_start = start + key.len();
            let rest = &line[value_start..];
            // Find the end of the value (space or end of string)
            let end = rest.find(' ').unwrap_or(rest.len());
            &rest[..end]
        })
    }

    /// Get a specific header value by key
    pub fn get_header_value(&self, key: &str) -> Option<String> {
        match key {
            "technology" => Some(self.technology.to_string()),
            "version" => self.version.clone(),
            "started_on" => self.started_on.clone(),
            "rotated_on" => self.rotated_on.clone(),
            "cell_info" => self.cell_info.clone(),
            "pci" => self.pci.map(|v| v.to_string()),
            "mode" => self.mode.clone(),
            "arfcn" => self.arfcn.map(|v| v.to_string()),
            "io_mode" => self.io_mode.clone(),
            "source" => self.source.map(|s| format!("{s:?}")),
            "dl_mu" => self.dl_mu.map(|v| v.to_string()),
            "ssb_info" => {
                if self.ssb_info.is_empty() {
                    None
                } else {
                    Some(self.ssb_info.join("; "))
                }
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;

    const UE_METADATA_LINE: &str = "# Metadata:{\"model\":\"UE\",\"version\":\"2025-12-12\",\"cells\":{\"0\":{\"type\":\"NR\",\"pci\":500,\"dl_earfcn\":632628,\"mode\":\"TDD\",\"uldl_config\":0,\"sp_config\":0,\"n_rb_dl\":106,\"n_rb_ul\":106,\"ul_earfcn\":632628,\"ul_carrier_freq_offset\":0,\"cell_id\":0,\"rat\":\"nr\",\"is_nr\":true,\"dl_mu\":1,\"ul_mu\":1,\"sib1Decoded\":true}},\"info\":\"137.194.194.36:9002\",\"src\":\"UE\"}";

    const GNB_METADATA_LINE: &str = "# Metadata:{\"model\":\"ENB\",\"version\":\"2024-03-15\",\"cells\":{\"1\":{\"dl_nr_arfcn\":630328,\"ul_nr_arfcn\":630328,\"n_rb_dl\":51,\"n_rb_ul\":51,\"dl_mu\":1,\"ul_mu\":1,\"mode\":\"TDD\",\"rat\":\"nr\",\"cell_id\":1,\"nr_arfcn\":630328,\"pci\":500,\"ssb\":[{\"id\":0,\"arfcn\":630336,\"mu\":1,\"L\":8,\"period\":20,\"offset\":0,\"k_ssb\":20,\"prb\":[15,21],\"symb\":[2]}]}},\"info\":\"137.194.194.36:9001\",\"src\":\"ENB\"}";

    const CELL_LINE: &str = "# Cell 0x01: nr_arfcn=1 pci=1 mode=FDD n_rb_dl=25 n_rb_ul=25 dl_mu=0 ul_mu=0";
    const SSB_LINE: &str = "# SSB: id=1 arfcn=1 mu=0 L=4 period=5 offset=0 k_ssb=0 prb=0:5 symb=0";
    const SYNTH_SSB: &str = "# SSB: id=0 arfcn=630336 mu=1 L=8 period=20 offset=0 k_ssb=20 prb=15:21 symb=2";

    fn lines(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn ue_metadata_line_fills_metadata() {
        let metadata = FileMetadata::parse_from_lines(&lines(&[
            "# lteue version 2025-12-12, gcc 9.2.1",
            UE_METADATA_LINE,
            "10:31:59.307 [NAS] -  0001 New state : 5GMM-NULL   CM-IDLE",
        ]));

        assert_eq!(metadata.technology, Technology::NR);
        assert_eq!(metadata.pci, Some(500));
        assert_eq!(metadata.mode.as_deref(), Some("TDD"));
        assert_eq!(metadata.arfcn, Some(632628));
        assert_eq!(metadata.n_rb, Some(106));
        assert_eq!(metadata.io_mode, None);
        assert_eq!(metadata.dl_mu, Some(1));
        assert_eq!(metadata.version.as_deref(), Some("UE version 2025-12-12"));
        assert_eq!(metadata.source, Some(SourceLog::UE));
        assert!(metadata.cell_info.is_some());
    }

    #[test]
    fn ltemme_version_sets_mme_source() {
        let metadata = FileMetadata::parse_from_lines(&lines(&[
            "# ltemme version 2026-06-12, gcc 9.2.1",
            "10:32:20.160 [NGAP] -  Connecting to 127.0.1.100:38412",
        ]));

        assert_eq!(metadata.source, Some(SourceLog::MME));
        assert_eq!(metadata.version.as_deref(), Some("ltemme version 2026-06-12, gcc 9.2.1"));
    }

    #[test]
    fn metadata_line_takes_priority_over_cell_and_ssb_lines() {
        let metadata = FileMetadata::parse_from_lines(&lines(&[
            CELL_LINE,
            SSB_LINE,
            GNB_METADATA_LINE,
            "10:32:20.160 [NGAP] -  Connecting to 127.0.1.100:38412",
        ]));

        assert_eq!(metadata.technology, Technology::NR);
        assert_eq!(metadata.pci, Some(500));
        assert_eq!(metadata.mode.as_deref(), Some("TDD"));
        assert_eq!(metadata.arfcn, Some(630328));
        assert_eq!(metadata.n_rb, Some(51));
        assert_eq!(metadata.io_mode, None);
        assert_eq!(metadata.dl_mu, Some(1));
        assert_eq!(metadata.ssb_info, vec![SYNTH_SSB.to_string()]);
        assert_eq!(metadata.cell_info.as_deref(), Some(CELL_LINE));
        assert_eq!(metadata.source, Some(SourceLog::ENB));
    }

    #[test]
    fn metadata_line_wins_even_before_cell_line() {
        let metadata = FileMetadata::parse_from_lines(&lines(&[
            GNB_METADATA_LINE,
            CELL_LINE,
            SSB_LINE,
            "10:32:20.160 [NGAP] -  Connecting to 127.0.1.100:38412",
        ]));

        assert_eq!(metadata.pci, Some(500));
        assert_eq!(metadata.mode.as_deref(), Some("TDD"));
        assert_eq!(metadata.arfcn, Some(630328));
        assert_eq!(metadata.n_rb, Some(51));
        assert_eq!(metadata.ssb_info, vec![SYNTH_SSB.to_string()]);
    }

    #[test]
    fn invalid_metadata_json_keeps_header_values() {
        let metadata = FileMetadata::parse_from_lines(&lines(&[
            CELL_LINE,
            "# Metadata:{not valid json",
            "10:32:20.160 [NGAP] -  Connecting",
        ]));

        assert_eq!(metadata.technology, Technology::NR);
        assert_eq!(metadata.pci, Some(1));
        assert_eq!(metadata.mode.as_deref(), Some("FDD"));
        assert_eq!(metadata.arfcn, Some(1));
        assert_eq!(metadata.n_rb, Some(25));
    }

    #[test]
    fn layer_counts_determine_io_mode_independently_of_numerology() {
        for (dl, ul, expected) in [(1, 1, "SISO"), (2, 1, "SIMO"), (1, 2, "MISO"), (2, 2, "MIMO")] {
            let header = format!("# Cell 0: nr_arfcn=1 dl_mu=0 n_layer_dl={dl} n_layer_ul={ul}");
            let metadata = FileMetadata::parse_from_lines(&[header]);
            assert_eq!(metadata.io_mode.as_deref(), Some(expected));
            assert_eq!(metadata.dl_mu, Some(0));

            let json = format!("# Metadata:{{\"cells\":{{\"0\":{{\"dl_mu\":2,\"n_layer_dl\":{dl},\"n_layer_ul\":{ul}}}}}}}");
            let metadata = FileMetadata::parse_from_lines(&[CELL_LINE.to_string(), json]);
            assert_eq!(metadata.io_mode.as_deref(), Some(expected));
            assert_eq!(metadata.dl_mu, Some(2));
        }
    }

    #[test]
    fn real_gnb_file_metadata() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/gnb-test-1.log");
        let content = std::fs::read_to_string(path).unwrap();
        let lines: Vec<String> = content.lines().map(|l| l.to_string()).collect();
        let metadata = FileMetadata::parse_from_lines(&lines);

        assert_eq!(metadata.technology, Technology::NR);
        assert_eq!(metadata.pci, Some(500));
        assert_eq!(metadata.arfcn, Some(630328));
        assert_eq!(metadata.n_rb, Some(51));
        assert_eq!(metadata.source, Some(SourceLog::ENB));
    }
}
