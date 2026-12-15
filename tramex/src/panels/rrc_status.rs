//! Panel to display the RRC status
//!
//! The connection state is tracked by the `rrc` section of the `CellState`; this panel only
//! displays the state in force at the focused event.
use crate::event_system::{EventContext, EventSubscriber, PanelGroup};
use crate::panels::PanelView;
use crate::theme::{ArrowColors, ChannelColors, ThemeColors};
use egui::{Color32, TextFormat};
use tramex_tools::data::{AdditionalInfos, Trace};
use tramex_tools::errors::TramexError;
use tramex_tools::interface::cell_state::CellState;
use tramex_tools::interface::cell_state::rrc::RrcState;
use tramex_tools::interface::parse_config::Technology;
use tramex_tools::interface::types::Direction;

/// Create a label with a background color (using Color32 directly)
fn make_label(ui: &mut egui::Ui, label: &str, show: bool, color: Color32) -> egui::Response {
    use egui::text::LayoutJob;
    let mut job = LayoutJob::default();
    let theme = ThemeColors::get(ui);

    // Use theme-aware text color - dark text on colored backgrounds for readability
    let text_color = if show { ChannelColors::TEXT_ON_COLOR } else { theme.text };

    let background = if show { color } else { Color32::TRANSPARENT };

    job.append(
        label,
        0.0,
        TextFormat {
            color: text_color,
            background,
            ..Default::default()
        },
    );
    ui.label(job)
}

/// Make a label with hover effect
fn make_label_hover(ui: &mut egui::Ui, label: &str, show: bool, color: Color32) {
    make_label(ui, label, show, color);
}

/// Arrow direction
#[derive(Debug)]
enum ArrowDirection {
    /// Up arrow
    Up,

    /// Down arrow
    Down,
}

/// Arrow color
#[derive(Debug, Clone)]
enum ArrowColor {
    /// Green arrow
    Green,

    /// Black arrow
    Black,
}

/// Create an arrow
fn make_arrow(ui: &mut egui::Ui, direction: ArrowDirection, color: ArrowColor, font_id: &egui::FontId) {
    // ↑↓
    // ⇑⇓
    // ⇡⇣ chosen
    // ⮉⮋
    // ⬆⬇
    // ⇧⇩
    let content = match direction {
        ArrowDirection::Down => "⇣",
        ArrowDirection::Up => "⇡",
    };
    let theme = ThemeColors::get(ui);
    let current_color = match color {
        ArrowColor::Green => ArrowColors::ACTIVE,
        ArrowColor::Black => theme.text,
    };

    ui.label(egui::RichText::new(content).color(current_color).font(font_id.clone()));
}

/// Panel to display the RRC status
pub struct RRCStatusPanel {
    /// Direction - display field, only ever written by `refresh_display`
    direction: Option<Direction>,

    /// Current index
    current_index: usize,

    /// Font id for arrows
    arrow_font_id: egui::FontId,

    /// RRC state currently shown in the UI: the state in force at `current_index`,
    /// only written by `refresh_display`
    rrc_state: RrcState,

    /// Current technology
    technology: Technology,
}

impl Default for RRCStatusPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl RRCStatusPanel {
    /// Create a new instance of the LinkPanel
    pub fn new() -> Self {
        Self {
            arrow_font_id: egui::FontId::monospace(50.0),
            direction: None,
            current_index: 0,
            rrc_state: RrcState::Idle,
            technology: Technology::Unknown,
        }
    }

    /// Update the fields shown in the UI so they reflect the state at `target_index`.
    ///
    /// This is the *only* function that writes `rrc_state`/`direction`. It's called both when new
    /// events are appended (`on_event_added`) and when the user navigates (`on_event_focused`), so
    /// the display can never silently jump ahead of `current_index`.
    fn refresh_display(&mut self, target_index: usize, focused_event: Option<&Trace>, cell_state: &CellState) {
        self.rrc_state = cell_state
            .rrc
            .history
            .at(target_index)
            .map_or(RrcState::Idle, |status| status.state);

        // Only show the direction arrow if the focused event is itself a pertinent RRC
        // message (e.g. broadcast messages like SIB1/SIB2 shouldn't light up an arrow).
        self.direction = match focused_event.map(|e| &e.additional_infos) {
            Some(AdditionalInfos::RRCInfos(infos)) => {
                cell_state.rrc.is_pertinent(&infos.canal_msg).then(|| infos.direction.clone())
            }
            _ => None,
        };
    }

    /// Display the new UI layout
    fn ui_new_layout(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            // Left column: Base station, arrows, user equipment
            ui.vertical(|ui| {
                ui.add_space(5.0);
                ui.label(egui::RichText::new("BASE STATION").size(12.0).strong());
                ui.add_space(10.0);

                // Arrows
                ui.horizontal(|ui| {
                    ui.add_space(10.0);
                    // Down arrow (DL: Base Station -> UE)
                    let dl_color = if matches!(self.direction, Some(Direction::DL)) {
                        ArrowColor::Green
                    } else {
                        ArrowColor::Black
                    };
                    make_arrow(ui, ArrowDirection::Down, dl_color, &self.arrow_font_id);

                    ui.add_space(15.0);

                    // Up arrow (UL: UE -> Base Station)
                    let ul_color = if matches!(self.direction, Some(Direction::UL)) {
                        ArrowColor::Green
                    } else {
                        ArrowColor::Black
                    };
                    make_arrow(ui, ArrowDirection::Up, ul_color, &self.arrow_font_id);
                });

                ui.add_space(10.0);
                ui.label(egui::RichText::new("USER EQUIPMENT").size(12.0).strong());
            });

            ui.separator();

            // Right column: RRC states
            ui.vertical(|ui| {
                ui.add_space(5.0);

                // CONNECTED state
                let connected_active = self.rrc_state == RrcState::Connected;
                make_label_hover(ui, "CONNECTED", connected_active, ChannelColors::GREEN);

                ui.add_space(8.0);

                // IDLE state
                let idle_active = self.rrc_state == RrcState::Idle;
                make_label_hover(ui, "IDLE", idle_active, ChannelColors::RED);

                // INACTIVE state (only for NR)
                if self.technology == Technology::NR {
                    ui.add_space(8.0);
                    let inactive_active = self.rrc_state == RrcState::Inactive;
                    make_label_hover(ui, "INACTIVE", inactive_active, ChannelColors::GREEN);
                }
            });
        });
    }
}

// EventSubscriber implementation for new event system
impl EventSubscriber for RRCStatusPanel {
    fn name(&self) -> &'static str {
        "RRC Status"
    }

    fn group(&self) -> PanelGroup {
        PanelGroup::Rrc
    }

    fn on_metadata_changed(&mut self, metadata: &tramex_tools::interface::parse_config::FileMetadata) {
        // Update technology from context metadata
        if self.technology != metadata.technology {
            self.technology = metadata.technology;
            log::info!("RRC Status: Updated technology from context to {:?}", self.technology);
        }
    }

    fn on_event_added(&mut self, _event: &Trace, index: usize, context: &EventContext) {
        // Keep the displayed state in sync with whatever event is currently focused.
        // Only bother refreshing while the newly added event could actually affect what's shown
        // at `current_index` (i.e. it's at or before it).
        if index <= self.current_index {
            // In a merged log, only gNB rows are shown as the focused message
            let focused = context.all_events.get(self.current_index).filter(|event| event.is_backbone());
            self.refresh_display(self.current_index, focused, context.cell_state);
        }
    }

    fn on_event_focused(&mut self, event: &Trace, index: usize, context: &EventContext) {
        // When user navigates, restore state at that point in time
        self.current_index = index;
        self.refresh_display(index, event.is_backbone().then_some(event), context.cell_state);
    }

    fn on_events_cleared(&mut self) {
        log::debug!("RRC Status: Clearing display state");
        self.direction = None;
        self.current_index = 0;
        self.rrc_state = RrcState::Idle;
        self.technology = Technology::Unknown;
    }

    fn show_window(&mut self, ctx: &egui::Context, open: &mut bool) -> Result<(), TramexError> {
        egui::Window::new("RRC Status")
            .resizable(true)
            .default_width(600.0)
            .default_height(400.0)
            .open(open)
            .show(ctx, |ui| {
                self.ui(ui);
            });
        Ok(())
    }
}

impl super::PanelView for RRCStatusPanel {
    fn ui(&mut self, ui: &mut egui::Ui) {
        self.ui_new_layout(ui);
    }
}
