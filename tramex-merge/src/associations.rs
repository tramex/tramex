//! Conservative source-local association extraction.

use tramex_tools::data::{AdditionalInfos, Trace};
use tramex_tools::interface::association::{AssociationRule, SearchDirection, ToPhyRule};
use tramex_tools::interface::layer::Layer;
use tramex_tools::interface::types::{Direction, SourceLog};

use crate::capture::Capture;
use crate::ngap::strict_wire;
use crate::pairing::Choice;

/// Node-local parent links indexed by capture event.
pub(crate) struct LocalLinks {
    /// Unique proven parent indices for each event.
    pub(crate) parents: Vec<Vec<usize>>,
    /// Number of source rows with multiple or unusable candidate choices.
    pub(crate) ambiguous: usize,
}

#[derive(Default)]
struct Evidence {
    wire: Option<Vec<u8>>,
    malformed_wire: bool,
    rrc_containers: Vec<Vec<u8>>,
    ngap_containers: Vec<Vec<u8>>,
    nas_containers: Vec<Vec<u8>>,
}

/// Extract byte vectors from ASN.1-style hexadecimal literals such as `'0102'H`.
fn hex_literal_bytes(text: &str) -> Vec<Vec<u8>> {
    let mut result = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('\'') {
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find('\'') else { break };
        let hex = &after_open[..close];
        let suffix = after_open[close + 1..].chars().next();
        if suffix == Some('H')
            && !hex.is_empty()
            && hex.len().is_multiple_of(2)
            && hex.chars().all(|c| c.is_ascii_hexdigit())
        {
            let bytes = (0..hex.len() / 2)
                .filter_map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok())
                .collect::<Vec<_>>();
            if bytes.len() == hex.len() / 2 {
                result.push(bytes);
            }
        }
        rest = &after_open[close + 1..];
    }
    result
}

/// Return the net brace-depth change caused by one source line.
fn brace_delta(line: &str) -> i32 {
    line.chars().fold(0, |depth, c| match c {
        '{' => depth + 1,
        '}' => depth - 1,
        _ => depth,
    })
}

/// Return the text following an exact field name, rejecting prefix-only matches.
fn field_tail<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(name)?;
    if rest.is_empty() || rest.starts_with(char::is_whitespace) || rest.starts_with(':') {
        Some(rest.trim_start_matches(':').trim())
    } else {
        None
    }
}

/// Extract NAS payloads carried by RRC dedicated-message or NAS-container fields.
fn rrc_containers(lines: &[String]) -> Vec<Vec<u8>> {
    let mut result = Vec::new();
    let mut list_depth = 0i32;
    for line in lines.iter().skip(1) {
        let trimmed = line.trim();
        if list_depth > 0 {
            result.extend(hex_literal_bytes(trimmed));
            list_depth += brace_delta(trimmed);
            if list_depth <= 0 {
                list_depth = 0;
            }
            continue;
        }
        if field_tail(trimmed, "dedicatedNAS-MessageList").is_some() {
            list_depth = brace_delta(trimmed).max(1);
            result.extend(hex_literal_bytes(trimmed));
        } else if field_tail(trimmed, "dedicatedNAS-Message").is_some()
            || field_tail(trimmed, "nas-MessageContainer").is_some()
        {
            result.extend(hex_literal_bytes(trimmed));
        }
    }
    result.sort();
    result.dedup();
    result
}

/// Extract NAS-PDU values from decoded NGAP information elements.
fn ngap_containers(lines: &[String]) -> Vec<Vec<u8>> {
    let mut result = Vec::new();
    let mut pending: Option<Vec<u8>> = None;
    let mut seeking_value = false;
    for line in lines.iter().skip(1) {
        let compact = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if field_tail(&compact, "id").is_some_and(|value| value.trim_end_matches(',').trim_end() == "id-NAS-PDU") {
            pending = None;
            seeking_value = true;
            continue;
        }
        if seeking_value && (compact.starts_with("value:") || compact.starts_with("value ")) {
            let literals = hex_literal_bytes(&compact);
            pending = match literals.as_slice() {
                [one] => Some(one.clone()),
                _ => None,
            };
            seeking_value = false;
            if compact.rfind("'H").is_some_and(|end| compact[end + 2..].contains('}'))
                && let Some(bytes) = pending.take()
            {
                result.push(bytes);
            }
            continue;
        }
        if compact.starts_with('}') {
            if !seeking_value && let Some(bytes) = pending.take() {
                result.push(bytes);
            }
            seeking_value = false;
        }
    }
    result.sort();
    result.dedup();
    result
}

/// Extract nested NAS payloads carried by a decoded NAS message.
fn nas_containers(lines: &[String]) -> Vec<Vec<u8>> {
    let mut result = Vec::new();
    for (index, line) in lines.iter().enumerate().skip(1) {
        let trimmed = line.trim();
        if field_tail(trimmed, "nas-MessageContainer").is_some() {
            result.extend(hex_literal_bytes(trimmed));
        } else if trimmed.starts_with("NAS message container:")
            && let Ok(Some(bytes)) = strict_wire(&lines[index..])
        {
            result.push(bytes);
        }
    }
    result.retain(|bytes| !bytes.is_empty());
    result.sort();
    result.dedup();
    result
}

/// Collect strict wire bytes and decoded container bytes for every event in a capture.
fn evidence(capture: &Capture) -> Vec<Evidence> {
    capture
        .events
        .iter()
        .map(|event| {
            let mut result = Evidence::default();
            let Some(lines) = event.trace.text.as_deref() else {
                return result;
            };
            if matches!(event.trace.layer, Layer::NAS | Layer::RRC | Layer::NGAP) {
                match strict_wire(lines) {
                    Ok(wire) => result.wire = wire,
                    Err(()) => result.malformed_wire = true,
                }
            }
            match event.trace.layer {
                Layer::RRC => result.rrc_containers = rrc_containers(lines),
                Layer::NGAP => result.ngap_containers = ngap_containers(lines),
                Layer::NAS => result.nas_containers = nas_containers(lines),
                _ => {}
            }
            result
        })
        .collect()
}

/// Return the original first header line preserved for an event.
fn raw_header(trace: &Trace) -> Option<&str> {
    trace.text.as_ref()?.first().map(String::as_str)
}

/// Parse a hexadecimal token at a fixed column in the original event header.
fn header_hex(trace: &Trace, column: usize) -> Option<u64> {
    let token = raw_header(trace)?.split_whitespace().nth(column)?;
    u64::from_str_radix(token, 16).ok()
}

/// Check that an upper-layer row and a PHY carrier refer to the same local cell when known.
fn matching_local_cell(upper: &Trace, phy: &Trace) -> bool {
    if !matches!(upper.layer, Layer::MAC | Layer::RRC) {
        return true;
    }
    match (header_hex(upper, 4), header_hex(phy, 4)) {
        (Some(upper_cell), Some(phy_cell)) => upper_cell == phy_cell,
        (None, _) => true,
        (Some(_), None) => false,
    }
}

/// Scan a bounded region of a capture and report zero, one, or multiple qualifying candidates.
fn scan_side(
    capture: &Capture,
    index: usize,
    direction: SearchDirection,
    window: usize,
    time_limit_ms: Option<u64>,
    mut qualifies: impl FnMut(usize) -> bool,
) -> Choice {
    let mut candidates = Vec::new();
    let mut visit = |pos: usize, candidates: &mut Vec<usize>| {
        if pos >= capture.events.len() || pos == index {
            return;
        }
        if let Some(limit) = time_limit_ms
            && capture.events[pos].time_ms.abs_diff(capture.events[index].time_ms) > limit
        {
            return;
        }
        if qualifies(pos) {
            candidates.push(pos);
        }
    };
    match direction {
        SearchDirection::BackwardOnly => {
            for pos in (index.saturating_sub(window)..index).rev() {
                visit(pos, &mut candidates);
                if candidates.len() == 2 {
                    break;
                }
            }
        }
        SearchDirection::ForwardOnly => {
            for pos in index + 1..(index + 1 + window).min(capture.events.len()) {
                visit(pos, &mut candidates);
                if candidates.len() == 2 {
                    break;
                }
            }
        }
        _ => {
            for pos in index.saturating_sub(window)..(index + 1 + window).min(capture.events.len()) {
                visit(pos, &mut candidates);
                if candidates.len() == 2 {
                    break;
                }
            }
        }
    }
    match candidates.as_slice() {
        [] => Choice::None,
        [one] => Choice::One(*one),
        _ => Choice::Many,
    }
}

/// Normalize observer-specific directions to the UE-to-core uplink/downlink axis.
fn canonical_uplink(source: SourceLog, layer: &Layer, direction: &Direction) -> Option<bool> {
    match direction {
        Direction::UL => Some(true),
        Direction::DL => Some(false),
        Direction::TO | Direction::FROM if *layer == Layer::NGAP => {
            let observer_sent = *direction == Direction::TO;
            Some(match source {
                SourceLog::ENB => observer_sent,
                SourceLog::MME => !observer_sent,
                SourceLog::UE => return None,
            })
        }
        _ => None,
    }
}

/// Extract the source-specific NGAP connection-scope identifier from an event header.
fn ngap_scope_id(source: SourceLog, trace: &Trace) -> Option<u64> {
    let column = match source {
        SourceLog::ENB => 4,
        SourceLog::MME => 3,
        SourceLog::UE => return None,
    };
    header_hex(trace, column)
}

/// Check that a NAS event is byte-for-byte contained in a compatible parent event.
fn nas_parent_compatible(capture: &Capture, child: usize, parent: usize, evidence: &[Evidence]) -> bool {
    let child_event = &capture.events[child];
    let parent_event = &capture.events[parent];
    let child_wire = evidence[child].wire.as_ref().filter(|wire| !wire.is_empty());
    let Some(child_wire) = child_wire else { return false };
    let containers = match parent_event.trace.layer {
        Layer::RRC => &evidence[parent].rrc_containers,
        Layer::NGAP => &evidence[parent].ngap_containers,
        Layer::NAS => &evidence[parent].nas_containers,
        _ => return false,
    };
    if !containers.iter().any(|bytes| bytes == child_wire) {
        return false;
    }
    if parent_event.trace.layer == Layer::NAS {
        let parent_wire = evidence[parent].wire.as_ref();
        if parent_wire.is_none_or(|wire| wire.len() <= child_wire.len()) {
            return false;
        }
    }
    let child_up = canonical_uplink(capture.source, &child_event.trace.layer, &child_event.trace.direction);
    let parent_up = canonical_uplink(capture.source, &parent_event.trace.layer, &parent_event.trace.direction);
    if child_up.is_none() || child_up != parent_up {
        return false;
    }
    match parent_event.trace.layer {
        Layer::RRC | Layer::NAS => child_event.trace.ue_id.is_some() && child_event.trace.ue_id == parent_event.trace.ue_id,
        Layer::NGAP => {
            child_event.trace.ue_id.is_some()
                && child_event.trace.ue_id == ngap_scope_id(capture.source, &parent_event.trace)
        }
        _ => false,
    }
}

/// Conservatively build source-local parent links from proven PHY carriers and containers.
pub(crate) fn associate(capture: &Capture) -> LocalLinks {
    let mut parents = vec![Vec::new(); capture.events.len()];
    let mut ambiguous = 0usize;
    let evidence = evidence(capture);
    for (index, event) in capture.events.iter().enumerate() {
        let layer = event.trace.layer.clone();
        if !matches!(layer, Layer::MAC | Layer::RLC | Layer::PDCP | Layer::RRC | Layer::NAS) {
            continue;
        }

        if capture.source != SourceLog::MME {
            let rule = ToPhyRule::new(layer.clone());
            if rule.applies_to(&event.trace)
                && let Some(received) = SearchDirection::is_received(capture.source, &event.trace.direction)
            {
                let search = SearchDirection::for_relation(capture.source, &event.trace.direction, true).strict();
                let choice = scan_side(capture, index, search, rule.window_size(), Some(10), |pos| {
                    let candidate = &capture.events[pos].trace;
                    let broadcast = matches!(&event.trace.additional_infos, AdditionalInfos::RRCInfos(info) if info.canal.starts_with("BCCH"));
                    let same_unicast = event.trace.ue_id.is_some() && event.trace.ue_id == candidate.ue_id;
                    (broadcast || same_unicast)
                        && matching_local_cell(&event.trace, candidate)
                        && ToPhyRule::matches_carrier(&event.trace, candidate)
                });
                match choice {
                    Choice::One(carrier) => {
                        let receiver_crc_failed = received
                            && raw_header(&capture.events[carrier].trace).is_some_and(|header| {
                                let mut values = header.split_whitespace().filter_map(|token| token.strip_prefix("crc="));
                                let decision = values.next();
                                let allowed = decision.is_none_or(|value| value == "OK") && values.next().is_none();
                                !allowed
                            });
                        if receiver_crc_failed {
                            ambiguous += 1;
                        } else {
                            parents[index].push(carrier);
                        }
                    }
                    Choice::Many => ambiguous += 1,
                    Choice::None => {}
                }
            }
        }

        if layer == Layer::NAS
            && !evidence[index].malformed_wire
            && evidence[index].wire.as_ref().is_some_and(|wire| !wire.is_empty())
        {
            for parent_layer in [Layer::RRC, Layer::NGAP, Layer::NAS] {
                let parent_direction = if parent_layer == Layer::NGAP {
                    match (capture.source, &event.trace.direction) {
                        (SourceLog::ENB, Direction::UL) | (SourceLog::MME, Direction::DL) => Direction::TO,
                        (SourceLog::ENB, Direction::DL) | (SourceLog::MME, Direction::UL) => Direction::FROM,
                        _ => event.trace.direction.clone(),
                    }
                } else {
                    event.trace.direction.clone()
                };
                let search = SearchDirection::for_relation(capture.source, &parent_direction, true).strict();
                let choice = scan_side(capture, index, search, 24, None, |pos| {
                    capture.events[pos].trace.layer == parent_layer && nas_parent_compatible(capture, index, pos, &evidence)
                });
                match choice {
                    Choice::One(parent) if !parents[index].contains(&parent) => parents[index].push(parent),
                    Choice::One(_) => {}
                    Choice::Many => ambiguous += 1,
                    Choice::None => {}
                }
            }
        }
    }
    LocalLinks { parents, ambiguous }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::Capture;

    fn capture(source: SourceLog, rows: Vec<String>) -> Capture {
        Capture::parse(source, "x.log".to_owned(), rows.concat()).unwrap()
    }

    fn phy(direction: &str, ms: i64, crc: &str) -> String {
        format!(
            "00:00:00.{ms:03} [PHY] {direction} 0001 00 479f     1.0 {}: harq=0 prb=3 symb=0:14 k1=2 CW0: tb_len=10 mod=2 rv_idx=0 crc={crc} ack=1\n",
            if direction == "UL" { "PUSCH" } else { "PDSCH" }
        )
    }

    fn rrc(direction: &str, ms: i64) -> String {
        format!("00:00:00.{ms:03} [RRC] {direction} 0001 00 DCCH: Test message\n")
    }

    #[test]
    fn failed_receiver_crc_blocks_dl_but_not_sender_side_link() {
        let ue = capture(SourceLog::UE, vec![phy("DL", 1, "FAIL"), rrc("DL", 2)]);
        let links = associate(&ue);
        assert!(links.parents[1].is_empty());
        assert_eq!(links.ambiguous, 1);

        let gnb = capture(SourceLog::ENB, vec![rrc("DL", 1), phy("DL", 2, "FAIL")]);
        let links = associate(&gnb);
        assert_eq!(links.parents[0], vec![1]);
        assert_eq!(links.ambiguous, 0);
    }

    #[test]
    fn sender_ue_ul_order_is_forward_and_successful() {
        let ue = capture(SourceLog::UE, vec![rrc("UL", 1), phy("UL", 2, "FAIL")]);
        let links = associate(&ue);
        assert_eq!(links.parents[0], vec![1]);
    }

    fn nas(ms: i64, bytes: &str) -> String {
        format!("00:00:00.{ms:03} [NAS] UL 0048 5GMM: Test NAS\n  0000  {bytes}\n")
    }

    #[test]
    fn rrc_and_ngap_exact_containers_link_nas() {
        let rrc_parent = "00:00:00.001 [RRC] UL 0048 00 DCCH: Uplink information transfer\n  message: {\n    dedicatedNAS-Message '0102'H\n  }\n".to_owned();
        let ue = capture(SourceLog::UE, vec![nas(2, "01 02"), rrc_parent]);
        let links = associate(&ue);
        assert_eq!(links.parents[0], vec![1]);

        let ngap_parent = "00:00:00.001 [NGAP] TO 0080 0048 127.0.0.1:38412 Uplink NAS transport\n  initiatingMessage: {\n    procedureCode: 1,\n    value: {\n      {\n        id: id-NAS-PDU,\n        criticality: ignore,\n        value: '0102'H\n      }\n    }\n  }\n".to_owned();
        let gnb = capture(SourceLog::ENB, vec![nas(1, "01 02"), ngap_parent.clone()]);
        let links = associate(&gnb);
        assert!(links.parents[0].contains(&1));

        let wrong_order = capture(SourceLog::ENB, vec![ngap_parent.clone(), nas(2, "01 02")]);
        let links = associate(&wrong_order);
        assert!(!links.parents[1].contains(&0));

        let mme_parent = ngap_parent.replace("] TO", "] FROM");
        let mme_child = nas(2, "01 02").replace("[NAS] UL 0048", "[NAS] UL 0080");
        let mme = capture(SourceLog::MME, vec![mme_parent, mme_child]);
        let links = associate(&mme);
        assert!(links.parents[1].contains(&0));
    }

    #[test]
    fn nested_nas_requires_exact_complete_bytes_and_increasing_size() {
        let parent =
            "00:00:00.002 [NAS] UL 0048 5GMM: Outer\n  0000  aa 01 02\n  NAS message container:\n  0000  01 02\n".to_owned();
        let ue = capture(SourceLog::UE, vec![nas(1, "01 02"), parent]);
        let links = associate(&ue);
        assert!(links.parents[0].contains(&1));

        let parent_bad =
            "00:00:00.002 [NAS] UL 0048 5GMM: Outer\n  0000  01 02\n  NAS message container:\n  0000  01 02\n".to_owned();
        let ue = capture(SourceLog::UE, vec![nas(1, "01 02"), parent_bad]);
        let links = associate(&ue);
        assert!(!links.parents[0].contains(&1));
    }
}
