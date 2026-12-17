//! Module: panels

pub mod bearer_status;
pub mod bst_config;
pub mod chronograph;
pub mod chronograph_mac;
pub mod gtpu_tunnel;
pub mod harq_panel;
pub mod identity;
mod link_kind;
pub mod logical_channels;
pub mod navigation_panel;
pub mod panel_message;
pub mod power_panel;
pub mod resources_blocks;
pub mod rrc_status;
pub mod trame_manager;

use eframe::egui;
pub(crate) use link_kind::LinkKind;
use tramex_tools::data::{AdditionalInfos, Trace};
use tramex_tools::interface::layer::Layer;
use tramex_tools::interface::parser::parser_phy::PHYInfos;
use tramex_tools::interface::types::SourceLog;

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

/// Rows directly related to `event` (at `index`): for a PHY trace, the data it schedules
/// or its PDCCH, and its HARQ feedback or the PDSCHs it answers; for any other trace,
/// the PHY trace carrying it. Each comes with its link, read from `event`.
pub(crate) fn related_rows(event: &Trace, index: usize, events: &[Trace]) -> Vec<(LinkKind, usize)> {
    if event.layer != Layer::PHY {
        return focus_phy(event, index, events)
            .map(|(row, _)| (LinkKind::Carrier, row))
            .into_iter()
            .collect();
    }
    let relation = &event.relation;
    [
        (LinkKind::Schedules, &relation.schedules),
        (LinkKind::ScheduledBy, &relation.scheduled_by),
        (LinkKind::FeedbackAt, &relation.feedback_at),
        (LinkKind::FeedbackFor, &relation.feedback_for),
    ]
    .into_iter()
    .flat_map(|(kind, status)| status.get_indices().into_iter().flatten().map(move |row| (kind, *row)))
    .collect()
}

/// Node that logged `trace`: its merged-log Node, or the gNB for a row of an
/// ordinary log, which panels read as the gNB's as they always have
pub(crate) fn logged_by(trace: &Trace) -> SourceLog {
    trace.node().unwrap_or(SourceLog::ENB)
}

/// Frame numbers per hyper frame
const FRAMES_PER_HFN: u16 = 1024;

/// HFN of a focused PHY row that a panel did not place itself. The SFN repeats
/// every HFN, so a frame and slot alone do not say which one: the row's own
/// `hfn=` is used when the merger resolved it; otherwise the HFN of `nearest`,
/// the `(hfn, frame)` of the placed row nearest in log order, moved by one when
/// the SFN wrapped between the two. `None` with neither.
pub(crate) fn focus_hfn(trace: &Trace, frame: u16, nearest: Option<(u32, u16)>) -> Option<u32> {
    if let Some(hfn) = trace
        .merged
        .as_deref()
        .and_then(|merged| merged.field("hfn"))
        .and_then(|hfn| hfn.parse().ok())
    {
        return Some(hfn);
    }
    let (nearest_hfn, nearest_frame) = nearest?;
    let half = FRAMES_PER_HFN / 2;
    Some(if frame + half < nearest_frame {
        nearest_hfn + 1
    } else if nearest_frame + half < frame {
        nearest_hfn.saturating_sub(1)
    } else {
        nearest_hfn
    })
}

/// Radio position of a PHY row: hyper frame, frame, slot
pub(crate) type SfnPosition = (u32, u16, u8);

/// Gives PHY rows their hyper-frame number (HFN), the epoch of their system
/// frame number, so that panels can order and plot them across an SFN wrap.
///
/// A row of a merged log takes the `hfn=` the merger resolved for it; a row
/// without one has no known position. A row of an ordinary log is unrolled
/// from the latest row seen: a jump of more than half the frame range back
/// starts a new HFN, one forward belongs to the previous HFN.
#[derive(Debug, Default, Clone)]
pub(crate) struct HfnTracker {
    /// Furthest position seen so far
    latest: Option<SfnPosition>,
}

impl HfnTracker {
    /// HFN of the PHY row `trace`, or `None` for another row or a merged-log
    /// row whose position the merger did not resolve
    pub(crate) fn hfn(&mut self, trace: &Trace) -> Option<u32> {
        let AdditionalInfos::PHYInfos(phy) = &trace.additional_infos else {
            return None;
        };
        let (frame, slot) = (phy.frame, phy.slot);
        let hfn = match &trace.merged {
            Some(merged) => {
                let hfn = merged.field("hfn")?.parse::<u32>().ok()?;
                if self.latest.is_none_or(|latest| (hfn, frame, slot) > latest) {
                    self.latest = Some((hfn, frame, slot));
                }
                hfn
            }
            None => self.unroll(frame, slot),
        };
        Some(hfn)
    }

    /// HFN of an ordinary-log row, unrolled from the latest row seen
    fn unroll(&mut self, frame: u16, slot: u8) -> u32 {
        let Some((latest_hfn, latest_frame, latest_slot)) = self.latest else {
            self.latest = Some((0, frame, slot));
            return 0;
        };
        let half = FRAMES_PER_HFN / 2;
        if (frame, slot) > (latest_frame, latest_slot) {
            if frame - latest_frame > half {
                // Far ahead: a late row from the previous HFN
                return latest_hfn.saturating_sub(1);
            }
            self.latest = Some((latest_hfn, frame, slot));
        } else if frame < latest_frame && latest_frame - frame > half {
            // Far behind: the SFN wrapped
            self.latest = Some((latest_hfn + 1, frame, slot));
            return latest_hfn + 1;
        }
        latest_hfn
    }

    /// Furthest position seen so far, `(0, 0, 0)` before any row
    pub(crate) fn latest(&self) -> SfnPosition {
        self.latest.unwrap_or_default()
    }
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
                cell: None,
                rnti: None,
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
                    k1: None,
                    retx: None,
                    rv_idx: None,
                    crc: None,
                    measurements: Default::default(),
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

    /// The traces of a merged log made of `rows`, loaded through the file handler
    pub(crate) fn load_merged(rows: &str) -> Vec<Trace> {
        load_log(&format!(
            "# TRAMEX-MERGED 1\n# Tramex-Inputs: {{}}\n# Cell 1: NR TDD band=n78 arfcn=650000 pci=1 dl_mu=1\n{rows}"
        ))
    }

    /// The traces of the log `text`, loaded through the file handler
    pub(crate) fn load_log(text: &str) -> Vec<Trace> {
        use std::path::PathBuf;
        use tramex_tools::data::Data;
        use tramex_tools::interface::interface_file::file_handler::File;
        use tramex_tools::interface::interface_types::InterfaceTrait;
        use tramex_tools::interface::layer::Layers;
        let text = text.to_string();
        let mut file = File::new_file_content(PathBuf::from("merged.log"), text);
        let mut data = Data::default();
        while !file.full_read {
            file.get_more_data(Layers::all_debug(), &mut data).expect("merged log loads");
        }
        data.events
    }

    /// Hyper-frame numbers given to `events`, in order
    fn hfns(events: &[Trace]) -> Vec<Option<u32>> {
        let mut tracker = HfnTracker::default();
        events.iter().map(|event| tracker.hfn(event)).collect()
    }

    #[test]
    fn merged_rows_take_the_hfn_the_merger_resolved() {
        let events = load_merged(
            "GNB line=1 hfn=3 | 10:00:00.000 [PHY] DL 0001 01 4601  1023.5 PDSCH: harq=0 prb=0:2 symb=1:13\n\
             UE line=1 hfn=4 | 10:00:00.001 [PHY] DL 0001 00 4601     0.5 PDSCH: harq=1 prb=0:2 symb=1:13\n\
             GNB line=2 hfn=3 | 10:00:00.002 [PHY] UL 0001 01 4601  1023.9 PUSCH: harq=0 prb=0:2 symb=0:14\n",
        );
        assert_eq!(hfns(&events), vec![Some(3), Some(4), Some(3)]);
    }

    #[test]
    fn merged_rows_without_a_resolved_position_are_not_placed() {
        let events = load_merged(
            "GNB line=1 hfn=0 | 10:00:00.000 [PHY] DL 0001 01 4601   10.5 PDSCH: harq=0 prb=0:2 symb=1:13\n\
             UE line=1 | 10:00:00.001 [PHY] DL 0001 00 4601   10.5 PDSCH: harq=1 prb=0:2 symb=1:13\n",
        );
        assert_eq!(hfns(&events), vec![Some(0), None]);
    }

    #[test]
    fn plain_rows_are_unrolled_across_an_sfn_wrap() {
        let mut events = vec![
            phy_pdsch(1022, 0),
            phy_pdsch(1023, 19),
            phy_pdsch(0, 0),
            phy_pdsch(1023, 18),
            phy_pdsch(1, 0),
        ];
        for event in &mut events {
            event.merged = None;
        }
        assert_eq!(hfns(&events), vec![Some(0), Some(0), Some(1), Some(0), Some(1)]);
    }
}
