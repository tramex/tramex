//! Module: panels

pub mod bearer_status;
pub mod bst_config;
pub mod chronograph;
pub mod chronograph_mac;
pub mod gtpu_tunnel;
pub mod harq_panel;
pub mod identity;
pub mod logical_channels;
pub mod navigation_panel;
pub mod panel_message;
pub mod power_panel;
pub mod resources_blocks;
pub mod rrc_status;
pub mod trame_manager;

use eframe::egui;
use tramex_tools::data::{AdditionalInfos, Trace};
use tramex_tools::interface::interface_file::enriched::source_label;
use tramex_tools::interface::layer::Layer;
use tramex_tools::interface::parser::parser_phy::{PHYChannelType, PHYInfos};
use tramex_tools::interface::types::{Direction, SourceLog};

/// Something to view in the demo windows
pub trait PanelView {
    /// Show the UI of the panel
    fn ui(&mut self, ui: &mut egui::Ui);
}

/// Shared `egui` memory key used by panels to request navigation to a specific
/// trace index (e.g. clicking an arrow in the HARQ panel). `FrontEnd` polls this
/// value after showing panel windows and forwards it to `Application::navigate_to`.
pub const NAVIGATE_REQUEST_ID: &str = "tramex_panel_navigate_request";

/// Format a chronograph arrow using its capture observer, when available.
fn chronograph_label(observer: Option<SourceLog>, layer: &Layer, message: &str, frame_slot: Option<&str>) -> String {
    match (observer, frame_slot) {
        (Some(source), _) => format!("[{}] {layer:?} - {message}", source_label(source)),
        (None, Some(slot)) => format!("{slot} {layer:?} - {message}"),
        (None, None) => format!("{layer:?} - {message}"),
    }
}

/// Filter out indices of PHY traces from a relation index list.
/// PHY traces carry higher-layer traces but are not drawn as arrows in the chronographs.
pub(crate) fn without_phy(indices: Option<&Vec<usize>>, events: &[Trace]) -> Option<Vec<usize>> {
    indices.map(|v| {
        v.iter()
            .copied()
            .filter(|&i| events.get(i).is_none_or(|t| t.layer != Layer::PHY))
            .collect()
    })
}

/// PHY trace carrying `trace`: the first entry in `trace.relation.parent`
/// (set by `ToPhyRule`) that is a PHY trace with `PHYInfos`.
fn carrier_phy<'a>(trace: &Trace, events: &'a [Trace]) -> Option<(usize, &'a PHYInfos)> {
    trace.relation.get_parent_indices()?.iter().find_map(|&i| {
        let parent = events.get(i)?;
        if parent.layer == Layer::PHY
            && let AdditionalInfos::PHYInfos(phy) = &parent.additional_infos
        {
            return Some((i, phy));
        }
        None
    })
}

/// Return the "frame:slot" string of the PHY trace carrying `trace`, if one is
/// associated (first PHY entry in `trace.relation.parent`, set by `ToPhyRule`).
pub(crate) fn phy_frame_slot(trace: &Trace, events: &[Trace]) -> Option<String> {
    let (_, phy) = carrier_phy(trace, events)?;
    Some(format!("{}:{}", phy.frame, phy.slot))
}

/// PHY trace to focus for `event`: the event itself if it is a PHY trace,
/// otherwise the PHY carrying it (first PHY parent set by ToPhyRule).
pub(crate) fn focus_phy<'a>(event: &'a Trace, index: usize, events: &'a [Trace]) -> Option<(usize, &'a PHYInfos)> {
    if event.layer == Layer::PHY
        && let AdditionalInfos::PHYInfos(phy) = &event.additional_infos
    {
        return Some((index, phy));
    }
    carrier_phy(event, events)
}

/// Return an imported HFN when present, otherwise invoke the legacy inference callback.
pub(crate) fn plot_hfn(trace: &Trace, infer: impl FnOnce() -> u32) -> Option<u32> {
    match trace.enriched.as_deref() {
        Some(info) => info.prefix.hfn,
        None => Some(infer()),
    }
}

/// Format elapsed merged-timeline milliseconds as `+HH:MM:SS.mmm`.
pub(crate) fn elapsed_label(ms: i64) -> String {
    let seconds = ms / 1_000;
    format!(
        "+{:02}:{:02}:{:02}.{:03}",
        seconds / 3_600,
        seconds / 60 % 60,
        seconds % 60,
        ms % 1000
    )
}

/// Read a whitespace-separated `key=value` field from the original first header line.
/// Duplicated keys are rejected so the UI never presents uncertain raw evidence.
pub(crate) fn radio_observed_field<'a>(trace: &'a Trace, key: &str) -> Option<&'a str> {
    let first = trace.text.as_ref()?.first()?;
    let mut values = first
        .split_whitespace()
        .filter_map(|token| token.strip_prefix(&format!("{key}=")));
    let value = values.next()?;
    if values.next().is_some() { None } else { Some(value) }
}

/// Observer-attributed radio receiver and HARQ facts safe to display.
#[derive(Default)]
pub(crate) struct RadioFacts<'a> {
    /// UE receiver verdict for a DL PDSCH.
    pub(crate) ue_crc: Option<&'a str>,
    /// gNB receiver verdict for an UL PUSCH.
    pub(crate) gnb_crc: Option<&'a str>,
    /// Raw HARQ bits transmitted by the UE.
    pub(crate) ue_tx: Option<&'a str>,
    /// Raw HARQ bits received by the gNB.
    pub(crate) gnb_rx: Option<&'a str>,
}

impl RadioFacts<'_> {
    /// Whether both HARQ bit perspectives exist and differ.
    pub(crate) fn disagrees(&self) -> bool {
        self.ue_tx.zip(self.gnb_rx).is_some_and(|(tx, rx)| tx != rx)
    }
}

/// Extract observer-attributed radio facts without crossing receiver roles.
pub(crate) fn radio_facts(trace: &Trace) -> RadioFacts<'_> {
    let Some(info) = trace.enriched.as_deref() else {
        return RadioFacts::default();
    };
    let AdditionalInfos::PHYInfos(phy) = &trace.additional_infos else {
        return RadioFacts::default();
    };
    let source = info.prefix.source;
    let header_crc = || radio_observed_field(trace, "crc").filter(|value| !value.is_empty());
    let header_ack =
        || radio_observed_field(trace, "ack").filter(|value| !value.is_empty() && value.bytes().all(|c| c.is_ascii_digit()));
    match (phy.direction.clone(), phy.channel_type) {
        (Direction::DL, PHYChannelType::PDSCH) => match source {
            SourceLog::ENB => RadioFacts {
                ue_crc: info.prefix.ue_crc.as_deref(),
                ..RadioFacts::default()
            },
            SourceLog::UE => RadioFacts {
                ue_crc: header_crc(),
                ..RadioFacts::default()
            },
            SourceLog::MME => RadioFacts::default(),
        },
        (Direction::UL, PHYChannelType::PUSCH | PHYChannelType::PUCCH) => match source {
            SourceLog::UE => RadioFacts {
                ue_tx: header_ack(),
                ..RadioFacts::default()
            },
            SourceLog::ENB => RadioFacts {
                gnb_crc: (phy.channel_type == PHYChannelType::PUSCH).then(header_crc).flatten(),
                ue_tx: info.prefix.ue_harq_tx.as_deref(),
                gnb_rx: header_ack(),
                ..RadioFacts::default()
            },
            SourceLog::MME => RadioFacts::default(),
        },
        _ => RadioFacts::default(),
    }
}

#[cfg(test)]
pub(crate) mod enriched_test_utils {
    use tramex_tools::data::{AdditionalInfos, Trace};
    use tramex_tools::interface::association::TraceRelation;
    use tramex_tools::interface::interface_file::enriched::{EnrichedPrefix, EnrichedTrace};
    use tramex_tools::interface::layer::Layer;
    use tramex_tools::interface::parser::parser_phy::{PHYChannelData, PHYChannelType, PHYInfos, UlMeasurements};
    use tramex_tools::interface::types::{Direction, SourceLog};

    pub(crate) fn trace(layer: Layer, additional_infos: AdditionalInfos) -> Trace {
        Trace {
            timestamp: 0,
            layer,
            direction: Direction::NA,
            ue_id: Some(1),
            additional_infos,
            text: None,
            binary: None,
            relation: TraceRelation::default(),
            enriched: None,
        }
    }

    pub(crate) fn enrich(mut trace: Trace, source: SourceLog, hfn: Option<u32>) -> Trace {
        let mut prefix = EnrichedPrefix::default();
        prefix.source = source;
        prefix.id = 1;
        prefix.line = 1;
        prefix.hfn = hfn;
        trace.enriched = Some(Box::new(EnrichedTrace {
            prefix,
            feedback_indices: Vec::new(),
            raw_only: false,
        }));
        trace
    }

    pub(crate) fn phy(
        channel_type: PHYChannelType,
        direction: Direction,
        frame: u16,
        slot: u8,
        data: PHYChannelData,
    ) -> Trace {
        trace(
            Layer::PHY,
            AdditionalInfos::PHYInfos(PHYInfos {
                direction,
                channel_type,
                frame,
                slot,
                prb_start: 0,
                prb_length: 1,
                symb_start: 0,
                symb_length: 14,
                harq: Some(0),
                harq_si: false,
                channel_data: data,
            }),
        )
    }

    pub(crate) fn pusch(frame: u16, slot: u8) -> Trace {
        phy(
            PHYChannelType::PUSCH,
            Direction::UL,
            frame,
            slot,
            PHYChannelData::Pusch {
                retx: Some(0),
                rv_idx: Some(0),
                crc: Some(false),
                ack: Some("111".to_owned()),
                measurements: UlMeasurements {
                    epre: Some(-40.0),
                    ta: Some(1.0),
                    csi: Some(5),
                },
            },
        )
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;
    use tramex_tools::data::AdditionalInfos;
    use tramex_tools::interface::association::TraceRelation;
    use tramex_tools::interface::parser::parser_phy::{PHYChannelData, PHYChannelType, PHYInfos};
    use tramex_tools::interface::types::{Direction, SourceLog};

    fn trace(layer: Layer, additional_infos: AdditionalInfos) -> Trace {
        Trace {
            timestamp: 0,
            layer,
            direction: Direction::NA,
            ue_id: None,
            additional_infos,
            text: None,
            binary: None,
            relation: TraceRelation::default(),
            enriched: None,
        }
    }

    fn phy_pdsch(frame: u16, slot: u8) -> Trace {
        trace(
            Layer::PHY,
            AdditionalInfos::PHYInfos(PHYInfos {
                direction: Direction::DL,
                channel_type: PHYChannelType::PDSCH,
                frame,
                slot,
                prb_start: 0,
                prb_length: 1,
                symb_start: 0,
                symb_length: 14,
                harq: None,
                harq_si: false,
                channel_data: PHYChannelData::Pdsch {
                    retx: None,
                    rv_idx: None,
                },
            }),
        )
    }

    #[test]
    fn test_phy_frame_slot() {
        let phy = phy_pdsch(730, 1);
        let non_phy = trace(Layer::RRC, AdditionalInfos::None);

        // RRC trace whose parent is the PHY PDSCH -> Some("730:1")
        let mut rrc = trace(Layer::RRC, AdditionalInfos::None);
        rrc.relation.add_parent(1);
        let events = vec![rrc, phy];
        assert_eq!(phy_frame_slot(&events[0], &events), Some("730:1".to_string()));

        // No parent -> None
        let events = vec![trace(Layer::RRC, AdditionalInfos::None)];
        assert_eq!(phy_frame_slot(&events[0], &events), None);

        // Parent exists but is not a PHY trace -> None
        let mut rrc = trace(Layer::RRC, AdditionalInfos::None);
        rrc.relation.add_parent(1);
        let events = vec![rrc, non_phy];
        assert_eq!(phy_frame_slot(&events[0], &events), None);
    }

    #[test]
    fn test_focus_phy() {
        let phy = phy_pdsch(730, 1);

        // PHY trace focuses itself
        let events = vec![phy_pdsch(730, 1)];
        let (idx, p) = focus_phy(&events[0], 0, &events).unwrap();
        assert_eq!(idx, 0);
        assert_eq!((p.frame, p.slot), (730, 1));

        // RRC trace with a PHY parent focuses the parent
        let mut rrc = trace(Layer::RRC, AdditionalInfos::None);
        rrc.relation.add_parent(1);
        let events = vec![rrc, phy];
        let (idx, p) = focus_phy(&events[0], 0, &events).unwrap();
        assert_eq!(idx, 1);
        assert_eq!((p.frame, p.slot), (730, 1));

        // No parent -> None
        let events = vec![trace(Layer::RRC, AdditionalInfos::None)];
        assert!(focus_phy(&events[0], 0, &events).is_none());
    }

    #[test]
    fn radio_facts_are_observer_scoped() {
        use crate::panels::enriched_test_utils::{enrich, phy};
        use tramex_tools::interface::parser::parser_phy::UlMeasurements;

        let mut pucch = phy(
            PHYChannelType::PUCCH,
            Direction::UL,
            1,
            2,
            PHYChannelData::Pucch {
                format: Some(1),
                ack: Some("011".to_owned()),
                measurements: UlMeasurements::default(),
            },
        );
        pucch.text = Some(vec![
            "00:00:00.000 [PHY] UL 0001 01 479f 0.0 PUCCH: format=1 ack=011".to_owned(),
        ]);
        let pucch = enrich(pucch, SourceLog::UE, Some(0));
        let facts = radio_facts(&pucch);
        assert_eq!(facts.ue_tx, Some("011"));
        assert_eq!(facts.gnb_rx, None);
        assert_eq!(facts.gnb_crc, None);

        let mut gnb_pdsch = phy_pdsch(1, 2);
        gnb_pdsch.text = Some(vec!["00:00:00.000 [PHY] DL 0001 01 479f 0.0 PDSCH: crc=OK".to_owned()]);
        let gnb_pdsch = enrich(gnb_pdsch, SourceLog::ENB, Some(0));
        assert_eq!(radio_facts(&gnb_pdsch).ue_crc, None);

        let mut ue_pusch = enriched_test_utils::pusch(1, 2);
        ue_pusch.text = Some(vec![
            "00:00:00.000 [PHY] UL 0001 01 479f 0.0 PUSCH: crc=FAIL ack=011".to_owned(),
        ]);
        let ue_pusch = enrich(ue_pusch, SourceLog::UE, Some(0));
        let facts = radio_facts(&ue_pusch);
        assert_eq!(facts.ue_tx, Some("011"));
        assert_eq!(facts.gnb_crc, None);
    }
}
