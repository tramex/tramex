//! RRC Field Viewer Panel
//!
//! Displays the ASN.1 fields of RRC messages (SIBs) and the NSSAI from NAS messages.
//! The fields are parsed by the `ran_config` section of the `CellState`.

use crate::event_system::{EventContext, EventSubscriber, PanelGroup};
use crate::theme::ThemeColors;
use egui::{self, RichText};
use tramex_tools::{
    data::Trace,
    errors::TramexError,
    interface::{
        cell_state::{CellState, ran_config::RanConfig},
        parse_config::FileMetadata,
    },
};

/// RRC Field Viewer Panel
#[derive(serde::Deserialize, serde::Serialize, Default)]
pub struct BstConfig {
    /// Current index
    #[serde(skip)]
    current_index: usize,

    /// Cached metadata for UI rendering
    #[serde(skip)]
    metadata: FileMetadata,

    /// Configuration in force at `current_index`
    #[serde(skip)]
    shown: RanConfig,
}

impl BstConfig {
    /// Create a new RRC Field Viewer
    pub fn new() -> Self {
        Self::default()
    }

    /// Show the configuration in force at `index`
    fn refresh_display(&mut self, index: usize, cell_state: &CellState) {
        self.shown = cell_state.ran_config.history.at(index).cloned().unwrap_or_default();
    }

    /// UI for the panel with metadata
    fn ui_with_metadata(&mut self, ui: &mut egui::Ui, metadata: &FileMetadata) {
        let theme = ThemeColors::get(ui);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            // === GENERAL SECTION ===
            ui.heading("General");
            ui.separator();

            egui::Grid::new("bst_general_grid").spacing([20.0, 8.0]).show(ui, |ui| {
                // Technology
                ui.label(RichText::new("Technology").color(theme.text_strong).strong());
                ui.label(RichText::new(format!("{}", metadata.technology)).color(theme.text));
                ui.end_row();

                // PCI
                if let Some(pci) = metadata.pci {
                    ui.label(RichText::new("PCI").color(theme.text_strong).strong());
                    ui.label(RichText::new(format!("{}", pci)).color(theme.text));
                    ui.end_row();
                }

                // Mode
                if let Some(ref mode) = metadata.mode {
                    ui.label(RichText::new("Mode").color(theme.text_strong).strong());
                    ui.label(RichText::new(mode).color(theme.text));
                    ui.end_row();
                }

                // ARFCN
                if let Some(arfcn) = metadata.arfcn {
                    ui.label(RichText::new("ARFCN").color(theme.text_strong).strong());
                    ui.label(RichText::new(format!("{}", arfcn)).color(theme.text));
                    ui.end_row();
                }

                // IO Mode (MIMO/SISO)
                if let Some(ref io_mode) = metadata.io_mode {
                    ui.label(RichText::new("I/O Mode").color(theme.text_strong).strong());
                    ui.label(RichText::new(io_mode).color(theme.text));
                    ui.end_row();
                }
            });

            // === SIB1 SECTION ===
            if !self.shown.sib1_fields.is_empty() {
                ui.add_space(15.0);
                ui.heading("SIB1");
                ui.separator();

                egui::Grid::new("bst_sib1_grid").spacing([20.0, 8.0]).show(ui, |ui| {
                    for (name, value) in &self.shown.sib1_fields {
                        ui.label(RichText::new(name).color(theme.text_strong).strong());
                        ui.label(RichText::new(value).color(theme.text));
                        ui.end_row();
                    }
                });
            }

            // === SIB2 SECTION ===
            if !self.shown.sib2_fields.is_empty() {
                ui.add_space(15.0);
                ui.heading("SIB2");
                ui.separator();

                egui::Grid::new("bst_sib2_grid").spacing([20.0, 8.0]).show(ui, |ui| {
                    for (name, value) in &self.shown.sib2_fields {
                        ui.label(RichText::new(name).color(theme.text_strong).strong());
                        ui.label(RichText::new(value).color(theme.text));
                        ui.end_row();
                    }
                });
            }

            // === SIB3 SECTION ===
            if !self.shown.sib3_fields.is_empty() {
                ui.add_space(15.0);
                ui.heading("SIB3");
                ui.separator();

                // Use vertical layout for fields that may contain multi-line values
                for (name, value) in &self.shown.sib3_fields {
                    ui.add_space(8.0);
                    ui.label(RichText::new(name).color(theme.text_strong).strong());

                    // Check if value contains newlines (multi-line structure)
                    if value.contains('\n') {
                        // Use monospace font for structured data
                        ui.label(RichText::new(value).color(theme.text).family(egui::FontFamily::Monospace));
                    } else {
                        ui.label(RichText::new(value).color(theme.text));
                    }
                }
            }

            // === NSSAI SECTION ===
            if !self.shown.configured_nssai.is_empty() {
                ui.add_space(15.0);
                ui.heading("NSSAI");
                ui.separator();

                // Build set of allowed SST values for quick lookup
                let allowed_ssts: std::collections::HashSet<_> =
                    self.shown.allowed_nssai.iter().filter_map(|n| n.sst.as_ref()).collect();

                egui::Grid::new("nssai_grid").spacing([20.0, 4.0]).show(ui, |ui| {
                    for nssai in &self.shown.configured_nssai {
                        let sst = nssai.sst.as_deref().unwrap_or("N/A");
                        let sd = nssai.sd.as_deref().unwrap_or("-");

                        // Check if this SST is in allowed list
                        let is_allowed = nssai.sst.as_ref().map(|s| allowed_ssts.contains(s)).unwrap_or(false);

                        let label = if is_allowed {
                            RichText::new(format!("SST={}, SD={} (allowed)", sst, sd)).color(theme.text_strong)
                        } else {
                            RichText::new(format!("SST={}, SD={}", sst, sd)).color(theme.text)
                        };
                        ui.label(label);
                        ui.end_row();
                    }
                });
            }
        });
    }
}

// EventSubscriber implementation for new event system
impl EventSubscriber for BstConfig {
    fn on_event_added(&mut self, _event: &Trace, index: usize, context: &EventContext) {
        // Update cached metadata
        self.metadata = context.metadata.clone();
        if index <= self.current_index {
            self.refresh_display(self.current_index, context.cell_state);
        }
    }

    fn on_event_focused(&mut self, _event: &Trace, index: usize, context: &EventContext) {
        self.current_index = index;
        self.refresh_display(index, context.cell_state);
    }

    fn on_events_cleared(&mut self) {
        log::debug!("BST Config: Clearing all fields");
        self.current_index = 0;
        self.shown = RanConfig::default();
    }

    fn on_metadata_changed(&mut self, metadata: &FileMetadata) {
        self.metadata = metadata.clone();
    }

    fn name(&self) -> &'static str {
        "RAN Config"
    }

    fn group(&self) -> PanelGroup {
        PanelGroup::Rrc
    }

    fn show_window(&mut self, ctx: &egui::Context, open: &mut bool) -> Result<(), TramexError> {
        // Clone metadata to avoid borrow checker issues
        let metadata = self.metadata.clone();
        egui::Window::new("RAN Config")
            .resizable(true)
            .default_width(800.0)
            .default_height(600.0)
            .open(open)
            .show(ctx, |ui| {
                self.ui_with_metadata(ui, &metadata);
            });
        Ok(())
    }
}

// PanelView implementation for rendering UI
impl super::PanelView for BstConfig {
    fn ui(&mut self, ui: &mut egui::Ui) {
        // Clone metadata to avoid borrow checker issues
        let metadata = self.metadata.clone();
        self.ui_with_metadata(ui, &metadata);
    }
}
