//! Bearers section: signaling (SRB) and traffic (DRB) radio bearer state machines.
//!
//! The state only changes when an RRC message configuring (or releasing) a bearer is passed.

use super::History;
use crate::data::{AdditionalInfos, Trace};

/// Signaling radio bearer state
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SrbState {
    /// No signaling bearer established
    #[default]
    None,
    /// SRB1 established
    Srb1,
    /// SRB2 established
    Srb2,
    /// SRB3 established
    Srb3,
}

/// Data radio bearer state
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DrbState {
    /// No data bearer established
    #[default]
    None,
    /// DRB1 established
    Drb1,
    /// DRB2 established
    Drb2,
    /// DRB3 established
    Drb3,
}

/// Target of a bearer transition
#[derive(Debug, Clone, Copy)]
enum BearerTarget {
    /// Signaling bearer
    Srb(SrbState),
    /// Data bearer
    Drb(DrbState),
}

/// A bearer transition: `message` carrying `identity_field identity` inside `list`
/// moves the matching state machine to `target`.
struct BearerTransition {
    /// RRC messages (canal message) triggering the transition
    messages: &'static [&'static str],
    /// ASN.1 list containing the bearer (e.g. "srb-ToAddModList")
    list: &'static str,
    /// Identity field inside the list (e.g. "srb-Identity")
    identity_field: &'static str,
    /// Bearer identity
    identity: u32,
    /// Resulting state
    target: BearerTarget,
}

/// Messages that start a new RRC connection: every bearer is reset before
/// applying the transitions of the message (e.g. RRC setup only adds SRB1).
const CONNECTION_SETUP_MSGS: &[&str] = &["RRC setup", "RRC connection setup"];

/// Messages that release every bearer
const CONNECTION_RELEASE_MSGS: &[&str] = &["RRC release", "RRC connection release"];

/// RRC reconfiguration messages (NR and LTE names)
const RECONFIGURATION_MSGS: &[&str] = &["RRC reconfiguration", "RRC connection reconfiguration"];

/// Bearer transitions, applied in order (the last matching one wins for each bearer type)
const TRANSITIONS: &[BearerTransition] = &[
    // RRC setup > radioBearerConfig > srb-ToAddModList > srb-Identity 1
    BearerTransition {
        messages: CONNECTION_SETUP_MSGS,
        list: "srb-ToAddModList",
        identity_field: "srb-Identity",
        identity: 1,
        target: BearerTarget::Srb(SrbState::Srb1),
    },
    // RRC reconfiguration > radioBearerConfig > srb-ToAddModList > srb-Identity 2
    BearerTransition {
        messages: RECONFIGURATION_MSGS,
        list: "srb-ToAddModList",
        identity_field: "srb-Identity",
        identity: 2,
        target: BearerTarget::Srb(SrbState::Srb2),
    },
    // TODO: SRB3 - add the message type and path, e.g.
    // BearerTransition { messages: &[...], list: "...", identity_field: "srb-Identity", identity: 3,
    //                    target: BearerTarget::Srb(SrbState::Srb3) },
    //
    // RRC reconfiguration > radioBearerConfig > drb-ToAddModList > drb-Identity 1
    BearerTransition {
        messages: RECONFIGURATION_MSGS,
        list: "drb-ToAddModList",
        identity_field: "drb-Identity",
        identity: 1,
        target: BearerTarget::Drb(DrbState::Drb1),
    },
    // RRC reconfiguration > radioBearerConfig > drb-ToAddModList > drb-Identity 2
    BearerTransition {
        messages: RECONFIGURATION_MSGS,
        list: "drb-ToAddModList",
        identity_field: "drb-Identity",
        identity: 2,
        target: BearerTarget::Drb(DrbState::Drb2),
    },
    // TODO: DRB3 - add the message type and path, e.g.
    // BearerTransition { messages: &[...], list: "drb-ToAddModList", identity_field: "drb-Identity", identity: 3,
    //                    target: BearerTarget::Drb(DrbState::Drb3) },
];

/// Case-insensitive match of a canal message against a list of messages
fn message_in(canal_msg: &str, messages: &[&str]) -> bool {
    messages.iter().any(|m| canal_msg.eq_ignore_ascii_case(m))
}

/// Collect the identities `identity_field N` found inside the ASN.1 block `list { ... }`.
///
/// Fields written as `field: N` (e.g. `servedRadioBearer srb-Identity: 1` in the
/// cell group config) are not bearer additions and are ignored.
fn identities_in_list(lines: &[String], list: &str, identity_field: &str) -> Vec<u32> {
    let mut ids = Vec::new();
    let mut depth: i32 = 0;
    for line in lines {
        let trimmed = line.trim();
        if depth == 0 {
            if trimmed.starts_with(list) {
                depth = brace_delta(trimmed);
            }
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix(identity_field)
            && rest.starts_with(char::is_whitespace)
            && let Ok(id) = rest.trim().trim_end_matches(',').parse()
        {
            ids.push(id);
        }
        depth += brace_delta(trimmed);
        depth = depth.max(0);
    }
    ids
}

/// Net number of opened braces in a line
fn brace_delta(line: &str) -> i32 {
    line.chars().fold(0, |acc, c| match c {
        '{' => acc + 1,
        '}' => acc - 1,
        _ => acc,
    })
}

/// Bearer states after `event`, starting from `(srb, drb)`.
/// Returns `None` if the event does not affect the bearers.
fn next_states(event: &Trace, srb: SrbState, drb: DrbState) -> Option<(SrbState, DrbState)> {
    let AdditionalInfos::RRCInfos(infos) = &event.additional_infos else {
        return None;
    };
    let msg = infos.canal_msg.as_str();
    if message_in(msg, CONNECTION_RELEASE_MSGS) {
        return Some((SrbState::None, DrbState::None));
    }
    let (mut srb, mut drb) = if message_in(msg, CONNECTION_SETUP_MSGS) {
        (SrbState::None, DrbState::None)
    } else {
        (srb, drb)
    };
    let mut matched = message_in(msg, CONNECTION_SETUP_MSGS);
    let lines = event.text.as_deref().unwrap_or_default();
    for transition in TRANSITIONS.iter().filter(|t| message_in(msg, t.messages)) {
        if identities_in_list(lines, transition.list, transition.identity_field).contains(&transition.identity) {
            matched = true;
            match transition.target {
                BearerTarget::Srb(s) => srb = s,
                BearerTarget::Drb(d) => drb = d,
            }
        }
    }
    matched.then_some((srb, drb))
}

/// SRB / DRB state at a point of the trace
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Bearers {
    /// Signaling radio bearer state
    pub srb: SrbState,
    /// Data radio bearer state
    pub drb: DrbState,
}

/// Bearers section: running state plus its history (for navigation)
#[derive(Debug, Clone, Default)]
pub struct BearerSection {
    /// State after the last applied trace
    current: Bearers,
    /// State changes by trace index
    pub history: History<Bearers>,
}

impl BearerSection {
    /// Update the section with a trace. Must be called on traces in order.
    pub fn apply(&mut self, trace: &Trace, index: usize) {
        if let Some((srb, drb)) = next_states(trace, self.current.srb, self.current.drb) {
            log::debug!("Bearers: idx={} srb={:?} drb={:?}", index, srb, drb);
            self.current = Bearers { srb, drb };
            self.history.push(index, self.current);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;
    use crate::interface::association::TraceRelation;
    use crate::interface::layer::Layer;
    use crate::interface::parser::parser_rrc::RRCInfos;
    use crate::interface::types::Direction;

    fn rrc_trace(canal_msg: &str, body: &str) -> Trace {
        Trace {
            timestamp: 0,
            layer: Layer::RRC,
            direction: Direction::DL,
            ue_id: None,
            additional_infos: AdditionalInfos::RRCInfos(RRCInfos {
                direction: Direction::DL,
                canal: "DCCH-NR".to_string(),
                canal_msg: canal_msg.to_string(),
            }),
            text: Some(body.lines().map(str::to_string).collect()),
            binary: None,
            relation: TraceRelation::default(),
            merged: None,
        }
    }

    const SETUP: &str = "13:21:07.039 [RRC] DL 0048 01 CCCH-NR: RRC setup
        {
          message c1: rrcSetup: {
            criticalExtensions rrcSetup: {
              radioBearerConfig {
                srb-ToAddModList {
                  {
                    srb-Identity 1
                  }
                }
              },
              masterCellGroup {
                rlc-BearerToAddModList {
                  {
                    servedRadioBearer srb-Identity: 1,";

    const RECONF: &str = "13:21:07.094 [RRC] DL 0048 01 DCCH-NR: RRC reconfiguration
        {
              radioBearerConfig {
                srb-ToAddModList {
                  {
                    srb-Identity 2
                  }
                },
                drb-ToAddModList {
                  {
                    cnAssociation sdap-Config: {
                      pdu-Session 5,
                      mappedQoS-FlowsToAdd {
                        1
                      }
                    },
                    drb-Identity 1,
                    pdcp-Config {
                    }
                  }
                }
              },
              servedRadioBearer drb-Identity: 2,";

    #[test]
    fn identities_ignore_other_blocks() {
        let lines: Vec<String> = RECONF.lines().map(str::to_string).collect();
        assert_eq!(identities_in_list(&lines, "srb-ToAddModList", "srb-Identity"), vec![2]);
        assert_eq!(identities_in_list(&lines, "drb-ToAddModList", "drb-Identity"), vec![1]);
    }

    #[test]
    fn state_machine_setup_reconf_release() {
        let setup = next_states(&rrc_trace("RRC setup", SETUP), SrbState::None, DrbState::Drb1);
        assert_eq!(setup, Some((SrbState::Srb1, DrbState::None)));

        let reconf = next_states(&rrc_trace("RRC reconfiguration", RECONF), SrbState::Srb1, DrbState::None);
        assert_eq!(reconf, Some((SrbState::Srb2, DrbState::Drb1)));

        let release = next_states(&rrc_trace("RRC release", ""), SrbState::Srb2, DrbState::Drb1);
        assert_eq!(release, Some((SrbState::None, DrbState::None)));
    }

    #[test]
    fn unrelated_message_keeps_state() {
        assert_eq!(
            next_states(&rrc_trace("DL information transfer", ""), SrbState::Srb2, DrbState::Drb1),
            None
        );
        // Reconfiguration without bearer config does not change anything
        assert_eq!(
            next_states(&rrc_trace("RRC reconfiguration", "{ }"), SrbState::Srb2, DrbState::Drb1),
            None
        );
    }

    #[test]
    fn navigation_restores_history() {
        let mut section = BearerSection::default();
        section.apply(&rrc_trace("RRC setup", SETUP), 2);
        section.apply(&rrc_trace("RRC reconfiguration", RECONF), 5);
        let at = |i| section.history.at(i).copied().unwrap_or_default();
        assert_eq!(at(1), Bearers::default());
        assert_eq!((at(3).srb, at(3).drb), (SrbState::Srb1, DrbState::None));
        assert_eq!((at(9).srb, at(9).drb), (SrbState::Srb2, DrbState::Drb1));
    }
}
