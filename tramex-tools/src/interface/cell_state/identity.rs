//! Identity section: NAS identity information (GUTI, PDU session, QoS, TAI...) parsed from NAS messages

use super::History;
use crate::data::Trace;
use crate::interface::layer::Layer;

/// QoS Rule information
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QosRule {
    /// QoS rule identifier
    pub identifier: Option<String>,
    /// DQR (Default QoS Rule indicator)
    pub dqr: Option<String>,
    /// QoS rule precedence
    pub precedence: Option<String>,
    /// QoS Flow Identifier
    pub qfi: Option<String>,
}

/// Decoded TAI information
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaiInfo {
    /// Mobile Country Code
    pub mcc: Option<String>,
    /// Mobile Network Code
    pub mnc: Option<String>,
    /// Tracking Area Codes
    pub tacs: Vec<String>,
    /// Raw data (for undecoded types)
    pub raw_data: Option<String>,
}

/// NAS identity information, as of a point of the trace
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NasIdentity {
    // === 4G LTE specific fields ===
    /// 4G GUTI MCC
    pub lte_guti_mcc: Option<String>,

    /// 4G GUTI MNC
    pub lte_guti_mnc: Option<String>,

    /// 4G MME Group ID
    pub lte_mme_group_id: Option<String>,

    /// 4G MME Code
    pub lte_mme_code: Option<String>,

    /// 4G M-TMSI
    pub lte_m_tmsi: Option<String>,

    /// 4G PDN IPv4 address
    pub lte_pdn_ipv4: Option<String>,

    /// 4G PDN IPv6 address
    pub lte_pdn_ipv6: Option<String>,

    /// 4G PDN type
    pub lte_pdn_type: Option<String>,

    /// 4G Access Point Name
    pub lte_apn: Option<String>,

    /// 4G TAI info
    pub lte_tai_info: TaiInfo,

    /// 4G DNS IPv4
    pub lte_dns_ipv4: Option<String>,

    /// 4G DNS IPv6
    pub lte_dns_ipv6: Option<String>,

    // === 5G NR specific fields ===
    /// PDU IPv4 address
    pub nr_pdu_ipv4: Option<String>,

    /// PDU IPv6 address
    pub nr_pdu_ipv6: Option<String>,

    /// PDU session type
    pub nr_pdu_session_type: Option<String>,

    /// DNN (Data Network Name)
    pub nr_dnn: Option<String>,

    /// 5G-GUTI MCC
    pub nr_guti_mcc: Option<String>,

    /// 5G-GUTI MNC
    pub nr_guti_mnc: Option<String>,

    /// 5G-GUTI AMF Region ID
    pub nr_guti_amf_region_id: Option<String>,

    /// 5G-GUTI AMF Set ID
    pub nr_guti_amf_set_id: Option<String>,

    /// 5G-GUTI AMF Pointer
    pub nr_guti_amf_pointer: Option<String>,

    /// 5G-GUTI 5G-TMSI
    pub nr_guti_5g_tmsi: Option<String>,

    /// QoS Rules list
    pub nr_qos_rules: Vec<QosRule>,

    /// 5QI (from QoS flow descriptions)
    pub nr_fiveqi: Option<String>,

    /// DNS Server IPv4 Address
    pub nr_dns_ipv4: Option<String>,

    /// TAI information
    pub nr_tai_info: TaiInfo,

    /// Session AMBR downlink
    pub nr_session_ambr_dl: Option<String>,

    /// Session AMBR uplink
    pub nr_session_ambr_ul: Option<String>,
}

impl NasIdentity {
    /// Decode TAI list from hex data string
    /// Format: first byte is type (00, 01, 10, 11)
    /// For 00 & 01: bytes 2-4 are MCC/MNC in BCD, then TACs
    fn decode_tai_list(data: &str) -> TaiInfo {
        let bytes: Vec<u8> = data
            .split_whitespace()
            .filter_map(|s| u8::from_str_radix(s, 16).ok())
            .collect();

        if bytes.is_empty() {
            return TaiInfo {
                raw_data: Some(data.to_string()),
                ..Default::default()
            };
        }

        let list_type = bytes[0] & 0x03; // First 2 bits

        // Only decode for type 00 and 01
        if list_type == 0b10 {
            // Type 10: not decoded, return raw
            return TaiInfo {
                raw_data: Some(data.to_string()),
                ..Default::default()
            };
        }

        if bytes.len() < 4 {
            return TaiInfo {
                raw_data: Some(data.to_string()),
                ..Default::default()
            };
        }

        // Decode MCC/MNC from bytes 2-4 (indices 1-3) in BCD format
        // Byte 1: MCC2 (high nibble), MCC1 (low nibble)
        // Byte 2: MNC3 (high nibble, F if 2-digit MNC), MCC3 (low nibble)
        // Byte 3: MNC2 (high nibble), MNC1 (low nibble)
        let mcc1 = bytes[1] & 0x0F;
        let mcc2 = (bytes[1] >> 4) & 0x0F;
        let mcc3 = bytes[2] & 0x0F;
        let mnc3 = (bytes[2] >> 4) & 0x0F;
        let mnc1 = bytes[3] & 0x0F;
        let mnc2 = (bytes[3] >> 4) & 0x0F;

        let mcc = format!("{}{}{}", mcc1, mcc2, mcc3);
        let mnc = if mnc3 == 0x0F {
            format!("{}{}", mnc1, mnc2)
        } else {
            format!("{}{}{}", mnc1, mnc2, mnc3)
        };

        // Decode TACs based on type
        let mut tacs = Vec::new();
        let tac_start = 4; // TACs start after MCC/MNC

        match list_type {
            0b00 => {
                // Type 00: single TAC (3 bytes)
                if bytes.len() >= tac_start + 3 {
                    let tac = format!(
                        "{:02X}{:02X}{:02X}",
                        bytes[tac_start],
                        bytes[tac_start + 1],
                        bytes[tac_start + 2]
                    );
                    tacs.push(tac);
                }
            }
            0b01 => {
                // Type 01: list of TACs (3 bytes each)
                let mut i = tac_start;
                while i + 3 <= bytes.len() {
                    let tac = format!("{:02X}{:02X}{:02X}", bytes[i], bytes[i + 1], bytes[i + 2]);
                    tacs.push(tac);
                    i += 3;
                }
            }
            0b11 => {
                // Type 11: 0 TACs, just MCC/MNC
            }
            _ => {}
        }

        TaiInfo {
            mcc: Some(mcc),
            mnc: Some(mnc),
            tacs,
            raw_data: None,
        }
    }

    /// Parse NAS message text to extract identity fields
    pub fn parse_nas_identity(&mut self, text: &[String]) {
        // Check message type to determine what to parse
        let mut is_registration_accept = false;
        let mut is_pdu_session_accept = false;
        let mut is_attach_accept = false;

        for line in text {
            if line.contains("Message type") && line.contains("Registration accept") {
                is_registration_accept = true;
                break;
            } else if line.contains("Message type") && line.contains("PDU session establishment accept") {
                is_pdu_session_accept = true;
                break;
            } else if line.contains("Message type") && line.contains("Attach accept") {
                is_attach_accept = true;
                break;
            }
        }

        if is_registration_accept {
            self.parse_registration_accept(text);
        } else if is_pdu_session_accept {
            self.parse_pdu_session_accept(text);
        } else if is_attach_accept {
            self.parse_attach_accept(text);
        }
    }

    /// Parse Registration accept message for 5G-GUTI and TAI list
    fn parse_registration_accept(&mut self, text: &[String]) {
        let mut in_guti = false;
        let mut in_tai = false;

        for line in text {
            let trimmed = line.trim();

            // 5G-GUTI section
            if trimmed.starts_with("5G-GUTI:") {
                in_guti = true;
                in_tai = false;
                continue;
            }

            // TAI list section
            if trimmed.starts_with("TAI list:") {
                in_tai = true;
                in_guti = false;
                continue;
            }

            // Reset section flags when we hit a new top-level section
            if !trimmed.is_empty()
                && !trimmed.starts_with(' ')
                && trimmed.contains(':')
                && !trimmed.starts_with("5G-GUTI:")
                && !trimmed.starts_with("TAI list:")
            {
                in_guti = false;
                in_tai = false;
            }

            // Parse 5G-GUTI fields
            if in_guti {
                if let Some(value) = Self::extract_field(trimmed, "MCC =") {
                    self.nr_guti_mcc = Some(value);
                } else if let Some(value) = Self::extract_field(trimmed, "MNC =") {
                    self.nr_guti_mnc = Some(value);
                } else if let Some(value) = Self::extract_field(trimmed, "AMF Region ID =") {
                    self.nr_guti_amf_region_id = Some(value);
                } else if let Some(value) = Self::extract_field(trimmed, "AMF Set ID =") {
                    self.nr_guti_amf_set_id = Some(value);
                } else if let Some(value) = Self::extract_field(trimmed, "AMF Pointer =") {
                    self.nr_guti_amf_pointer = Some(value);
                } else if let Some(value) = Self::extract_field(trimmed, "5G-TMSI =") {
                    self.nr_guti_5g_tmsi = Some(value);
                }
            }

            // Parse TAI list
            if in_tai && let Some(value) = Self::extract_field(trimmed, "Data =") {
                self.nr_tai_info = Self::decode_tai_list(&value);
            }
        }
    }

    /// Parse PDU session establishment accept message
    fn parse_pdu_session_accept(&mut self, text: &[String]) {
        let mut in_pdu_address = false;
        let mut in_qos_rules = false;
        let mut in_qos_flow = false;
        let mut in_session_ambr = false;
        let mut in_epco = false;
        let mut saw_dns_protocol = false;
        let mut current_qos_rule: Option<QosRule> = None;

        // Clear QoS rules for this message
        self.nr_qos_rules.clear();

        for line in text {
            let trimmed = line.trim();

            // Section detection
            if trimmed.starts_with("PDU address:") {
                in_pdu_address = true;
                in_qos_rules = false;
                in_qos_flow = false;
                in_session_ambr = false;
                in_epco = false;
                continue;
            }
            if trimmed.starts_with("Authorized QoS rules:") {
                in_qos_rules = true;
                in_pdu_address = false;
                in_qos_flow = false;
                in_session_ambr = false;
                in_epco = false;
                continue;
            }
            if trimmed.starts_with("Authorized QoS flow descriptions:") {
                in_qos_flow = true;
                in_qos_rules = false;
                in_pdu_address = false;
                in_session_ambr = false;
                in_epco = false;
                // Save any pending QoS rule
                if let Some(rule) = current_qos_rule.take() {
                    self.nr_qos_rules.push(rule);
                }
                continue;
            }
            if trimmed.starts_with("Session AMBR:") {
                in_session_ambr = true;
                in_qos_rules = false;
                in_pdu_address = false;
                in_qos_flow = false;
                in_epco = false;
                // Save any pending QoS rule
                if let Some(rule) = current_qos_rule.take() {
                    self.nr_qos_rules.push(rule);
                }
                continue;
            }
            if trimmed.starts_with("Extended protocol configuration options:") {
                in_epco = true;
                in_qos_rules = false;
                in_pdu_address = false;
                in_qos_flow = false;
                in_session_ambr = false;
                continue;
            }

            // Reset section flags for other top-level sections
            if !trimmed.is_empty()
                && !trimmed.starts_with(' ')
                && trimmed.contains(':')
                && !trimmed.starts_with("PDU address:")
                && !trimmed.starts_with("Authorized QoS rules:")
                && !trimmed.starts_with("Authorized QoS flow descriptions:")
                && !trimmed.starts_with("Session AMBR:")
                && !trimmed.starts_with("Extended protocol configuration options:")
                && !trimmed.starts_with("QoS rule")
                && !trimmed.starts_with("QoS flow")
            {
                in_pdu_address = false;
                in_qos_rules = false;
                in_qos_flow = false;
                in_session_ambr = false;
                in_epco = false;
                // Save any pending QoS rule
                if let Some(rule) = current_qos_rule.take() {
                    self.nr_qos_rules.push(rule);
                }
            }

            // Parse PDU address fields
            if in_pdu_address {
                if let Some(value) = Self::extract_field(trimmed, "IPv4 =") {
                    self.nr_pdu_ipv4 = Some(value);
                } else if let Some(value) = Self::extract_field(trimmed, "IPv6 =") {
                    self.nr_pdu_ipv6 = Some(value);
                } else if let Some(value) = Self::extract_field(trimmed, "PDU session type =") {
                    self.nr_pdu_session_type = Some(value);
                }
            }

            // Parse QoS rules
            if in_qos_rules {
                // New QoS rule starts
                if trimmed.starts_with("QoS rule") && trimmed.contains(':') {
                    // Save previous rule if any
                    if let Some(rule) = current_qos_rule.take() {
                        self.nr_qos_rules.push(rule);
                    }
                    current_qos_rule = Some(QosRule::default());
                }

                if let Some(ref mut rule) = current_qos_rule {
                    if let Some(value) = Self::extract_field(trimmed, "QoS rule identifier =") {
                        rule.identifier = Some(value);
                    } else if let Some(value) = Self::extract_field(trimmed, "DQR =") {
                        rule.dqr = Some(value);
                    } else if let Some(value) = Self::extract_field(trimmed, "QoS rule precedence =") {
                        rule.precedence = Some(value);
                    } else if let Some(value) = Self::extract_field(trimmed, "QFI =") {
                        rule.qfi = Some(value);
                    }
                }
            }

            // Parse QoS flow descriptions for 5QI
            if in_qos_flow && let Some(value) = Self::extract_field(trimmed, "5QI =") {
                self.nr_fiveqi = Some(value);
            }

            // Parse Session AMBR
            if in_session_ambr {
                if let Some(value) = Self::extract_field(trimmed, "Session-AMBR for downlink =") {
                    self.nr_session_ambr_dl = Some(value);
                } else if let Some(value) = Self::extract_field(trimmed, "Session-AMBR for uplink =") {
                    self.nr_session_ambr_ul = Some(value);
                }
            }

            // Parse Extended Protocol Configuration Options for DNS
            if in_epco {
                // Look for DNS Server IPv4 Address protocol
                if trimmed.contains("DNS Server IPv4 Address") {
                    saw_dns_protocol = true;
                    continue;
                }
                // Check if previous line was DNS and this is the data
                if saw_dns_protocol {
                    if let Some(value) = Self::extract_field(trimmed, "Data =") {
                        // Only set if it looks like an IP address
                        if value.contains('.') && !value.is_empty() {
                            self.nr_dns_ipv4 = Some(value);
                        }
                    }
                    saw_dns_protocol = false;
                }
                // Reset flag if we see a new Protocol ID
                if trimmed.starts_with("Protocol ID =") {
                    saw_dns_protocol = false;
                }
            }

            // Parse DNN (can appear anywhere)
            if let Some(value) = Self::extract_field(trimmed, "DNN =") {
                // Remove quotes if present
                self.nr_dnn = Some(value.trim_matches('"').to_string());
            }
        }

        // Save any remaining QoS rule
        if let Some(rule) = current_qos_rule.take() {
            self.nr_qos_rules.push(rule);
        }
    }

    /// Extract field value from a line like "FieldName = value"
    fn extract_field(line: &str, field_name: &str) -> Option<String> {
        if let Some(pos) = line.find(field_name) {
            let value_start = pos + field_name.len();
            let value = line[value_start..].trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
        None
    }

    /// Parse 4G LTE Attach accept message
    fn parse_attach_accept(&mut self, text: &[String]) {
        let mut in_guti = false;
        let mut in_tai = false;
        let mut in_pdn_address = false;
        let mut in_pco = false;
        let mut saw_dns_ipv4_protocol = false;
        let mut saw_dns_ipv6_protocol = false;

        for line in text {
            let trimmed = line.trim();

            // Section detection
            if trimmed.starts_with("GUTI:") {
                in_guti = true;
                in_tai = false;
                in_pdn_address = false;
                in_pco = false;
                continue;
            }
            if trimmed.starts_with("TAI list:") {
                in_tai = true;
                in_guti = false;
                in_pdn_address = false;
                in_pco = false;
                continue;
            }
            if trimmed.starts_with("PDN address:") {
                in_pdn_address = true;
                in_guti = false;
                in_tai = false;
                in_pco = false;
                continue;
            }
            if trimmed.starts_with("Protocol configuration options:") {
                in_pco = true;
                in_guti = false;
                in_tai = false;
                in_pdn_address = false;
                continue;
            }

            // Reset section flags for other top-level sections
            // Check the original line (not trimmed) to see if it's a new top-level section
            if !line.is_empty()
                && !line.starts_with(' ')
                && line.contains(':')
                && !line.trim().starts_with("GUTI:")
                && !line.trim().starts_with("TAI list:")
                && !line.trim().starts_with("PDN address:")
                && !line.trim().starts_with("Protocol configuration options:")
                && !line.trim().starts_with("Protocol ID")
            {
                in_guti = false;
                in_tai = false;
                in_pdn_address = false;
                in_pco = false;
            }

            // Parse 4G GUTI fields
            if in_guti {
                if let Some(value) = Self::extract_field(trimmed, "MCC =") {
                    self.lte_guti_mcc = Some(value);
                } else if let Some(value) = Self::extract_field(trimmed, "MNC =") {
                    self.lte_guti_mnc = Some(value);
                } else if let Some(value) = Self::extract_field(trimmed, "MME Group ID =") {
                    self.lte_mme_group_id = Some(value);
                } else if let Some(value) = Self::extract_field(trimmed, "MME Code =") {
                    self.lte_mme_code = Some(value);
                } else if let Some(value) = Self::extract_field(trimmed, "M-TMSI =") {
                    self.lte_m_tmsi = Some(value);
                }
            }

            // Parse TAI list
            if in_tai && let Some(value) = Self::extract_field(trimmed, "Data =") {
                self.lte_tai_info = Self::decode_tai_list(&value);
            }

            // Parse PDN address
            if in_pdn_address {
                if let Some(value) = Self::extract_field(trimmed, "IPv4 =") {
                    self.lte_pdn_ipv4 = Some(value);
                } else if let Some(value) = Self::extract_field(trimmed, "IPv6 =") {
                    self.lte_pdn_ipv6 = Some(value);
                } else if let Some(value) = Self::extract_field(trimmed, "PDN type =") {
                    self.lte_pdn_type = Some(value);
                }
            }

            // Parse Protocol Configuration Options for DNS
            if in_pco {
                // Look for DNS Server IPv4 Address protocol
                if trimmed.contains("DNS Server IPv4 Address") {
                    saw_dns_ipv4_protocol = true;
                    saw_dns_ipv6_protocol = false;
                    continue;
                }
                // Look for DNS Server IPv6 Address protocol
                if trimmed.contains("DNS Server IPv6 Address") {
                    saw_dns_ipv6_protocol = true;
                    saw_dns_ipv4_protocol = false;
                    continue;
                }

                // Check if previous line was DNS IPv4 and this is the data
                if saw_dns_ipv4_protocol && trimmed.starts_with("Data =") {
                    if let Some(value) = Self::extract_field(trimmed, "Data =")
                        && !value.is_empty()
                    {
                        self.lte_dns_ipv4 = Some(value);
                        saw_dns_ipv4_protocol = false;
                    }
                }
                // Check if previous line was DNS IPv6 and this is the data
                else if saw_dns_ipv6_protocol
                    && trimmed.starts_with("Data =")
                    && let Some(value) = Self::extract_field(trimmed, "Data =")
                    && !value.is_empty()
                {
                    self.lte_dns_ipv6 = Some(value);
                    saw_dns_ipv6_protocol = false;
                }

                // Reset flags if we see a new Protocol ID that's not DNS
                if trimmed.starts_with("Protocol ID =") && !trimmed.contains("DNS") {
                    saw_dns_ipv4_protocol = false;
                    saw_dns_ipv6_protocol = false;
                }
            }

            // Parse Access point name (can appear anywhere in ESM message container)
            if let Some(value) = Self::extract_field(trimmed, "Access point name =") {
                self.lte_apn = Some(value.trim_matches('"').to_string());
            }
        }
    }
}

/// Identity section: running identity plus its history (for navigation)
#[derive(Debug, Clone, Default)]
pub struct IdentitySection {
    /// Identity after the last applied trace
    current: NasIdentity,
    /// Identity by trace index, one entry per NAS message that changed something
    pub history: History<NasIdentity>,
}

impl IdentitySection {
    /// Update the section with a trace. Must be called on traces in order.
    pub fn apply(&mut self, trace: &Trace, index: usize) {
        if trace.layer == Layer::NAS
            && let Some(text) = &trace.text
        {
            self.current.parse_nas_identity(text);
            if self.history.latest() != Some(&self.current) {
                self.history.push(index, self.current.clone());
            }
        }
    }
}
