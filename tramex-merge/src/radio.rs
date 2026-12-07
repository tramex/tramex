//! Radio PHY observation extraction, calibration, and pairing.

use std::collections::HashMap;

use tramex_tools::data::AdditionalInfos;
use tramex_tools::interface::parser::parser_phy::PHYChannelType;
use tramex_tools::interface::types::Direction;

use crate::capture::Capture;
use crate::correlate::Pairing;
use crate::ngap::Calibration;

/// Radio link direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RadioDirection {
    /// Uplink.
    Ul,
    /// Downlink.
    Dl,
}

/// Physical channel carrying a radio allocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RadioChannel {
    /// Downlink shared channel.
    Pdsch,
    /// Uplink shared channel.
    Pusch,
    /// Downlink control channel.
    Pdcch,
    /// Uplink control channel.
    Pucch,
    /// Random access channel.
    Prach,
}

/// Extracted evidence for one PHY row.
#[derive(Debug, Clone)]
pub struct RadioObservation {
    /// Frame number.
    pub frame: u16,
    /// Slot number within the frame.
    pub slot: u8,
    /// Link direction.
    pub direction: RadioDirection,
    /// PHY channel.
    pub channel: RadioChannel,
    /// Capture-local UE identifier.
    pub local_ue: Option<u64>,
    /// Capture-local cell identifier.
    pub local_cell: Option<u64>,
    /// Unicast RNTI when present.
    pub rnti: Option<u16>,
    /// Positive PDSCH-to-feedback timing.
    pub k1: Option<u16>,
    /// Reported HARQ feedback bits.
    pub ack: Option<String>,
    /// CRC token.
    pub crc: Option<String>,
    pub(crate) detail: Option<FingerprintDetail>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum FingerprintDetail {
    Sch {
        channel: RadioChannel,
        rnti: u16,
        prb: (u16, u16),
        symb: (u8, u8),
        harq: u8,
        rv: u8,
        tb_len: u32,
    },
    Pdcch {
        rnti: u16,
        dci: String,
        cce: u16,
        al: u8,
        ss_id: u8,
    },
    Pucch {
        rnti: u16,
        format: u8,
        prb: (u16, u16),
        prb2: Option<(u16, u16)>,
        symb: (u8, u8),
        cs: Option<u8>,
        occ: Option<u8>,
    },
    Prach {
        sequence: u16,
        prb: (u16, u16),
        symb: (u8, u8),
    },
}

pub(crate) fn extract_radio(capture: &Capture, slots_per_frame: u8) -> Vec<Option<RadioObservation>> {
    capture
        .events
        .iter()
        .map(|event| {
            event
                .trace
                .text
                .as_ref()
                .and_then(|lines| parse_radio(lines, slots_per_frame, &event.trace))
        })
        .collect()
}

fn parse_radio(lines: &[String], slots_per_frame: u8, trace: &tramex_tools::data::Trace) -> Option<RadioObservation> {
    let first = lines.first()?;
    let parts = first.split_whitespace().collect::<Vec<_>>();
    if parts.len() < 8 || parts[1] != "[PHY]" {
        return None;
    }
    let direction = match parts[2] {
        "UL" => RadioDirection::Ul,
        "DL" => RadioDirection::Dl,
        _ => return None,
    };
    let local_ue = hex(parts[3]);
    let local_cell = hex(parts[4]);
    let rnti = hex(parts[5])
        .and_then(|v| u16::try_from(v).ok())
        .filter(|v| *v != 0 && *v != u16::MAX);
    let (frame_text, slot_text) = parts[6].split_once('.')?;
    let frame = frame_text.parse::<u16>().ok().filter(|v| *v < 1024)?;
    let slot = slot_text.parse::<u8>().ok().filter(|v| *v < slots_per_frame)?;
    let channel = match parts[7].strip_suffix(':')? {
        "PDSCH" => RadioChannel::Pdsch,
        "PUSCH" => RadioChannel::Pusch,
        "PDCCH" => RadioChannel::Pdcch,
        "PUCCH" => RadioChannel::Pucch,
        "PRACH" => RadioChannel::Prach,
        _ => return None,
    };
    if !decoded_position_agrees(trace, direction, channel, frame, slot) {
        return None;
    }
    let k1 = field(first, "k1").and_then(|v| v.parse::<u16>().ok()).filter(|v| *v != 0);
    let ack = field(first, "ack")
        .filter(|v| !v.is_empty() && v.chars().all(|c| matches!(c, '0' | '1')))
        .map(str::to_owned);
    let crc = field(first, "crc")
        .filter(|v| {
            !v.is_empty()
                && v.chars()
                    .all(|c| !c.is_whitespace() && !matches!(c, '|' | '=') && !c.is_control())
        })
        .map(str::to_owned);
    let detail = fingerprint(channel, rnti, first);
    Some(RadioObservation {
        frame,
        slot,
        direction,
        channel,
        local_ue,
        local_cell,
        rnti,
        k1,
        ack,
        crc,
        detail,
    })
}

fn decoded_position_agrees(
    trace: &tramex_tools::data::Trace,
    direction: RadioDirection,
    channel: RadioChannel,
    frame: u16,
    slot: u8,
) -> bool {
    let AdditionalInfos::PHYInfos(info) = &trace.additional_infos else {
        return false;
    };
    let expected_direction = if direction == RadioDirection::Ul {
        Direction::UL
    } else {
        Direction::DL
    };
    let expected_channel = match channel {
        RadioChannel::Pdsch => PHYChannelType::PDSCH,
        RadioChannel::Pusch => PHYChannelType::PUSCH,
        RadioChannel::Pdcch => PHYChannelType::PDCCH,
        RadioChannel::Pucch => PHYChannelType::PUCCH,
        RadioChannel::Prach => PHYChannelType::PRACH,
    };
    info.direction == expected_direction && info.channel_type == expected_channel && info.frame == frame && info.slot == slot
}

fn hex(token: &str) -> Option<u64> {
    if token.is_empty() || !token.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(token, 16).ok()
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let prefix = format!("{key}=");
    let mut values = line.split_whitespace().filter_map(|token| token.strip_prefix(&prefix));
    let first = values.next()?;
    if values.next().is_some() { None } else { Some(first) }
}

fn allocation(value: &str, bits: u16) -> Option<(u16, u16)> {
    let (start, len) = value.split_once(':')?;
    let start = start.parse::<u16>().ok()?;
    let len = len.parse::<u16>().ok()?;
    let limit = 1u16 << bits;
    if len == 0 || start >= limit || len > limit || start + len > limit {
        return None;
    }
    Some((start, len))
}

fn prb(value: &str) -> Option<(u16, u16)> {
    if value.contains(':') {
        allocation(value, 9)
    } else {
        value.parse::<u16>().ok().filter(|v| *v < 512).map(|start| (start, 1))
    }
}

fn symb(value: &str) -> Option<(u8, u8)> {
    let (start, len) = allocation(value, 4)?;
    if len > 14 || start + len > 14 {
        return None;
    }
    Some((u8::try_from(start).ok()?, u8::try_from(len).ok()?))
}

fn fingerprint(channel: RadioChannel, rnti: Option<u16>, line: &str) -> Option<FingerprintDetail> {
    if matches!(channel, RadioChannel::Pdsch | RadioChannel::Pusch)
        && line
            .split_whitespace()
            .any(|token| token.starts_with("CW") && token != "CW0:")
    {
        return None;
    }
    match channel {
        RadioChannel::Pdsch | RadioChannel::Pusch => Some(FingerprintDetail::Sch {
            channel,
            rnti: rnti?,
            prb: field(line, "prb").and_then(prb)?,
            symb: field(line, "symb").and_then(symb)?,
            harq: field(line, "harq")?.parse().ok()?,
            rv: field(line, "rv_idx")?.parse().ok()?,
            tb_len: field(line, "tb_len")?.parse::<u32>().ok().filter(|v| *v > 0)?,
        }),
        RadioChannel::Pdcch => Some(FingerprintDetail::Pdcch {
            rnti: rnti?,
            dci: field(line, "dci")?.to_owned(),
            cce: field(line, "cce_index")?.parse().ok()?,
            al: field(line, "al")?.parse().ok()?,
            ss_id: field(line, "ss_id")?.parse().ok()?,
        }),
        RadioChannel::Pucch => {
            let single_or_absent = |key: &str| {
                let prefix = format!("{key}=");
                let mut hits = line.split_whitespace().filter_map(|token| token.strip_prefix(&prefix));
                let first = hits.next();
                if hits.next().is_some() { None } else { Some(first) }
            };
            let optional_u8 = |key| match single_or_absent(key)? {
                None => Some(None),
                Some(value) => value.parse::<u8>().ok().map(Some),
            };
            let prb2 = match single_or_absent("prb2")? {
                None => Some(None),
                Some(value) => prb(value).map(Some),
            }?;
            Some(FingerprintDetail::Pucch {
                rnti: rnti?,
                format: field(line, "format")?.parse().ok()?,
                prb: field(line, "prb").and_then(prb)?,
                prb2,
                symb: field(line, "symb").and_then(symb)?,
                cs: optional_u8("cs")?,
                occ: optional_u8("occ")?,
            })
        }
        RadioChannel::Prach => Some(FingerprintDetail::Prach {
            sequence: field(line, "sequence_index")?.parse().ok()?,
            prb: field(line, "prb").and_then(prb)?,
            symb: field(line, "symb").and_then(symb)?,
        }),
    }
}

pub(crate) fn dominant<K: Eq + std::hash::Hash + Clone>(
    samples: &[(i64, K)],
    minimum_distinct: usize,
) -> Option<Calibration> {
    let mut sorted = samples.to_vec();
    sorted.sort_by_key(|(residual, _)| *residual);
    let mut best_len = 0usize;
    let mut best_windows: Vec<(usize, usize)> = Vec::new();
    for start in 0..sorted.len() {
        let end = sorted.partition_point(|(v, _)| *v <= sorted[start].0 + 10);
        let len = end - start;
        if len > best_len {
            best_len = len;
            best_windows.clear();
            best_windows.push((start, end));
        } else if len == best_len {
            best_windows.push((start, end));
        }
    }
    let (start, end) = *best_windows.first()?;
    let first_members = sorted[start..end].iter().collect::<Vec<_>>();
    let distinct_tie = best_windows
        .iter()
        .skip(1)
        .any(|&(a, b)| sorted[a..b].iter().collect::<Vec<_>>() != first_members);
    let window = &sorted[start..end];
    if distinct_tie || window.len() * 2 <= sorted.len() {
        return None;
    }
    let distinct = window
        .iter()
        .map(|(_, key)| key)
        .collect::<std::collections::HashSet<_>>()
        .len();
    if distinct < minimum_distinct {
        return None;
    }
    Some(Calibration {
        center_ms: window[(window.len() - 1) / 2].0,
        support: window.len(),
        candidates: sorted.len(),
    })
}

fn epoch_fit(rows: &[(i64, i64, usize)], slots_per_frame: u8) -> (Option<i64>, Vec<Option<i64>>) {
    let sps = i64::from((slots_per_frame / 10).max(1));
    let cycle = 1024 * i64::from(slots_per_frame);
    let Some(&(first_time, first_phase, _)) = rows.first() else {
        return (None, Vec::new());
    };
    let first_delta = first_time - first_phase;
    let tolerance = 20 * sps;
    let mut circulars = rows
        .iter()
        .map(|(time_scaled, phase, _)| {
            let position = time_scaled - phase;
            (position - first_delta + cycle / 2).rem_euclid(cycle) - cycle / 2
        })
        .collect::<Vec<_>>();
    circulars.sort_unstable();
    let count = circulars.len();
    let mut extended = circulars.clone();
    extended.extend(circulars.iter().map(|value| value + cycle));
    let mut best_start = 0usize;
    let mut best_len = 0usize;
    for start in 0..count {
        let end = extended
            .partition_point(|value| *value <= extended[start] + tolerance)
            .min(start + count);
        if end - start > best_len {
            best_start = start;
            best_len = end - start;
        }
    }
    let mut result = vec![None; rows.iter().map(|(_, _, index)| index + 1).max().unwrap_or(0)];
    if best_len * 2 <= rows.len() || best_len == 0 {
        return (None, result);
    }
    let median = extended[best_start + (best_len - 1) / 2];
    let median = (median + cycle / 2).rem_euclid(cycle) - cycle / 2;
    let origin = first_delta + median;
    for &(delta, phase, index) in rows {
        let position = delta - phase;
        let circular = (position - origin + cycle / 2).rem_euclid(cycle) - cycle / 2;
        if circular.abs() <= tolerance {
            let epoch = (position - origin + cycle / 2).div_euclid(cycle);
            result[index] = Some(epoch);
        }
    }
    (Some(origin), result)
}

type RadioMatch = Result<
    (
        Pairing,
        Option<Calibration>,
        Option<Calibration>,
        Vec<Option<u32>>,
        Vec<Option<u32>>,
    ),
    String,
>;

#[allow(clippy::too_many_lines)]
pub(crate) fn radio_match(
    gnb: &Capture,
    ue: &Capture,
    gnb_radio: &[Option<RadioObservation>],
    ue_radio: &[Option<RadioObservation>],
    slots_per_frame: u8,
    manual_offset: Option<i64>,
) -> RadioMatch {
    let mut samples = HashMap::<RadioDirection, Vec<(i64, (u16, u8))>>::new();
    for direction in [RadioDirection::Ul, RadioDirection::Dl] {
        let mut left = HashMap::<(u16, u8, FingerprintDetail), Vec<usize>>::new();
        let mut right = HashMap::<(u16, u8, FingerprintDetail), Vec<usize>>::new();
        for (index, item) in gnb_radio.iter().enumerate() {
            if let Some(obs) = item
                .as_ref()
                .filter(|o| o.direction == direction && matches!(&o.detail, Some(FingerprintDetail::Sch { .. })))
                && let Some(detail) = &obs.detail
            {
                left.entry((obs.frame, obs.slot, detail.clone())).or_default().push(index);
            }
        }
        for (index, item) in ue_radio.iter().enumerate() {
            if let Some(obs) = item
                .as_ref()
                .filter(|o| o.direction == direction && matches!(&o.detail, Some(FingerprintDetail::Sch { .. })))
                && let Some(detail) = &obs.detail
            {
                right.entry((obs.frame, obs.slot, detail.clone())).or_default().push(index);
            }
        }
        for (key, li) in &left {
            if li.len() == 1
                && let Some(ri) = right.get(key).filter(|v| v.len() == 1)
            {
                samples
                    .entry(direction)
                    .or_default()
                    .push((gnb.events[li[0]].time_ms - ue.events[ri[0]].time_ms, (key.0, key.1)));
            }
        }
    }
    let ul = dominant(samples.get(&RadioDirection::Ul).map_or(&[], Vec::as_slice), 3);
    let dl = dominant(samples.get(&RadioDirection::Dl).map_or(&[], Vec::as_slice), 3);
    let display = if let Some(manual) = manual_offset {
        manual
    } else {
        match (ul, dl) {
            (Some(a), Some(b)) => (a.center_ms + b.center_ms) / 2,
            (Some(a), None) => a.center_ms,
            (None, Some(b)) => b.center_ms,
            (None, None) => return Err("unable to calibrate UE clock automatically; retry with --ue-offset-ms".to_owned()),
        }
    };
    let directional = |direction: RadioDirection| {
        let calibration = if direction == RadioDirection::Ul { ul } else { dl };
        calibration
            .filter(|c| manual_offset.is_none_or(|m| (c.center_ms - m).abs() <= 10))
            .map_or(display, |c| c.center_ms)
    };
    let pairing_center = |direction: RadioDirection| {
        let calibration = if direction == RadioDirection::Ul { ul } else { dl };
        match (calibration, manual_offset) {
            (Some(c), Some(m)) if (c.center_ms - m).abs() <= 10 => Some(c.center_ms),
            (Some(_), Some(m)) => Some(m),
            (Some(c), None) => Some(c.center_ms),
            (None, Some(m)) => Some(m),
            (None, None) => None,
        }
    };

    let sps = i64::from((slots_per_frame / 10).max(1));
    let all_gnb_rows = gnb_radio
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            item.as_ref().map(|obs| {
                (
                    gnb.events[index].time_ms * sps,
                    i64::from(obs.frame) * i64::from(slots_per_frame) + i64::from(obs.slot),
                    index,
                )
            })
        })
        .collect::<Vec<_>>();
    let mut fit_rows = all_gnb_rows.clone();
    fit_rows.retain(|(_, _, index)| gnb_radio[*index].as_ref().is_some_and(|obs| obs.detail.is_some()));
    if fit_rows.iter().any(|(_, _, index)| {
        gnb_radio[*index]
            .as_ref()
            .is_some_and(|obs| matches!(&obs.detail, Some(FingerprintDetail::Sch { .. })))
    }) {
        fit_rows.retain(|(_, _, index)| {
            gnb_radio[*index]
                .as_ref()
                .is_some_and(|obs| matches!(&obs.detail, Some(FingerprintDetail::Sch { .. })))
        });
    }
    fit_rows.sort_unstable();
    let origin = if fit_rows.is_empty() {
        None
    } else {
        epoch_fit(&fit_rows, slots_per_frame).0
    };
    let mut gnb_hfn_unnormalized = origin.map_or_else(Vec::new, |origin| {
        epoch_fit_at_origin(&all_gnb_rows, slots_per_frame, origin).1
    });
    let mut full_gnb_hfn_raw = vec![None; gnb.events.len()];
    for (index, value) in gnb_hfn_unnormalized.drain(..).enumerate() {
        if index < full_gnb_hfn_raw.len() {
            full_gnb_hfn_raw[index] = value;
        }
    }

    let mut ue_rows = Vec::new();
    for (index, item) in ue_radio.iter().enumerate() {
        if let Some(obs) = item {
            ue_rows.push((
                (ue.events[index].time_ms + directional(obs.direction)) * sps,
                i64::from(obs.frame) * i64::from(slots_per_frame) + i64::from(obs.slot),
                index,
            ));
        }
    }
    let mut ue_hfn_unnormalized =
        origin.map_or_else(Vec::new, |origin| epoch_fit_at_origin(&ue_rows, slots_per_frame, origin).1);
    let mut ue_hfn_raw = vec![None; ue.events.len()];
    for (index, value) in ue_hfn_unnormalized.drain(..).enumerate() {
        if index < ue_hfn_raw.len() {
            ue_hfn_raw[index] = value;
        }
    }
    let minimum = full_gnb_hfn_raw
        .iter()
        .chain(&ue_hfn_raw)
        .flatten()
        .min()
        .copied()
        .unwrap_or(0);
    let normalize = |value: Option<i64>| {
        value
            .and_then(|epoch| epoch.checked_sub(minimum))
            .and_then(|epoch| u32::try_from(epoch).ok())
            .filter(|epoch| *epoch < u32::MAX / (1024 * 20))
    };
    let mut full_gnb_hfn = vec![None; gnb.events.len()];
    for (index, value) in full_gnb_hfn_raw.iter().copied().enumerate() {
        full_gnb_hfn[index] = normalize(value);
    }
    let mut ue_hfn = vec![None; ue.events.len()];
    for (index, value) in ue_hfn_raw.iter().copied().enumerate() {
        ue_hfn[index] = normalize(value);
    }

    let absolute = |hfn: u32, frame: u16, slot: u8| {
        (i64::from(hfn) * 1024 + i64::from(frame)) * i64::from(slots_per_frame) + i64::from(slot)
    };
    let mut right_corrected: HashMap<(i64, RadioDirection, FingerprintDetail), Vec<usize>> = HashMap::new();
    let mut left_raw: HashMap<(i64, RadioDirection, FingerprintDetail), Vec<usize>> = HashMap::new();
    for (ri, right) in ue_radio.iter().enumerate() {
        let Some(right) = right else { continue };
        let Some(hfn) = ue_hfn[ri] else { continue };
        let Some(detail) = &right.detail else { continue };
        let key = (absolute(hfn, right.frame, right.slot), right.direction, detail.clone());
        right_corrected.entry(key.clone()).or_default().push(ri);
    }
    for positions in right_corrected.values_mut() {
        positions.sort_by_key(|ri| ue.events[*ri].time_ms + directional(ue_radio[*ri].as_ref().unwrap().direction));
    }
    for (li, left) in gnb_radio.iter().enumerate() {
        let Some(left) = left else { continue };
        let Some(hfn) = full_gnb_hfn[li] else { continue };
        let Some(detail) = &left.detail else { continue };
        left_raw
            .entry((absolute(hfn, left.frame, left.slot), left.direction, detail.clone()))
            .or_default()
            .push(li);
    }
    for positions in left_raw.values_mut() {
        positions.sort_by_key(|li| gnb.events[*li].time_ms);
    }

    let mut left_sparse = vec![crate::pairing::Choice::None; gnb.events.len()];
    let mut right_sparse = vec![crate::pairing::Choice::None; ue.events.len()];
    for (li, left) in gnb_radio.iter().enumerate() {
        let Some(left) = left else { continue };
        let Some(hfn) = full_gnb_hfn[li] else { continue };
        let Some(detail) = &left.detail else { continue };
        let Some(center) = pairing_center(left.direction) else {
            continue;
        };
        let key = (absolute(hfn, left.frame, left.slot), left.direction, detail.clone());
        let Some(positions) = right_corrected.get(&key) else {
            continue;
        };
        let expected = gnb.events[li].time_ms;
        let corrected = |ri: usize| ue.events[ri].time_ms + center;
        let start = positions.partition_point(|ri| corrected(*ri) < expected - 10);
        let end = positions.partition_point(|ri| corrected(*ri) <= expected + 10);
        left_sparse[li] = match &positions[start..end] {
            [] => crate::pairing::Choice::None,
            [one] => crate::pairing::Choice::One(*one),
            _ => crate::pairing::Choice::Many,
        };
    }
    for (ri, right) in ue_radio.iter().enumerate() {
        let Some(right) = right else { continue };
        let Some(hfn) = ue_hfn[ri] else { continue };
        let Some(detail) = &right.detail else { continue };
        let Some(center) = pairing_center(right.direction) else {
            continue;
        };
        let key = (absolute(hfn, right.frame, right.slot), right.direction, detail.clone());
        let Some(positions) = left_raw.get(&key) else { continue };
        let expected = ue.events[ri].time_ms + center;
        let start = positions.partition_point(|li| gnb.events[*li].time_ms < expected - 10);
        let end = positions.partition_point(|li| gnb.events[*li].time_ms <= expected + 10);
        right_sparse[ri] = match &positions[start..end] {
            [] => crate::pairing::Choice::None,
            [one] => crate::pairing::Choice::One(*one),
            _ => crate::pairing::Choice::Many,
        };
    }
    let pairing = crate::pairing::resolve(&left_sparse, &right_sparse);
    Ok((pairing, ul, dl, ue_hfn, full_gnb_hfn))
}

fn epoch_fit_at_origin(rows: &[(i64, i64, usize)], slots_per_frame: u8, origin: i64) -> (i64, Vec<Option<i64>>) {
    let sps = i64::from((slots_per_frame / 10).max(1));
    let cycle = 1024 * i64::from(slots_per_frame);
    let mut result = vec![None; rows.iter().map(|(_, _, index)| index + 1).max().unwrap_or(0)];
    for &(time_scaled, phase, index) in rows {
        let position = time_scaled - phase;
        let circular = (position - origin + cycle / 2).rem_euclid(cycle) - cycle / 2;
        if circular.abs() <= 20 * sps {
            let epoch = (position - origin + cycle / 2).div_euclid(cycle);
            result[index] = Some(epoch);
        }
    }
    (origin, result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tramex_tools::interface::types::SourceLog;

    fn time(ms: i64) -> String {
        format!("00:{:02}:{:02}.{:03}", ms / 60000, (ms / 1000) % 60, ms % 1000)
    }

    #[allow(clippy::too_many_arguments)]
    fn phy(
        direction: &str,
        ue: &str,
        cell: &str,
        frame: u16,
        slot: u8,
        channel: &str,
        ms: i64,
        prb: u16,
        tb: u32,
    ) -> String {
        format!(
            "{} [PHY] {} {} {} 479f {:>5}.{} {}: harq=0 prb={} symb=0:14 k1=2 CW0: tb_len={} mod=2 rv_idx=0 crc=OK ack=1\n",
            time(ms),
            direction,
            ue,
            cell,
            frame,
            slot,
            channel,
            prb,
            tb
        )
    }

    fn capture(source: SourceLog, _ueid: &str, _cell: &str, rows: Vec<String>) -> Capture {
        let text = format!(
            "# Cell 0x01: nr_arfcn=632628 pci=500 mode=TDD n_rb_dl=51 n_rb_ul=51 dl_mu=1 ul_mu=1\n{}",
            rows.concat()
        );
        Capture::parse(source, "x.log".to_owned(), text).unwrap()
    }

    fn uehfn_debug(v: &[Option<u32>]) -> Vec<u32> {
        v.iter().flatten().copied().collect()
    }

    fn pair() -> (Capture, Capture, Vec<Option<RadioObservation>>, Vec<Option<RadioObservation>>) {
        let mut g = Vec::new();
        let mut u = Vec::new();
        for i in 0..3u16 {
            let frame = i + 1;
            let base = 1000 + i64::from(i) * 10;
            g.push(phy("UL", "0001", "00", frame, 0, "PUSCH", base, 3, 100 + u32::from(i)));
            u.push(phy("UL", "019f", "01", frame, 0, "PUSCH", base + 4, 3, 100 + u32::from(i)));
            g.push(phy("DL", "0001", "00", frame, 10, "PDSCH", base + 5, 8, 200 + u32::from(i)));
            u.push(phy("DL", "019f", "01", frame, 10, "PDSCH", base + 2, 8, 200 + u32::from(i)));
        }
        let gc = capture(SourceLog::ENB, "0001", "00", g);
        let uc = capture(SourceLog::UE, "019f", "01", u);
        let gr = extract_radio(&gc, 20);
        let ur = extract_radio(&uc, 20);
        (gc, uc, gr, ur)
    }

    #[test]
    fn extraction_pairs_across_different_local_ids_and_directional_residuals() {
        let (g, u, gr, ur) = pair();
        assert!(gr.iter().all(Option::is_some), "gnb rows failed to decode as radio evidence");
        assert!(ur.iter().all(Option::is_some), "ue rows failed to decode as radio evidence");
        let (pairing, ul, dl, uhfn, ghfn) = radio_match(&g, &u, &gr, &ur, 20, None).unwrap();
        assert_eq!(ul.unwrap().center_ms, -4);
        assert_eq!(dl.unwrap().center_ms, 3);
        assert_eq!(pairing.left_to_right.iter().filter(|v| v.is_some()).count(), 6);
        assert_eq!(ghfn.iter().flatten().copied().collect::<Vec<_>>(), vec![0, 0, 0, 0, 0, 0]);
        assert_eq!(uehfn_debug(&uhfn), vec![0, 0, 0, 0, 0, 0]);
    }

    fn capture_mu0(source: SourceLog, rows: Vec<String>) -> Capture {
        let text = format!(
            "# Cell 0x01: nr_arfcn=632628 pci=500 mode=TDD n_rb_dl=51 n_rb_ul=51 dl_mu=0 ul_mu=0\n{}",
            rows.concat()
        );
        Capture::parse(source, "x.log".to_owned(), text).unwrap()
    }

    fn phy_mu0(ue: &str, frame: u16, slot: u8, ms: i64, tb: u32) -> String {
        format!(
            "{} [PHY] UL {} 00 479f {:>4}.{} PUSCH: harq=0 prb=3 symb=0:14 CW0: tb_len={} mod=2 rv_idx=0 crc=OK ack=1\n",
            time(ms),
            ue,
            frame,
            slot,
            tb
        )
    }

    #[test]
    fn manual_offset_resolves_hfn_across_frame_wrap() {
        let rows = vec![
            phy_mu0("0001", 1023, 8, 1000, 1),
            phy_mu0("0001", 1023, 9, 1001, 2),
            phy_mu0("0001", 0, 0, 1002, 3),
            phy_mu0("0001", 0, 1, 1003, 4),
        ];
        let ue_rows = rows.iter().map(|row| row.replace("0001", "019f")).collect::<Vec<_>>();
        let g = capture_mu0(SourceLog::ENB, rows);
        let u = capture_mu0(SourceLog::UE, ue_rows);
        let gr = extract_radio(&g, 10);
        let ur = extract_radio(&u, 10);
        let (pairing, _, _, uhfn, ghfn) = radio_match(&g, &u, &gr, &ur, 10, Some(0)).unwrap();
        assert_eq!(ghfn.iter().map(|v| v.unwrap()).collect::<Vec<_>>(), vec![0, 0, 1, 1]);
        assert_eq!(uhfn.iter().map(|v| v.unwrap()).collect::<Vec<_>>(), vec![0, 0, 1, 1]);
        assert_eq!(pairing.left_to_right.iter().filter(|v| v.is_some()).count(), 4);
    }

    #[test]
    fn duplicate_signature_marks_both_sides_ambiguous() {
        let one = phy_mu0("0001", 1, 0, 1000, 1);
        let g = capture_mu0(SourceLog::ENB, vec![one]);
        let u = capture_mu0(
            SourceLog::UE,
            vec![phy_mu0("019f", 1, 0, 1000, 1), phy_mu0("019f", 1, 0, 1001, 1)],
        );
        let gr = extract_radio(&g, 10);
        let ur = extract_radio(&u, 10);
        let (pairing, _, _, _, _) = radio_match(&g, &u, &gr, &ur, 10, Some(0)).unwrap();
        assert!(pairing.left_ambiguous[0]);
        assert!(pairing.right_ambiguous.iter().all(|v| *v));
    }

    #[test]
    fn repeated_sfn_after_cycle_is_a_distinct_epoch() {
        let g = capture_mu0(
            SourceLog::ENB,
            vec![phy_mu0("0001", 1, 0, 1000, 1), phy_mu0("0001", 1, 0, 11240, 1)],
        );
        let u = capture_mu0(
            SourceLog::UE,
            vec![phy_mu0("019f", 1, 0, 1000, 1), phy_mu0("019f", 1, 0, 11240, 1)],
        );
        let gr = extract_radio(&g, 10);
        let ur = extract_radio(&u, 10);
        let (pairing, _, _, uhfn, ghfn) = radio_match(&g, &u, &gr, &ur, 10, Some(0)).unwrap();
        assert_eq!(ghfn.iter().map(|v| v.unwrap()).collect::<Vec<_>>(), vec![0, 1]);
        assert_eq!(uhfn.iter().map(|v| v.unwrap()).collect::<Vec<_>>(), vec![0, 1]);
        assert_eq!(pairing.left_to_right, vec![Some(0), Some(1)]);
    }

    #[test]
    fn inverted_raw_direction_order_still_pairs_by_sorted_slots() {
        let (g, mut u, gr, mut ur) = pair();
        u.events.reverse();
        ur.reverse();
        let (pairing, _, _, _, _) = radio_match(&g, &u, &gr, &ur, 20, None).unwrap();
        assert_eq!(pairing.left_to_right.iter().filter(|v| v.is_some()).count(), 6);
    }

    #[test]
    fn allocation_difference_prevents_pairing() {
        let (mut g, u, mut gr, ur) = pair();
        let line = phy("UL", "0001", "00", 1, 0, "PUSCH", 1000, 4, 100);
        let text = line.clone();
        let single = Capture::parse(
            SourceLog::ENB,
            "one.log".to_owned(),
            format!("# Cell 0x01: nr_arfcn=632628 pci=500 mode=TDD n_rb_dl=51 n_rb_ul=51 dl_mu=1 ul_mu=1\n{text}"),
        )
        .unwrap();
        let parsed = extract_radio(&single, 20)[0].clone().unwrap();
        gr[0] = Some(parsed);
        g.events[0].time_ms = 1000;
        let (pairing, _, _, _, _) = radio_match(&g, &u, &gr, &ur, 20, None).unwrap();
        assert_eq!(pairing.left_to_right[0], None);
    }

    #[test]
    fn outside_gate_duplicate_does_not_poison_unique_pair_but_inside_duplicate_does() {
        let g = capture_mu0(SourceLog::ENB, vec![phy_mu0("0001", 1, 0, 1000, 1)]);
        let u = capture_mu0(
            SourceLog::UE,
            vec![phy_mu0("019f", 1, 0, 1000, 1), phy_mu0("019f", 1, 0, 1030, 1)],
        );
        let gr = extract_radio(&g, 10);
        let ur = extract_radio(&u, 10);
        let (pairing, _, _, _, _) = radio_match(&g, &u, &gr, &ur, 10, Some(0)).unwrap();
        assert_eq!(pairing.left_to_right[0], Some(0));

        let g = capture_mu0(
            SourceLog::ENB,
            vec![phy_mu0("0001", 1, 0, 1000, 1), phy_mu0("0001", 1, 0, 1001, 1)],
        );
        let u = capture_mu0(SourceLog::UE, vec![phy_mu0("019f", 1, 0, 1000, 1)]);
        let gr = extract_radio(&g, 10);
        let ur = extract_radio(&u, 10);
        let (pairing, _, _, _, _) = radio_match(&g, &u, &gr, &ur, 10, Some(0)).unwrap();
        assert_eq!(pairing.left_to_right.iter().filter(|v| v.is_some()).count(), 0);
        assert!(pairing.right_ambiguous[0]);
    }

    #[test]
    fn control_and_incomplete_positioned_rows_receive_projected_hfn() {
        let mut rows = Vec::new();
        let mut ue_rows = Vec::new();
        for i in 0..3u16 {
            rows.push(phy_mu0("0001", i + 1, 0, 1000 + i64::from(i), 1 + u32::from(i)));
            ue_rows.push(phy_mu0("019f", i + 1, 0, 1000 + i64::from(i), 1 + u32::from(i)));
        }
        rows.push(
            "00:00:01.003 [PHY] DL 0001 00 479f    4.0 PDCCH: rnti=479f dci=1_1 cce_index=0 al=1 ss_id=0
"
            .to_owned(),
        );
        rows.push(
            "00:00:01.004 [PHY] UL 0001 00 479f    4.1 PUSCH: harq=0 prb=3 symb=0:14 CW0: mod=2 rv_idx=0 crc=OK
"
            .to_owned(),
        );
        let g = capture_mu0(SourceLog::ENB, rows);
        let u = capture_mu0(SourceLog::UE, ue_rows);
        let gr = extract_radio(&g, 10);
        let ur = extract_radio(&u, 10);
        assert!(gr[3].as_ref().is_some_and(|obs| obs.detail.is_some()));
        assert!(gr[4].as_ref().is_some_and(|obs| obs.detail.is_none()));
        let (_, _, _, _, ghfn) = radio_match(&g, &u, &gr, &ur, 10, Some(0)).unwrap();
        assert!(ghfn[3].is_some());
        assert!(ghfn[4].is_some());
    }

    #[test]
    fn manual_alignment_without_keyed_anchor_is_nonfatal_but_cannot_pair() {
        let row = "00:00:01.000 [PHY] UL 0001 00 479f    1.0 PUSCH: harq=0 prb=3 symb=0:14 CW0: mod=2 rv_idx=0 crc=OK
";
        let g = capture_mu0(SourceLog::ENB, vec![row.to_owned()]);
        let u = capture_mu0(SourceLog::UE, vec![row.replace("0001", "019f")]);
        let gr = extract_radio(&g, 10);
        let ur = extract_radio(&u, 10);
        let (pairing, _, _, uhfn, ghfn) = radio_match(&g, &u, &gr, &ur, 10, Some(0)).unwrap();
        assert_eq!(ghfn, vec![None]);
        assert_eq!(uhfn, vec![None]);
        assert_eq!(pairing.left_to_right, vec![None]);
    }

    #[test]
    fn three_allocations_at_fewer_than_three_grid_positions_do_not_calibrate() {
        let samples = vec![(0, (1u16, 0u8)), (1, (1, 0)), (2, (1, 1))];
        assert!(dominant(&samples, 3).is_none());
    }

    #[test]
    fn duplicate_or_invalid_optional_pucch_fields_do_not_become_absent() {
        let line = "00:00:00.000 [PHY] UL 0001 00 479f 1.0 PUCCH: rnti=479f format=1 prb=3 symb=0:14";
        assert!(fingerprint(RadioChannel::Pucch, Some(0x479f), line).is_some());
        assert!(fingerprint(RadioChannel::Pucch, Some(0x479f), &format!("{line} cs=1")).is_some());
        assert!(fingerprint(RadioChannel::Pucch, Some(0x479f), &format!("{line} cs=1 cs=1")).is_none());
        assert!(fingerprint(RadioChannel::Pucch, Some(0x479f), &format!("{line} occ=x")).is_none());
    }
}
