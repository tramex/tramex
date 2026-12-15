//! RRC section: connection state machine (idle / inactive / connected) per technology

use super::History;
use crate::data::{AdditionalInfos, Trace};
use crate::interface::layer::Layer;
use crate::interface::parse_config::Technology;
use crate::interface::types::Direction;

/// RRC connection states
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RrcState {
    /// UE is in IDLE state
    #[default]
    Idle,
    /// UE is in INACTIVE state (NR only)
    Inactive,
    /// UE is in CONNECTED state
    Connected,
}

/// RRC connection state machine configuration for different technologies
struct RrcStateMachine {
    /// Connection request message (implies UE is in IDLE)
    connection_request_msg: &'static str,
    /// Message that triggers transition from IDLE to CONNECTED
    idle_to_connected_msg: &'static str,
    /// Message that triggers transition from CONNECTED to IDLE
    connected_to_idle_msg: &'static str,
    /// Message that triggers transition to INACTIVE (NR only)
    to_inactive_msg: Option<&'static str>,
    /// Message that triggers transition from INACTIVE to CONNECTED (NR only)
    inactive_to_connected_msg: Option<&'static str>,
}

impl RrcStateMachine {
    /// Get state machine configuration for LTE
    const fn lte() -> Self {
        Self {
            connection_request_msg: "RRC connection request",
            idle_to_connected_msg: "RRC connection setup complete",
            connected_to_idle_msg: "RRC connection release",
            to_inactive_msg: None,
            inactive_to_connected_msg: None,
        }
    }

    /// Get state machine configuration for NR (5G)
    const fn nr() -> Self {
        Self {
            connection_request_msg: "RRC setup request",
            idle_to_connected_msg: "RRC setup complete",
            connected_to_idle_msg: "RRC release",
            to_inactive_msg: Some("RRC suspendConfig"), // TODO: this message should be in the AdditionalInfos
            inactive_to_connected_msg: Some("RRC resume complete"),
        }
    }

    /// Get state machine for a given technology
    fn for_technology(tech: Technology) -> Self {
        match tech {
            Technology::LTE => Self::lte(),
            Technology::NR => Self::nr(),
            Technology::Unknown => Self::lte(), // Default to LTE for unknown
        }
    }

    /// Case-insensitive match between a canal message and one of the configured
    /// state-machine messages.
    ///
    /// Both `is_pertinent_message` (used to decide whether to show the direction arrow)
    /// and every transition check below funnel through this single predicate, so the two
    /// can never disagree about whether a given message "is" a particular configured
    /// message (previously one used loose case-insensitive substring matching with extra
    /// hardcoded patterns while the other used strict, case-sensitive equality).
    fn message_is(candidate: &str, target: &str) -> bool {
        candidate.eq_ignore_ascii_case(target)
    }

    /// Check if a message is pertinent (affects RRC state)
    fn is_pertinent_message(&self, canal_msg: &str) -> bool {
        let msg_lower = canal_msg.to_lowercase();

        Self::message_is(canal_msg, self.connection_request_msg)
            || Self::message_is(canal_msg, self.idle_to_connected_msg)
            || Self::message_is(canal_msg, self.connected_to_idle_msg)
            || self.to_inactive_msg.is_some_and(|m| Self::message_is(canal_msg, m))
            || self.inactive_to_connected_msg.is_some_and(|m| Self::message_is(canal_msg, m))
            || msg_lower.contains("rrc setup")
            || msg_lower.contains("rrc connection setup")
    }
}

/// Check whether a raw log line mentions a signalling or data radio bearer (SRBx / DRBx).
fn line_has_bearer_id(line: &str) -> bool {
    line.split_whitespace().any(|token| {
        let digits = token.strip_prefix("SRB").or_else(|| token.strip_prefix("DRB"));
        digits.is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
    })
}

/// Check whether a trace, by itself, implies the RRC connection must already be active.
///
/// This is used as a fallback for when we start observing a trace mid-session and
/// therefore never saw the initiating "RRC setup request"/"RRC connection request"
/// messages: some lower-layer traffic can only happen once the UE is already
/// RRC CONNECTED, so we can shortcut straight to that state instead of staying stuck in
/// IDLE forever. Returns a short reason (for logging) when the shortcut applies.
fn shortcut_active_reason(event: &Trace) -> Option<&'static str> {
    match &event.additional_infos {
        // Traffic on the dedicated control channel is, by construction, only possible
        // once the UE is RRC CONNECTED (LTE: "DCCH", NR: "DCCH-NR").
        AdditionalInfos::RRCInfos(infos) if infos.canal.contains("DCCH") => Some("DCCH traffic"),
        // RLC/PDCP layers carry no structured info (see `AdditionalInfos::None`), but a
        // signalling (SRBx) or data (DRBx) radio bearer only exists once the RRC
        // connection is set up, so seeing one on those layers is enough to infer it.
        AdditionalInfos::None if matches!(event.layer, Layer::RLC | Layer::PDCP) => event
            .text
            .as_ref()
            .and_then(|lines| lines.first())
            .filter(|line| line_has_bearer_id(line))
            .map(|_| "SRB/DRB traffic"),
        _ => None,
    }
}

/// RRC state and the message that led to it
#[derive(Debug, Clone, PartialEq)]
pub struct RrcStatus {
    /// Connection state
    pub state: RrcState,
    /// Canal of the message (None for states inferred by a shortcut)
    pub canal: Option<String>,
    /// Canal message (None for states inferred by a shortcut)
    pub canal_msg: Option<String>,
    /// Direction of the message
    pub direction: Option<Direction>,
}

/// RRC section: running state plus its history (for navigation)
#[derive(Debug, Clone, Default)]
pub struct RrcSection {
    /// Technology, from the file metadata
    technology: Technology,
    /// State after the last applied trace
    state: RrcState,
    /// State changes by trace index
    pub history: History<RrcStatus>,
}

impl RrcSection {
    /// Set the technology that selects the state machine
    pub fn set_technology(&mut self, technology: Technology) {
        self.technology = technology;
    }

    /// Whether a message is pertinent for the RRC state (e.g. broadcast messages are not)
    pub fn is_pertinent(&self, canal_msg: &str) -> bool {
        RrcStateMachine::for_technology(self.technology).is_pertinent_message(canal_msg)
    }

    /// Update the section with a trace. Must be called on traces in order.
    pub fn apply(&mut self, event: &Trace, index: usize) {
        // Shortcut: infer an already-active connection from lower-layer traffic, useful
        // when we start observing mid-session (see `shortcut_active_reason`).
        if self.state != RrcState::Connected
            && let Some(reason) = shortcut_active_reason(event)
        {
            log::info!(
                "RRC Status: idx={} inferred active connection via shortcut ({}) - forcing state to Connected",
                index,
                reason
            );
            self.state = RrcState::Connected;
            self.history.push(
                index,
                RrcStatus {
                    state: self.state,
                    canal: None,
                    canal_msg: None,
                    direction: event.additional_infos.get_direction(),
                },
            );
        }

        if let AdditionalInfos::RRCInfos(infos) = &event.additional_infos {
            let previous = self.state;
            self.update_state(infos.canal_msg.as_str(), &RrcStateMachine::for_technology(self.technology));
            if self.state != previous {
                log::info!(
                    "RRC Status: state changed at idx={} from {:?} to {:?} (msg={:?})",
                    index,
                    previous,
                    self.state,
                    infos.canal_msg
                );
            }
            self.history.push(
                index,
                RrcStatus {
                    state: self.state,
                    canal: Some(infos.canal.to_owned()),
                    canal_msg: Some(infos.canal_msg.to_owned()),
                    direction: Some(infos.direction.clone()),
                },
            );
        }
    }

    /// Update the state based on an RRC message
    fn update_state(&mut self, canal_msg: &str, state_machine: &RrcStateMachine) {
        // Connection request implies UE is in IDLE state
        if RrcStateMachine::message_is(canal_msg, state_machine.connection_request_msg) {
            self.state = RrcState::Idle;
            return;
        }
        let is = |target: &str| RrcStateMachine::message_is(canal_msg, target);
        match self.state {
            RrcState::Idle if is(state_machine.idle_to_connected_msg) => self.state = RrcState::Connected,
            RrcState::Connected if is(state_machine.connected_to_idle_msg) => self.state = RrcState::Idle,
            // NR-specific transitions: suspend / resume
            RrcState::Connected if self.technology == Technology::NR && state_machine.to_inactive_msg.is_some_and(is) => {
                self.state = RrcState::Inactive;
            }
            RrcState::Inactive
                if self.technology == Technology::NR && state_machine.inactive_to_connected_msg.is_some_and(is) =>
            {
                self.state = RrcState::Connected;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;
    use crate::interface::association::TraceRelation;
    use crate::interface::parser::parser_rrc::RRCInfos;
    fn trace(layer: Layer, additional_infos: AdditionalInfos, text: Option<Vec<String>>) -> Trace {
        Trace {
            timestamp: 0,
            layer,
            direction: Direction::NA,
            ue_id: None,
            additional_infos,
            text,
            binary: None,
            relation: TraceRelation::default(),
            merged: None,
        }
    }

    #[test]
    fn line_has_bearer_id_detects_srb_and_drb() {
        assert!(line_has_bearer_id("10:32:29.569 [RLC] UL 0001 SRB2 D/C=1 P=1 SI=00 SN=0"));
        assert!(line_has_bearer_id("10:32:29.600 [PDCP] DL 0001 DRB2 D/C=1 SN=0"));
        assert!(!line_has_bearer_id("10:32:29.569 [RLC] UL 0001 D/C=1 P=1 SI=00 SN=0"));
        // Not a valid bearer id (no digits after the prefix)
        assert!(!line_has_bearer_id("some SRB text without a number"));
    }

    #[test]
    fn message_is_case_insensitive() {
        assert!(RrcStateMachine::message_is("RRC setup complete", "RRC setup complete"));
        assert!(RrcStateMachine::message_is("rrc SETUP Complete", "RRC setup complete"));
        assert!(!RrcStateMachine::message_is("RRC setup", "RRC setup complete"));
    }

    #[test]
    fn bare_setup_message_is_pertinent_but_does_not_change_state() {
        let nr = RrcStateMachine::nr();
        // The network's bare "RRC setup" response is part of the handshake (pertinent,
        // shows a direction arrow) but is not itself a configured transition message.
        assert!(nr.is_pertinent_message("RRC setup"));
        assert!(!RrcStateMachine::message_is("RRC setup", nr.idle_to_connected_msg));
        assert!(!RrcStateMachine::message_is("RRC setup", nr.connection_request_msg));

        let lte = RrcStateMachine::lte();
        assert!(lte.is_pertinent_message("RRC connection setup"));
        assert!(!RrcStateMachine::message_is(
            "RRC connection setup",
            lte.idle_to_connected_msg
        ));
    }

    #[test]
    fn shortcut_detects_dcch_traffic() {
        let event = trace(
            Layer::RRC,
            AdditionalInfos::RRCInfos(RRCInfos {
                direction: Direction::DL,
                canal: "DCCH-NR".to_string(),
                canal_msg: "DL information transfer".to_string(),
            }),
            None,
        );
        assert_eq!(shortcut_active_reason(&event), Some("DCCH traffic"));
    }

    #[test]
    fn shortcut_ignores_common_control_channel() {
        let event = trace(
            Layer::RRC,
            AdditionalInfos::RRCInfos(RRCInfos {
                direction: Direction::UL,
                canal: "CCCH-NR".to_string(),
                canal_msg: "RRC setup request".to_string(),
            }),
            None,
        );
        assert_eq!(shortcut_active_reason(&event), None);
    }

    #[test]
    fn shortcut_detects_bearer_traffic_on_rlc_and_pdcp() {
        let rlc = trace(
            Layer::RLC,
            AdditionalInfos::None,
            Some(vec!["10:32:29.629 [RLC] UL 0001 DRB2 D/C=0 CPT=0 ACK_SN=1".to_string()]),
        );
        assert_eq!(shortcut_active_reason(&rlc), Some("SRB/DRB traffic"));

        let pdcp = trace(
            Layer::PDCP,
            AdditionalInfos::None,
            Some(vec!["10:32:29.570 [PDCP] DL 0001 SRB1 SN=7".to_string()]),
        );
        assert_eq!(shortcut_active_reason(&pdcp), Some("SRB/DRB traffic"));
    }

    #[test]
    fn shortcut_ignores_other_layers_and_missing_bearer_id() {
        let mac = trace(Layer::MAC, AdditionalInfos::None, Some(vec!["some MAC line".to_string()]));
        assert_eq!(shortcut_active_reason(&mac), None);

        let rlc_no_bearer = trace(
            Layer::RLC,
            AdditionalInfos::None,
            Some(vec!["10:32:29.629 [RLC] UL 0001 D/C=0 CPT=0 ACK_SN=1".to_string()]),
        );
        assert_eq!(shortcut_active_reason(&rlc_no_bearer), None);
    }
}
