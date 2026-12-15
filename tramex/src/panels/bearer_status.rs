//! Panel to display the radio bearer status of the BST
//!
//! Shows the signaling (SRB) and traffic (DRB) radio bearer state machines.
//! The state is tracked by the `bearers` section of the `CellState`: it only changes when an
//! RRC message configuring (or releasing) a bearer is passed, like the RRC Status panel.
use crate::event_system::{EventContext, EventSubscriber, PanelGroup};
use crate::panels::PanelView;
use crate::theme::{ArrowColors, ChannelColors, ThemeColors};
use egui::{Color32, TextFormat};
use tramex_tools::data::{AdditionalInfos, Trace};
use tramex_tools::errors::TramexError;
use tramex_tools::interface::cell_state::CellState;
use tramex_tools::interface::cell_state::bearers::{DrbState, SrbState};
use tramex_tools::interface::types::Direction;

/// Create a label with a background color
fn make_label(ui: &mut egui::Ui, label: &str, show: bool, color: Color32) {
    let mut job = egui::text::LayoutJob::default();
    let theme = ThemeColors::get(ui);
    job.append(
        label,
        0.0,
        TextFormat {
            color: if show { ChannelColors::TEXT_ON_COLOR } else { theme.text },
            background: if show { color } else { Color32::TRANSPARENT },
            ..Default::default()
        },
    );
    ui.label(job);
}

/// Create an arrow, green when active
fn make_arrow(ui: &mut egui::Ui, content: &str, active: bool, font_id: &egui::FontId) {
    let color = if active {
        ArrowColors::ACTIVE
    } else {
        ThemeColors::get(ui).text
    };
    ui.label(egui::RichText::new(content).color(color).font(font_id.clone()));
}

/// Panel to display the SRB / DRB status
pub struct BearerStatusPanel {
    /// SRB state shown in the UI - only written by `refresh_display`
    srb: SrbState,
    /// DRB state shown in the UI - only written by `refresh_display`
    drb: DrbState,
    /// Direction of the focused message, if it changes the bearers
    direction: Option<Direction>,
    /// Current focused index
    current_index: usize,
    /// Font id for arrows
    arrow_font_id: egui::FontId,
}

impl Default for BearerStatusPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl BearerStatusPanel {
    /// Create a new Bearer Status panel
    pub fn new() -> Self {
        Self {
            srb: SrbState::None,
            drb: DrbState::None,
            direction: None,
            current_index: 0,
            arrow_font_id: egui::FontId::monospace(50.0),
        }
    }

    /// Update the displayed state to reflect `target_index`
    fn refresh_display(&mut self, target_index: usize, focused_event: Option<&Trace>, cell_state: &CellState) {
        let history = &cell_state.bearers.history;
        let bearers = history.at(target_index).copied().unwrap_or_default();
        self.srb = bearers.srb;
        self.drb = bearers.drb;

        // Light up the arrow only if the focused message itself changes the bearers
        self.direction = focused_event.and_then(|e| match &e.additional_infos {
            AdditionalInfos::RRCInfos(infos) if history.changed_at(target_index) => Some(infos.direction.clone()),
            _ => None,
        });
    }

    /// Display the panel
    fn ui_layout(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            // Left column: Base station, arrows, user equipment
            ui.vertical(|ui| {
                ui.add_space(5.0);
                ui.label(egui::RichText::new("BASE STATION").size(12.0).strong());
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add_space(10.0);
                    make_arrow(ui, "⇣", matches!(self.direction, Some(Direction::DL)), &self.arrow_font_id);
                    ui.add_space(15.0);
                    make_arrow(ui, "⇡", matches!(self.direction, Some(Direction::UL)), &self.arrow_font_id);
                });
                ui.add_space(10.0);
                ui.label(egui::RichText::new("USER EQUIPMENT").size(12.0).strong());
            });

            ui.separator();

            // SRB column (signaling)
            ui.vertical(|ui| {
                ui.add_space(5.0);
                ui.label(egui::RichText::new("SRB (signaling)").size(12.0).strong());
                for (label, state) in [("SRB3", SrbState::Srb3), ("SRB2", SrbState::Srb2), ("SRB1", SrbState::Srb1)] {
                    ui.add_space(8.0);
                    make_label(ui, label, self.srb == state, ChannelColors::ORANGE);
                }
            });

            ui.separator();

            // DRB column (traffic)
            ui.vertical(|ui| {
                ui.add_space(5.0);
                ui.label(egui::RichText::new("DRB (traffic)").size(12.0).strong());
                for (label, state) in [("DRB3", DrbState::Drb3), ("DRB2", DrbState::Drb2), ("DRB1", DrbState::Drb1)] {
                    ui.add_space(8.0);
                    make_label(ui, label, self.drb == state, ChannelColors::GREEN);
                }
            });
        });
    }
}

impl EventSubscriber for BearerStatusPanel {
    fn name(&self) -> &'static str {
        "Bearer Status"
    }

    fn group(&self) -> PanelGroup {
        PanelGroup::Rrc
    }

    fn on_metadata_changed(&mut self, _metadata: &tramex_tools::interface::parse_config::FileMetadata) {}

    fn on_event_added(&mut self, _event: &Trace, index: usize, context: &EventContext) {
        if index <= self.current_index {
            // In a merged log, only gNB rows are shown as the focused message
            let focused = context.all_events.get(self.current_index).filter(|event| event.is_backbone());
            self.refresh_display(self.current_index, focused, context.cell_state);
        }
    }

    fn on_event_focused(&mut self, event: &Trace, index: usize, context: &EventContext) {
        self.current_index = index;
        self.refresh_display(index, event.is_backbone().then_some(event), context.cell_state);
    }

    fn on_events_cleared(&mut self) {
        *self = Self::new();
    }

    fn show_window(&mut self, ctx: &egui::Context, open: &mut bool) -> Result<(), TramexError> {
        egui::Window::new("Bearer Status")
            .resizable(true)
            .default_width(500.0)
            .open(open)
            .show(ctx, |ui| self.ui(ui));
        Ok(())
    }
}

impl PanelView for BearerStatusPanel {
    fn ui(&mut self, ui: &mut egui::Ui) {
        self.ui_layout(ui);
    }
}
