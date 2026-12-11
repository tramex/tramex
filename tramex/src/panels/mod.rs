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
use tramex_tools::interface::layer::Layer;
use tramex_tools::interface::parser::parser_phy::PHYInfos;

/// Something to view in the demo windows
pub trait PanelView {
    /// Show the UI of the panel
    fn ui(&mut self, ui: &mut egui::Ui);
}

/// Shared `egui` memory key used by panels to request navigation to a specific
/// trace index (e.g. clicking an arrow in the HARQ panel). `FrontEnd` polls this
/// value after showing panel windows and forwards it to `Application::navigate_to`.
pub const NAVIGATE_REQUEST_ID: &str = "tramex_panel_navigate_request";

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

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;
    use tramex_tools::data::AdditionalInfos;
    use tramex_tools::interface::association::TraceRelation;
    use tramex_tools::interface::parser::parser_phy::{PHYChannelData, PHYChannelType, PHYInfos};
    use tramex_tools::interface::types::Direction;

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
            merged: None,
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
}
