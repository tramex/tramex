//! Association rules for matching related traces

use crate::data::{AdditionalInfos, Trace};
use crate::interface::layer::Layer;
use crate::interface::parser::parser_phy::{PHYChannelData, PHYChannelType};
use crate::interface::types::{Direction, SourceLog};

/// Search window for the protocol rules (max number of traces searched in each
/// direction for NAS→RRC / NGAP→NAS associations).
pub const ASSOCIATION_SEARCH_WINDOW: usize = 24;

/// Search window for the ToPhyRule (max number of traces between a higher-layer
/// trace and the PHY trace that carries it). Must be >= the largest rule window_size.
pub const ASSOCIATION_SEARCH_WINDOW_PHY: usize = 64;

/// Preferred search direction when looking for related traces
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum SearchDirection {
    /// Search backward first (previous traces), then forward
    #[default]
    BackwardFirst,
    /// Search forward first (next traces), then backward  
    ForwardFirst,
    /// Only search backward
    BackwardOnly,
    /// Only search forward
    ForwardOnly,
}

impl SearchDirection {
    /// Whether the logging node received (true) or sent (false) a message.
    /// UL is received by the eNB/gNB and the MME and sent by the UE; DL the opposite.
    /// TO/FROM (NGAP, S1AP, GTPU…) are relative to the logging node: FROM = received, TO = sent.
    pub fn is_received(perspective: SourceLog, direction: &Direction) -> Option<bool> {
        match direction {
            Direction::UL => Some(!matches!(perspective, SourceLog::UE)),
            Direction::DL => Some(matches!(perspective, SourceLog::UE)),
            Direction::FROM => Some(true),
            Direction::TO => Some(false),
            Direction::NA => None,
        }
    }

    /// Preferred search direction for a relation.
    /// Received message: the carrier (parent) is logged before it, the carried (child) after.
    /// Sent message: the carried (child) is logged before it, the carrier (parent) after.
    /// Unknown direction (NA) → BackwardFirst.
    pub fn for_relation(perspective: SourceLog, direction: &Direction, search_parent: bool) -> Self {
        match Self::is_received(perspective, direction) {
            Some(received) if received == search_parent => SearchDirection::BackwardFirst,
            Some(_) => SearchDirection::ForwardFirst,
            None => SearchDirection::BackwardFirst,
        }
    }

    /// BackwardFirst → BackwardOnly, ForwardFirst → ForwardOnly (Only variants unchanged).
    pub fn strict(self) -> Self {
        match self {
            SearchDirection::BackwardFirst => SearchDirection::BackwardOnly,
            SearchDirection::ForwardFirst => SearchDirection::ForwardOnly,
            other => other,
        }
    }
}

/// Message name of `trace` is in `valid` (case-insensitive); an empty list accepts every message
pub fn message_allowed(trace: &Trace, valid: &[&str]) -> bool {
    valid.is_empty()
        || trace
            .additional_infos
            .get_message_name()
            .is_some_and(|name| valid.iter().any(|v| name.eq_ignore_ascii_case(v)))
}

/// Trait for defining association rules between trace types
pub trait AssociationRule: Send + Sync {
    /// The layer this rule applies to (source layer when searching)
    fn source_layer(&self) -> Layer;

    /// The layer we're searching for (target layer)
    fn target_layer(&self) -> Layer;

    /// Return false to skip the search entirely for this source trace.
    /// Default: the source message must be in `valid_source_messages`.
    fn applies_to(&self, source: &Trace) -> bool {
        source.layer == self.source_layer()
    }

    /// Check if two traces are related according to this rule.
    ///
    /// # Arguments
    /// * `trace` - The source trace
    /// * `candidate` - A potential related trace to check
    ///
    /// # Returns
    /// * `true` if the traces are related
    fn matches(&self, trace: &Trace, candidate: &Trace) -> bool;

    /// Get the preferred search direction based on the source trace
    fn preferred_direction(&self, source: &Trace, perspective: SourceLog) -> SearchDirection {
        let direction = if source.direction == Direction::NA {
            source.additional_infos.get_direction().unwrap_or(Direction::NA)
        } else {
            source.direction.clone()
        };
        SearchDirection::for_relation(perspective, &direction, self.source_is_child())
    }

    /// Get the window size (max number of traces to search in each direction)
    fn window_size(&self) -> usize {
        ASSOCIATION_SEARCH_WINDOW // Default window size for searching related traces
    }

    /// Filter for valid source message names (if empty, all messages are valid).
    /// Checked by the default `applies_to`.
    fn valid_source_messages(&self) -> &[&str] {
        &[] // Empty means all source messages are valid
    }

    /// Filter for valid target message names (if empty, all messages are valid).
    /// Checked in `matches` with `message_allowed`.
    fn valid_target_messages(&self) -> &[&str] {
        &[] // Empty means all target messages are valid
    }

    /// Returns true if the source trace is the child in the relationship
    /// - true: source is child, target is parent (e.g., NAS→RRC where NAS is child)
    /// - false: source is parent, target is child (e.g., NGAP→NAS where NAS is child)
    fn source_is_child(&self) -> bool {
        true // Default: source trace is the child
    }
}

/// Collection of all available association rules
pub struct AssociationRules {
    /// Rules
    rules: Vec<Box<dyn AssociationRule>>,
    /// Node that produced the logs (perspective for search direction)
    perspective: SourceLog,
}

impl Default for AssociationRules {
    fn default() -> Self {
        Self::new()
    }
}

impl AssociationRules {
    /// Create a new rule set with default rules
    pub fn new() -> Self {
        let mut rules: Vec<Box<dyn AssociationRule>> = vec![Box::new(NasToRrcRule::new()), Box::new(NgapToNasRule::new())];
        for l in [Layer::MAC, Layer::RLC, Layer::PDCP, Layer::RRC, Layer::NAS] {
            rules.push(Box::new(ToPhyRule::new(l)));
        }
        Self {
            rules,
            perspective: SourceLog::default(),
        }
    }

    /// Create rules with configurable protocol and PHY search windows
    pub fn with_windows(protocol_window: usize, phy_window: usize) -> Self {
        let mut nas = NasToRrcRule::new();
        nas.search_window = protocol_window;
        let mut ngap = NgapToNasRule::new();
        ngap.search_window = protocol_window;
        let mut rules: Vec<Box<dyn AssociationRule>> = vec![Box::new(nas), Box::new(ngap)];
        for layer in [Layer::MAC, Layer::RLC, Layer::PDCP, Layer::RRC, Layer::NAS] {
            rules.push(Box::new(ToPhyRule {
                source: layer,
                search_window: phy_window,
            }));
        }
        Self {
            rules,
            perspective: SourceLog::default(),
        }
    }

    /// Set the log perspective (node that produced the logs)
    pub fn set_perspective(&mut self, perspective: SourceLog) {
        self.perspective = perspective;
    }

    /// Current log perspective
    pub fn perspective(&self) -> SourceLog {
        self.perspective
    }

    /// Largest search window across all rules
    pub fn max_window_size(&self) -> usize {
        self.rules.iter().map(|rule| rule.window_size()).max().unwrap_or(0)
    }

    /// Get all rules that apply to a given source layer
    pub fn rules_for_layer(&self, layer: &Layer) -> Vec<&dyn AssociationRule> {
        self.rules
            .iter()
            .filter(|r| &r.source_layer() == layer)
            .map(|r| r.as_ref())
            .collect()
    }
}

// Concrete rules

/// Rule for associating NAS messages with their parent RRC messages
#[derive(Debug, Default)]
pub struct NasToRrcRule {
    /// Number of bytes to match from the NAS message binary
    /// We match only the first 14 bytes because of potential ciphering differences
    pub byte_match_length: usize,
    /// Maximum number of traces searched in each direction
    pub search_window: usize,
    /// Explicit list of RRC messages that can carry NAS
    pub valid_rrc_messages: &'static [&'static str],
    /// Explicit list of NAS messages that can be carried by RRC
    pub valid_nas_messages: &'static [&'static str],
}

impl NasToRrcRule {
    /// Create a new NAS to RRC rule
    pub fn new() -> Self {
        Self {
            search_window: ASSOCIATION_SEARCH_WINDOW,
            byte_match_length: 14, // Match first 14 bytes (does not need full match due to ciphering)
            valid_rrc_messages: &[
                "dl information transfer",
                "ul information transfer",
                "rrc setup complete",
                "rrc reconfiguration",
            ], // All RRC messages that can carry NAS
            valid_nas_messages: &[
                "service request",
                "registration accept",
                "deregistration request",
                "ul nas transport",
                "dl nas transport",
                "configuration update command",
            ], // All NAS messages that can be carried by RRC
        }
    }

    /// Extract all dedicated NAS message binaries from RRC trace text
    /// Looks for dedicatedNAS-Message fields in ASN.1 structure and extracts their hex values.
    /// Two formats exist:
    /// - single value on the same line: "dedicatedNAS-Message '7E026ECD92EF637E0043'H"
    /// - list, one value per line until the closing brace:
    ///   "dedicatedNAS-MessageList {" / "'7E0284B06EFE597E0042...'H" / "}"
    fn extract_rrc_dedicated_nas_binaries(&self, trace: &Trace) -> Vec<Vec<u8>> {
        let Some(text) = trace.text.as_ref() else {
            return Vec::new();
        };

        let mut binaries = Vec::new();
        let mut in_list = false;
        for line in text.iter() {
            let trimmed = line.trim();
            let is_field = trimmed.contains("dedicatedNAS-Message") || trimmed.contains("nas-MessageContainer");
            if !is_field && !in_list {
                continue;
            }

            // Hex value between quotes: "'7E026ECD92EF637E0043'H"
            if let Some(hex_start) = trimmed.find('\'')
                && let Some(hex_end) = trimmed[hex_start + 1..].find('\'')
            {
                binaries.extend(Self::hex_string_to_bytes(&trimmed[hex_start + 1..hex_start + 1 + hex_end]));
            }

            if is_field {
                in_list = trimmed.ends_with('{');
            } else if trimmed.starts_with('}') {
                in_list = false;
            }
        }
        binaries
    }

    /// Convert hex string to bytes
    fn hex_string_to_bytes(hex_str: &str) -> Option<Vec<u8>> {
        let hex_clean: String = hex_str.chars().filter(|c| c.is_ascii_hexdigit()).collect();
        if !hex_clean.len().is_multiple_of(2) {
            return None;
        }

        let mut bytes = Vec::new();
        for i in (0..hex_clean.len()).step_by(2) {
            if let Ok(byte) = u8::from_str_radix(&hex_clean[i..i + 2], 16) {
                bytes.push(byte);
            } else {
                return None;
            }
        }

        Some(bytes)
    }
}

impl AssociationRule for NasToRrcRule {
    fn source_layer(&self) -> Layer {
        Layer::NAS
    }

    fn target_layer(&self) -> Layer {
        Layer::RRC
    }

    fn window_size(&self) -> usize {
        self.search_window
    }

    fn valid_source_messages(&self) -> &[&str] {
        self.valid_nas_messages
    }

    fn valid_target_messages(&self) -> &[&str] {
        self.valid_rrc_messages
    }

    fn applies_to(&self, source: &Trace) -> bool {
        source.layer == self.source_layer() && 
        message_allowed(source, self.valid_source_messages())
    }

    fn matches(&self, trace: &Trace, candidate: &Trace) -> bool {
        // Determine which trace is NAS and which is RRC (bidirectional matching)
        let (nas_trace, rrc_trace) = if trace.layer == self.source_layer() && candidate.layer == self.target_layer() {
            (trace, candidate)
        } else if trace.layer == self.target_layer() && candidate.layer == self.source_layer() {
            (candidate, trace)
        } else {
            return false;
        };

        if !message_allowed(rrc_trace, self.valid_target_messages()) {
            return false;
        }

        // Get NAS binary data
        let nas_binary = match &nas_trace.binary {
            Some(b) => b,
            None => return false,
        };

        // Compare first N bytes with each dedicated NAS message carried by the RRC trace
        // We only match the first 14 bytes because the rest may differ due to ciphering
        let found = self.extract_rrc_dedicated_nas_binaries(rrc_trace).iter().any(|rrc_nas_binary| {
            let match_len = self.byte_match_length.min(nas_binary.len()).min(rrc_nas_binary.len());
            match_len > 0 && nas_binary[..match_len] == rrc_nas_binary[..match_len]
        });
        if found {
            log::debug!("NAS to RRC match found");
        }
        found
    }
}

/// Rule for associating NGAP messages with their child NAS messages
#[derive(Debug, Default)]
pub struct NgapToNasRule {
    /// Number of bytes to match from the NAS message binary
    /// We match only the first 14 bytes because of potential ciphering differences
    pub byte_match_length: usize,
    /// Maximum number of traces searched in each direction
    pub search_window: usize,
    /// Explicit list of NGAP messages that can carry NAS (source filter)
    pub valid_ngap_messages: &'static [&'static str],
    /// Explicit list of NAS messages that can be carried by NGAP (target filter)
    pub valid_nas_messages: &'static [&'static str],
}

impl NgapToNasRule {
    /// Create a new NGAP to NAS rule
    pub fn new() -> Self {
        Self {
            search_window: ASSOCIATION_SEARCH_WINDOW,
            byte_match_length: 14, // Match first 14 bytes (does not need full match due to ciphering)
            valid_ngap_messages: &[
                "initial ue message",
                "downlink nas transport",
                "uplink nas transport",
            ], // NGAP messages that can carry NAS
            valid_nas_messages: &[
                "service request",
                "registration accept",
                "deregistration request",
                "ul nas transport",
                "dl nas transport",
                "configuration update command",
            ], // NAS messages that can be carried by NGAP
        }
    }

    /// Extract NAS message binary from NGAP trace text
    /// Looks for id-NAS-PDU field in ASN.1 structure and extracts the hex value from the following value line
    ///
    /// Format example:
    /// ```text
    /// {
    ///   id id-NAS-PDU,
    ///   criticality reject,
    ///   value '7E017E49623C607E004509000BF200F110800101E6162E91'H
    /// },
    /// ```
    fn extract_ngap_nas_binary(&self, trace: &Trace) -> Option<Vec<u8>> {
        let text = trace.text.as_ref()?;

        let mut found_nas_pdu = false;

        for line in text.iter() {
            let trimmed = line.trim();

            // Look for id-NAS-PDU line
            if trimmed.contains("id-NAS-PDU") {
                found_nas_pdu = true;
                continue;
            }

            // After finding id-NAS-PDU, look for the value line with hex string
            if found_nas_pdu && trimmed.starts_with("value ") {
                // Extract hex value: value '7E017E...'H
                if let Some(hex_start) = trimmed.find('\'')
                    && let Some(hex_end) = trimmed[hex_start + 1..].find('\'')
                {
                    let hex_str = &trimmed[hex_start + 1..hex_start + 1 + hex_end];
                    return Self::hex_string_to_bytes(hex_str);
                }
                // Reset if value line didn't have hex (it's a different value field)
                found_nas_pdu = false;
            }

            // Reset if we hit a closing brace without finding the value
            if found_nas_pdu && trimmed.starts_with('}') {
                found_nas_pdu = false;
            }
        }
        None
    }

    /// Convert hex string to bytes
    fn hex_string_to_bytes(hex_str: &str) -> Option<Vec<u8>> {
        let hex_clean: String = hex_str.chars().filter(|c| c.is_ascii_hexdigit()).collect();

        if !hex_clean.len().is_multiple_of(2) {
            return None;
        }

        let mut bytes = Vec::new();
        for i in (0..hex_clean.len()).step_by(2) {
            if let Ok(byte) = u8::from_str_radix(&hex_clean[i..i + 2], 16) {
                bytes.push(byte);
            } else {
                return None;
            }
        }

        Some(bytes)
    }
}

impl AssociationRule for NgapToNasRule {
    fn source_layer(&self) -> Layer {
        Layer::NGAP
    }

    fn target_layer(&self) -> Layer {
        Layer::NAS
    }

    fn window_size(&self) -> usize {
        self.search_window
    }

    fn valid_source_messages(&self) -> &[&str] {
        self.valid_ngap_messages
    }

    fn valid_target_messages(&self) -> &[&str] {
        self.valid_nas_messages
    }

    fn source_is_child(&self) -> bool {
        false // NGAP is parent, NAS is child
    }

    fn applies_to(&self, source: &Trace) -> bool {
        source.layer == self.source_layer() && 
        message_allowed(source, self.valid_source_messages())
    }

    
    fn matches(&self, trace: &Trace, candidate: &Trace) -> bool {
        // trace is NGAP (source), candidate is NAS (target)
        if trace.layer != self.source_layer()
            || candidate.layer != self.target_layer()
            || !message_allowed(candidate, self.valid_target_messages())
        {
            return false;
        }
        let (ngap_trace, nas_trace) = (trace, candidate);

        // Get NAS binary data
        let nas_binary = match &nas_trace.binary {
            Some(b) => b,
            None => return false,
        };

        // Extract dedicated NAS message binary from NGAP trace
        let ngap_nas_binary = match self.extract_ngap_nas_binary(ngap_trace) {
            Some(b) => b,
            None => return false,
        };

        // Compare first N bytes
        // We only match the first 14 bytes because the rest may differ due to ciphering
        let match_len = self.byte_match_length.min(nas_binary.len()).min(ngap_nas_binary.len());
        if match_len == 0 {
            return false;
        }

        // Binary comparison of first 14 bytes
        log::debug!("NGAP to NAS match found");
        nas_binary[..match_len] == ngap_nas_binary[..match_len]
    }
}

/// Rule for associating a higher-layer trace (child) with the PHY trace that carries it (parent).
/// Rules are always XXX→PHY, never PHY→XXX.
///
/// Direction semantics depend on the log perspective (node that produced the logs):
/// - gNB: UL received → carrier logged before → search backward; DL sent → search forward.
/// - UE: DL received → carrier logged before → search backward; UL sent → search forward.
#[derive(Debug)]
pub struct ToPhyRule {
    /// Source layer this rule applies to (MAC, RLC, PDCP, RRC or NAS).
    source: Layer,
    /// Number of traces to search backward/forward for the PHY trace.
    search_window: usize,
}

impl ToPhyRule {
    /// Create a new XXX→PHY rule for the given source layer.
    pub fn new(source: Layer) -> Self {
        Self {
            source,
            search_window: ASSOCIATION_SEARCH_WINDOW_PHY,
        }
    }
}

impl AssociationRule for ToPhyRule {
    fn source_layer(&self) -> Layer {
        self.source.clone()
    }

    fn target_layer(&self) -> Layer {
        Layer::PHY
    }

    fn window_size(&self) -> usize {
        self.search_window
    }

    fn applies_to(&self, source: &Trace) -> bool {
        if source.layer != self.source_layer() {
            return false;
        }
        if source.direction == Direction::NA {
            return false;
        }
        // RRC MIB is carried on PBCH, which is not logged as a PHY trace.
        if let AdditionalInfos::RRCInfos(rrc) = &source.additional_infos
            && (rrc.canal.starts_with("BCCH-BCH") || rrc.canal_msg == "MIB")
        {
            return false;
        }
        true
    }

    fn preferred_direction(&self, source: &Trace, perspective: SourceLog) -> SearchDirection {
        SearchDirection::for_relation(perspective, &source.direction, true).strict()
    }

    fn matches(&self, trace: &Trace, candidate: &Trace) -> bool {
        let AdditionalInfos::PHYInfos(phy) = &candidate.additional_infos else {
            return false;
        };

        // The PHY trace must have the air-interface direction matching the source trace.
        let expected_direction = match trace.direction {
            Direction::UL | Direction::TO => Direction::UL,
            Direction::DL | Direction::FROM => Direction::DL,
            Direction::NA => return false,
        };
        if phy.direction != expected_direction {
            return false;
        }

        // UE id is a weak filter: only reject when both traces carry a UE id and they differ.
        if let (Some(trace_ue), Some(candidate_ue)) = (trace.ue_id, candidate.ue_id)
            && trace_ue != candidate_ue
        {
            return false;
        }

        // RRC broadcast (SIBs on BCCH; MIB already excluded by applies_to) is carried by
        // a harq=si PDSCH.
        if let AdditionalInfos::RRCInfos(rrc) = &trace.additional_infos
            && rrc.canal.starts_with("BCCH")
        {
            return phy.channel_type == PHYChannelType::PDSCH && phy.harq_si;
        }

        match expected_direction {
            // UL: accept only a PUSCH with a passing CRC (failed decodes carry nothing).
            Direction::UL => {
                phy.channel_type == PHYChannelType::PUSCH
                    && !matches!(phy.channel_data, PHYChannelData::Pusch { crc: Some(false), .. })
            }
            // DL: accept only a PDSCH (PDCCH/PUCCH/PRACH never carry higher-layer data).
            _ => phy.channel_type == PHYChannelType::PDSCH,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;
    use crate::interface::association::TraceRelation;
    use crate::interface::parser::parser_nas::NASInfos;
    use crate::interface::parser::parser_rrc::RRCInfos;

    fn trace(layer: Layer, additional_infos: AdditionalInfos, text: &[&str], binary: Option<Vec<u8>>) -> Trace {
        Trace {
            timestamp: 0,
            layer,
            direction: Direction::DL,
            ue_id: None,
            additional_infos,
            text: Some(text.iter().map(|l| (*l).to_string()).collect()),
            binary,
            relation: TraceRelation::default(),
        }
    }

    fn rrc_reconfiguration(text: &[&str]) -> Trace {
        let infos = RRCInfos {
            direction: Direction::DL,
            canal: "DCCH-NR".to_string(),
            canal_msg: "RRC reconfiguration".to_string(),
        };
        trace(Layer::RRC, AdditionalInfos::RRCInfos(infos), text, None)
    }
}