//! NGAP evidence extraction, clock calibration, and reciprocal pairing.

use std::collections::HashMap;
use std::net::SocketAddr;

use tramex_tools::interface::layer::Layer;

use crate::capture::Capture;
use crate::correlate::Pairing;
use crate::radio::dominant;

/// Clock calibration statistics for one correlation direction or interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Calibration {
    /// Dominant clock residual in milliseconds.
    pub center_ms: i64,
    /// Number of samples in the dominant window.
    pub support: usize,
    /// Total number of eligible calibration candidates.
    pub candidates: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct HeaderKey {
    reverse: bool,
    id1: Option<u64>,
    id2: Option<u64>,
    name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Payload {
    Wire(Vec<u8>),
    Body(String),
}

#[derive(Debug, Clone)]
struct Evidence {
    index: usize,
    time_ms: i64,
    key: HeaderKey,
    payloads: Vec<Payload>,
}

/// Strictly decode a complete display hex dump.
///
/// Returns `Ok(None)` when the record has no display dump and `Err(())` when a present dump is malformed.
pub(crate) fn strict_wire(lines: &[String]) -> Result<Option<Vec<u8>>, ()> {
    let mut bytes = Vec::new();
    let mut started = false;
    for line in lines.iter().skip(1) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("...") {
            return Err(());
        }
        let tokens = trimmed.split_whitespace().collect::<Vec<_>>();
        let offset_token = tokens.first().copied().map(|v| v.strip_suffix(':').unwrap_or(v));
        let first_byte_is_hex = tokens
            .get(1)
            .is_some_and(|v| v.len() == 2 && v.bytes().all(|b| b.is_ascii_hexdigit()));
        let hex_offset = offset_token.is_some_and(|v| v.len() == 4 && v.bytes().all(|b| b.is_ascii_hexdigit()));
        if !hex_offset || !first_byte_is_hex {
            if hex_offset
                || first_byte_is_hex
                    && offset_token.is_some_and(|v| {
                        !v.is_empty() && (v.bytes().all(|b| b.is_ascii_hexdigit()) || v.as_bytes()[0].is_ascii_digit())
                    })
            {
                return Err(());
            }
            return if started { Ok(Some(bytes)) } else { Ok(None) };
        }
        let offset = usize::from_str_radix(offset_token.ok_or(())?, 16).map_err(|_| ())?;
        if (!started && offset != 0) || offset != bytes.len() {
            return Err(());
        }
        started = true;
        let byte_tokens: Vec<&str> = if tokens[0].ends_with(':') {
            let end = if trimmed.len() >= 56 && trimmed.as_bytes().get(5..7) == Some(b"  ") {
                56
            } else {
                trimmed.len()
            };
            let column = trimmed.get(5..end).ok_or(())?;
            column.split_whitespace().collect()
        } else {
            tokens.iter().skip(1).copied().collect()
        };
        if byte_tokens.len() > 16 || byte_tokens.is_empty() || offset + byte_tokens.len() > 0x1_0000 {
            return Err(());
        }
        for token in byte_tokens {
            if !(token.len() == 2 && token.chars().all(|c| c.is_ascii_hexdigit())) {
                return Err(());
            }
            bytes.push(u8::from_str_radix(token, 16).map_err(|_| ())?);
        }
    }
    if started { Ok(Some(bytes)) } else { Ok(None) }
}

fn dump_row(line: &str) -> bool {
    let mut tokens = line.split_whitespace();
    tokens
        .next()
        .and_then(|offset| offset.strip_suffix(':').or(Some(offset)))
        .is_some_and(|offset| !offset.is_empty() && offset.chars().all(|c| c.is_ascii_hexdigit()))
        && tokens
            .next()
            .is_some_and(|byte| byte.len() == 2 && byte.chars().all(|c| c.is_ascii_hexdigit()))
}

fn trailing_wire(trailing: &str) -> Result<Option<Vec<u8>>, ()> {
    let mut rows = Vec::new();
    for line in trailing.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if !dump_row(line.trim()) {
            return Err(());
        }
        rows.push(line.to_owned());
    }
    if rows.is_empty() {
        return Ok(None);
    }
    let mut strict_input = vec!["trailing wire".to_owned()];
    strict_input.extend(rows);
    strict_wire(&strict_input)
}

fn canonical_body(lines: &[String]) -> Option<(String, Option<Vec<u8>>)> {
    let mut body_lines = Vec::new();
    let mut in_body = false;
    for line in lines.iter().skip(1) {
        let trimmed = line.trim();
        if !in_body {
            if trimmed.starts_with("initiatingMessage:")
                || trimmed.starts_with("successfulOutcome:")
                || trimmed.starts_with("unsuccessfulOutcome:")
            {
                in_body = true;
                body_lines.push(line.as_str());
            } else if !trimmed.is_empty() && !dump_row(trimmed) {
                return None;
            }
        } else {
            body_lines.push(line.as_str());
        }
    }
    if !in_body {
        return None;
    }
    let joined = body_lines.join("\n");
    let root_open = joined
        .find(':')
        .and_then(|colon| joined[colon + 1..].chars().find(|c| !c.is_whitespace()));
    if root_open != Some('{') {
        return None;
    }

    let chars = joined.chars().collect::<Vec<_>>();
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut quote_char = '\0';
    let mut quote_token = String::new();
    let mut depth = 0i32;
    let mut saw_procedure = false;
    let mut end_index = None;
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if quoted {
            quote_token.push(ch);
            if ch == '\\' && chars.get(i + 1).is_some() {
                quote_token.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if ch == quote_char {
                if chars.get(i + 1) == Some(&quote_char) {
                    quote_token.push(chars[i + 1]);
                    i += 2;
                    continue;
                }
                quoted = false;
                tokens.push(std::mem::take(&mut quote_token));
            }
            i += 1;
            continue;
        }
        match ch {
            '.' if chars.get(i + 1) == Some(&'.') && chars.get(i + 2) == Some(&'.') => return None,
            '"' | '\'' => {
                if !current.trim().is_empty() {
                    let token = current.trim().to_owned();
                    saw_procedure |= token == "procedureCode";
                    tokens.push(token);
                    current.clear();
                }
                quoted = true;
                quote_char = ch;
                quote_token.push(ch);
            }
            '{' | '}' | ':' | ',' => {
                if !current.trim().is_empty() {
                    let token = current.trim().to_owned();
                    saw_procedure |= token == "procedureCode";
                    tokens.push(token);
                    current.clear();
                }
                tokens.push(ch.to_string());
                if ch == '{' {
                    depth += 1;
                }
                if ch == '}' {
                    depth -= 1;
                    if depth < 0 {
                        return None;
                    }
                    if depth == 0 {
                        end_index = Some(i + 1);
                        break;
                    }
                }
            }
            c if c.is_whitespace() => {
                if !current.trim().is_empty() {
                    let token = current.trim().to_owned();
                    saw_procedure |= token == "procedureCode";
                    tokens.push(token);
                    current.clear();
                }
            }
            c => current.push(c),
        }
        i += 1;
    }
    let end = end_index?;
    if quoted || depth != 0 || !saw_procedure {
        return None;
    }
    let trailing_start = joined.char_indices().nth(end).map_or(joined.len(), |(index, _)| index);
    let trailing_wire = trailing_wire(&joined[trailing_start..]).ok()?;
    (!tokens.is_empty()).then(|| (tokens.join(" "), trailing_wire))
}

fn evidence(capture: &Capture) -> Vec<Evidence> {
    let mut result = Vec::new();
    for (index, event) in capture.events.iter().enumerate() {
        if event.trace.layer != Layer::NGAP {
            continue;
        }
        let Some(lines) = event.trace.text.as_ref() else { continue };
        let Some(first) = lines.first() else { continue };
        let parts = first.split_whitespace().collect::<Vec<_>>();
        if parts.len() < 7 || parts[1] != "[NGAP]" {
            continue;
        }
        let reverse = match capture.source {
            tramex_tools::interface::types::SourceLog::ENB => parts[2] == "FROM",
            tramex_tools::interface::types::SourceLog::MME => parts[2] == "TO",
            _ => continue,
        };
        if !(parts[2] == "TO" || parts[2] == "FROM") {
            continue;
        }
        let id1 = parse_id(parts[3]);
        let id2 = parse_id(parts[4]);
        if id1.is_none() && parts[3] != "-" || id2.is_none() && parts[4] != "-" {
            continue;
        }
        if parts[5].parse::<SocketAddr>().is_err() {
            continue;
        }
        let name = parts[6..].join(" ");
        if name.trim().is_empty() {
            continue;
        }
        let mut payloads = Vec::new();
        let Ok(leading_wire) = strict_wire(lines) else { continue };
        if let Some((body, trailing_wire)) = canonical_body(lines) {
            if let (Some(leading), Some(trailing)) = (&leading_wire, &trailing_wire)
                && leading != trailing
            {
                continue;
            }
            if let Some(wire) = leading_wire.or(trailing_wire) {
                payloads.push(Payload::Wire(wire));
            }
            payloads.push(Payload::Body(body));
        } else {
            if lines.iter().skip(1).any(|line| {
                let t = line.trim();
                t.starts_with("initiatingMessage:")
                    || t.starts_with("successfulOutcome:")
                    || t.starts_with("unsuccessfulOutcome:")
            }) {
                continue;
            }
            if let Some(wire) = leading_wire {
                payloads.push(Payload::Wire(wire));
            }
        }
        if payloads.is_empty() {
            continue;
        }
        result.push(Evidence {
            index,
            time_ms: event.time_ms,
            key: HeaderKey { reverse, id1, id2, name },
            payloads,
        });
    }
    result
}

fn parse_id(token: &str) -> Option<u64> {
    if token == "-" {
        return None;
    }
    if token.len() > 10 || token.is_empty() || !token.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(token, 16).ok()
}

type BucketKey = (bool, Option<u64>, Option<u64>, String, u8, Payload);

fn bucket_key(evidence: &Evidence, payload_index: usize) -> BucketKey {
    let kind = match evidence.payloads[payload_index] {
        Payload::Wire(_) => 0,
        Payload::Body(_) => 1,
    };
    (
        evidence.key.reverse,
        evidence.key.id1,
        evidence.key.id2,
        evidence.key.name.clone(),
        kind,
        evidence.payloads[payload_index].clone(),
    )
}

fn buckets(items: &[Evidence]) -> HashMap<BucketKey, Vec<usize>> {
    let mut result = HashMap::new();
    for (position, item) in items.iter().enumerate() {
        for payload_index in 0..item.payloads.len() {
            result
                .entry(bucket_key(item, payload_index))
                .or_insert_with(Vec::new)
                .push(position);
        }
    }
    for positions in result.values_mut() {
        positions.sort_by_key(|position| items[*position].time_ms);
        positions.dedup();
    }
    result
}

fn payload_equal(a: &Evidence, b: &Evidence) -> bool {
    let awire = a
        .payloads
        .iter()
        .find_map(|p| if let Payload::Wire(v) = p { Some(v) } else { None });
    let bwire = b
        .payloads
        .iter()
        .find_map(|p| if let Payload::Wire(v) = p { Some(v) } else { None });
    if let (Some(a), Some(b)) = (awire, bwire) {
        return a == b;
    }
    let abody = a
        .payloads
        .iter()
        .find_map(|p| if let Payload::Body(v) = p { Some(v) } else { None });
    let bbody = b
        .payloads
        .iter()
        .find_map(|p| if let Payload::Body(v) = p { Some(v) } else { None });
    if let (Some(a), Some(b)) = (abody, bbody) {
        return a == b;
    }
    awire.is_some_and(|a| bwire.is_some_and(|b| a == b))
}

fn choices(
    query: &[Evidence],
    target: &[Evidence],
    buckets: &HashMap<BucketKey, Vec<usize>>,
    expected_shift: Option<i64>,
) -> Vec<crate::pairing::Choice> {
    query
        .iter()
        .map(|row| {
            let mut union = Vec::new();
            let mut dense = false;
            for payload_index in 0..row.payloads.len() {
                let key = bucket_key(row, payload_index);
                let Some(positions) = buckets.get(&key) else { continue };
                let (start, end) = if let Some(shift) = expected_shift {
                    let expected = row.time_ms + shift;
                    let start = positions.partition_point(|&i| target[i].time_ms < expected - 20);
                    let end = positions.partition_point(|&i| target[i].time_ms <= expected + 20);
                    (start, end)
                } else {
                    (0, positions.len())
                };
                if end - start > 32 {
                    dense = true;
                    break;
                }
                union.extend(positions[start..end].iter().copied());
            }
            union.sort_unstable();
            union.dedup();
            if dense || union.len() > 32 {
                return crate::pairing::Choice::Many;
            }
            union.retain(|pos| payload_equal(row, &target[*pos]));
            match union.as_slice() {
                [] => crate::pairing::Choice::None,
                [one] => crate::pairing::Choice::One(*one),
                _ => crate::pairing::Choice::Many,
            }
        })
        .collect()
}

pub(crate) fn ngap_match(
    gnb: &Capture,
    mme: &Capture,
    manual_offset: Option<i64>,
) -> Result<(Pairing, Option<Calibration>), String> {
    let left = evidence(gnb);
    let right = evidence(mme);
    let left_buckets = buckets(&left);
    let right_buckets = buckets(&right);

    let left_bootstrap = choices(&left, &right, &right_buckets, None);
    let right_bootstrap = choices(&right, &left, &left_buckets, None);
    let bootstrap = crate::pairing::resolve(&left_bootstrap, &right_bootstrap);
    let mut residuals = Vec::new();
    for (left_position, right_position) in bootstrap.left_to_right.iter().enumerate() {
        if let Some(right_position) = right_position {
            let a = &left[left_position];
            let b = &right[*right_position];
            residuals.push((a.time_ms - b.time_ms, (a.index, b.index)));
        }
    }
    let calibration = dominant(&residuals, 3);
    let center = manual_offset
        .or(calibration.map(|c| c.center_ms))
        .ok_or_else(|| "unable to calibrate MME clock automatically; retry with --mme-offset-ms".to_owned())?;

    let left_evidence_choices = choices(&left, &right, &right_buckets, Some(-center));
    let right_evidence_choices = choices(&right, &left, &left_buckets, Some(center));
    let evidence_pairing = crate::pairing::resolve(&left_evidence_choices, &right_evidence_choices);
    let mut left_full = vec![crate::pairing::Choice::None; gnb.events.len()];
    let mut right_full = vec![crate::pairing::Choice::None; mme.events.len()];
    for (left_position, right_position) in evidence_pairing.left_to_right.iter().enumerate() {
        let left_index = left[left_position].index;
        left_full[left_index] = match right_position {
            Some(right_position) => crate::pairing::Choice::One(right[*right_position].index),
            None if evidence_pairing.left_ambiguous[left_position] => crate::pairing::Choice::Many,
            None => crate::pairing::Choice::None,
        };
    }
    for (right_position, left_position) in evidence_pairing.right_to_left.iter().enumerate() {
        let right_index = right[right_position].index;
        right_full[right_index] = match left_position {
            Some(left_position) => crate::pairing::Choice::One(left[*left_position].index),
            None if evidence_pairing.right_ambiguous[right_position] => crate::pairing::Choice::Many,
            None => crate::pairing::Choice::None,
        };
    }
    let pairing = crate::pairing::resolve(&left_full, &right_full);
    Ok((pairing, calibration))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_and_body_are_strict() {
        let lines = vec![
            "00:00:00.000 [NGAP] TO 0080 003d 127.0.0.1:38412 Test message".to_owned(),
            "  0000:  01 02".to_owned(),
            "  0002:  03".to_owned(),
        ];
        assert_eq!(strict_wire(&lines), Ok(Some(vec![1, 2, 3])));
        let bad = vec![lines[0].clone(), "  0000  01 ...".to_owned()];
        assert_eq!(strict_wire(&bad), Err(()));
        let body = vec![
            lines[0].clone(),
            "  initiatingMessage: {".to_owned(),
            "    procedureCode: 1,".to_owned(),
            "    value: \"a  b\"".to_owned(),
            "  }".to_owned(),
        ];
        assert!(canonical_body(&body).unwrap().0.contains("\"a  b\""));
        let body_before_dump = vec![
            lines[0].clone(),
            "  initiatingMessage: {".to_owned(),
            "    procedureCode: 1,".to_owned(),
            "  }".to_owned(),
            "  0000:  01 02".to_owned(),
        ];
        assert_eq!(strict_wire(&body_before_dump), Ok(None));
        let (_, trailing) = canonical_body(&body_before_dump).unwrap();
        assert_eq!(trailing, Some(vec![1, 2]));
        let nested_prose = vec![
            lines[0].clone(),
            "  NAS message container:".to_owned(),
            "  0000:  01 02".to_owned(),
        ];
        assert_eq!(strict_wire(&nested_prose), Ok(None));
        let explicit_container = vec![" NAS message container:".to_owned(), "  0000:  01 02".to_owned()];
        assert_eq!(strict_wire(&explicit_container), Ok(Some(vec![1, 2])));
        let truncated = vec![lines[0].clone(), "  ...".to_owned(), "  0000:  01 02".to_owned()];
        assert_eq!(strict_wire(&truncated), Err(()));
        for malformed_tail in ["   ... data omitted", "  00002:  03", "  001g:  03", "  0003:  04"] {
            let partial = vec![
                lines[0].clone(),
                "  0000:  01 02".to_owned(),
                String::new(),
                malformed_tail.to_owned(),
            ];
            assert_eq!(strict_wire(&partial), Err(()), "{malformed_tail}");
        }
        let blank_before_valid_tail = vec![
            lines[0].clone(),
            "  0000:  01 02".to_owned(),
            String::new(),
            "  0002:  03".to_owned(),
        ];
        assert_eq!(strict_wire(&blank_before_valid_tail), Ok(Some(vec![1, 2, 3])));
        let fixed_width_ascii = vec![
            lines[0].clone(),
            "  0000:  01 02 03 04 05 06 07 08  09 0a 0b 0c 0d 0e 0f 10  61".to_owned(),
        ];
        assert_eq!(strict_wire(&fixed_width_ascii).unwrap().unwrap().len(), 16);
        let hex16 = "01 02 03 04 05 06 07 08 09 0a 0b 0c 0d 0e 0f 10";
        let fixed_with_ascii_ellipsis = vec![lines[0].clone(), format!("  0000:  {hex16}  ...")];
        assert_eq!(strict_wire(&fixed_with_ascii_ellipsis).unwrap().unwrap().len(), 16);
    }

    #[test]
    fn malformed_or_multibyte_wire_is_rejected_without_panic() {
        let lines = vec![
            "00:00:00.000 [NGAP] TO 0080 003d 127.0.0.1:38412 Test message".to_owned(),
            "  0000:  01 zz".to_owned(),
        ];
        assert_eq!(strict_wire(&lines), Err(()));
        let lines = vec![
            "00:00:00.000 [NGAP] TO 0080 003d 127.0.0.1:38412 Test message".to_owned(),
            "  0000:  éé".to_owned(),
        ];
        assert!(matches!(strict_wire(&lines), Err(()) | Ok(None)));
    }
}

#[cfg(test)]
mod correlation_tests {
    use super::*;
    use crate::capture::Capture;
    use tramex_tools::interface::types::SourceLog;

    fn time(ms: i64) -> String {
        format!("00:{:02}:{:02}.{:03}", ms / 60000, (ms / 1000) % 60, ms % 1000)
    }

    fn pdu(direction: &str, ms: i64, procedure: u8, dump: bool) -> String {
        let mut out = format!("{} [NGAP] {} 0080 003d 127.0.0.1:38412 Test message\n", time(ms), direction);
        if dump {
            out.push_str(&format!("  0000  01 02\n  0002  {procedure:02x}\n"));
        }
        out.push_str(&format!(
            "  initiatingMessage: {{\n    procedureCode: {},\n    value: \"a  b{}\"\n  }}\n",
            procedure, procedure
        ));
        out
    }

    fn capture(source: SourceLog, rows: Vec<String>) -> Capture {
        Capture::parse(source, "x.log".to_owned(), rows.concat()).unwrap()
    }

    #[test]
    fn body_with_or_without_dump_matches_and_different_wire_does_not() {
        let mut g = Vec::new();
        let mut m = Vec::new();
        for i in 0..3u8 {
            g.push(pdu("TO", 1000 + i64::from(i) * 10, i + 1, true));
            m.push(pdu("FROM", 1005 + i64::from(i) * 10, i + 1, i != 1));
        }
        let gc = capture(SourceLog::ENB, g);
        let mc = capture(SourceLog::MME, m);
        let (pairing, calibration) = ngap_match(&gc, &mc, None).unwrap();
        assert_eq!(calibration.unwrap().center_ms, -5);
        assert_eq!(pairing.left_to_right[0], Some(0));
        assert_eq!(pairing.left_to_right[1], Some(1));
        assert_eq!(pairing.left_to_right[2], Some(2));
    }

    #[test]
    fn same_direction_and_changed_body_do_not_match() {
        let g = capture(SourceLog::ENB, vec![pdu("TO", 1000, 1, false)]);
        let same = capture(SourceLog::MME, vec![pdu("TO", 1000, 1, false)]);
        let err = ngap_match(&g, &same, Some(0)).unwrap();
        assert_eq!(err.0.left_to_right[0], None);
        let changed = capture(SourceLog::MME, vec![pdu("FROM", 1000, 2, false)]);
        let err = ngap_match(&g, &changed, Some(0)).unwrap();
        assert_eq!(err.0.left_to_right[0], None);
        let changed_id = capture(SourceLog::MME, vec![pdu("FROM", 1000, 1, false).replace("0080", "0081")]);
        let err = ngap_match(&g, &changed_id, Some(0)).unwrap();
        assert_eq!(err.0.left_to_right[0], None);
    }

    fn custom(direction: &str, ms: i64, byte: u8, body: &str, truncated: bool) -> String {
        let mut out = format!(
            "{} [NGAP] {} 0080 003d 127.0.0.1:38412 Test message\n  0000  01 {byte:02x}\n",
            time(ms),
            direction
        );
        if truncated {
            out.push_str("  initiatingMessage: {\n    procedureCode: 1,\n");
        } else {
            out.push_str(&format!(
                "  initiatingMessage: {{\n    procedureCode: 1,\n    value: \"{body}\"\n  }}\n"
            ));
        }
        out
    }

    #[test]
    fn different_complete_wire_never_pairs_even_with_same_body() {
        let g = capture(SourceLog::ENB, vec![custom("TO", 1000, 2, "same", false)]);
        let m = capture(SourceLog::MME, vec![custom("FROM", 1000, 3, "same", false)]);
        let (pairing, _) = ngap_match(&g, &m, Some(0)).unwrap();
        assert_eq!(pairing.left_to_right[0], None);
    }

    #[test]
    fn truncated_body_is_not_evidence() {
        let g = capture(SourceLog::ENB, vec![custom("TO", 1000, 2, "same", true)]);
        let m = capture(SourceLog::MME, vec![custom("FROM", 1000, 2, "same", false)]);
        let err = ngap_match(&g, &m, None).unwrap_err();
        assert!(err.contains("--mme-offset-ms"));
    }

    #[test]
    fn more_than_32_repeated_keys_are_ambiguous() {
        let rows = (0..33).map(|i| custom("TO", 1000 + i, 2, "same", false)).collect::<Vec<_>>();
        let right = (0..33)
            .map(|i| custom("FROM", 1000 + i, 2, "same", false))
            .collect::<Vec<_>>();
        let g = capture(SourceLog::ENB, rows);
        let m = capture(SourceLog::MME, right);
        let (pairing, _) = ngap_match(&g, &m, Some(0)).unwrap();
        assert!(pairing.left_ambiguous[0]);
        assert!(pairing.right_ambiguous.iter().any(|v| *v));
    }
    #[test]
    fn nonreciprocal_duplicate_choices_never_pair() {
        let g = capture(
            SourceLog::ENB,
            vec![custom("TO", 1000, 2, "same", false), custom("TO", 1001, 2, "same", false)],
        );
        let m = capture(SourceLog::MME, vec![custom("FROM", 1000, 2, "same", false)]);
        let (pairing, _) = ngap_match(&g, &m, Some(0)).unwrap();
        assert_eq!(pairing.left_to_right[0], None);
        assert_eq!(pairing.left_to_right[1], None);
        assert_eq!(pairing.right_to_left[0], None);
        assert!(pairing.right_ambiguous[0]);
    }

    fn wire_only(direction: &str, ms: i64, byte: u8) -> String {
        format!(
            "{} [NGAP] {} 0080 003d 127.0.0.1:38412 Test message
  0000  01 {byte:02x}
",
            time(ms),
            direction
        )
    }

    fn body_only(direction: &str, ms: i64, body: &str) -> String {
        format!(
            "{} [NGAP] {} 0080 003d 127.0.0.1:38412 Test message
  initiatingMessage: {{
    procedureCode: 1,
    value: \"{body}\"
  }}
",
            time(ms),
            direction
        )
    }

    #[test]
    fn reciprocal_asymmetry_with_two_lefts_and_two_rights_never_pairs() {
        let g = capture(
            SourceLog::ENB,
            vec![custom("TO", 1000, 2, "same", false), body_only("TO", 1001, "same")],
        );
        let m = capture(
            SourceLog::MME,
            vec![body_only("FROM", 1000, "same"), wire_only("FROM", 1001, 2)],
        );
        let (pairing, _) = ngap_match(&g, &m, Some(0)).unwrap();
        assert!(pairing.left_to_right.iter().all(Option::is_none));
        assert!(pairing.right_to_left.iter().all(Option::is_none));
        assert!(pairing.left_ambiguous[0]);
        assert!(pairing.right_ambiguous[0]);
    }

    #[test]
    fn repeated_identical_body_with_conflicting_wire_never_pairs() {
        let g = capture(
            SourceLog::ENB,
            vec![custom("TO", 1000, 2, "same", false), custom("TO", 1010, 2, "same", false)],
        );
        let m = capture(
            SourceLog::MME,
            vec![custom("FROM", 1000, 3, "same", false), custom("FROM", 1010, 3, "same", false)],
        );
        let (pairing, _) = ngap_match(&g, &m, Some(0)).unwrap();
        assert!(pairing.left_to_right.iter().all(Option::is_none));
    }
}
