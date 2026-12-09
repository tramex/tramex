//! Identity Panel
//!
//! Displays identity information from NAS messages (PDU session establishment, etc.).
//! The information is parsed by the `identity` section of the `CellState`.

use crate::event_system::{EventContext, EventSubscriber, PanelGroup};
use crate::panels::PanelView;
use crate::theme::ThemeColors;
use egui::{self, RichText};
use tramex_tools::{
    data::Trace,
    interface::{
        cell_state::{CellState, identity::NasIdentity},
        parse_config::{FileMetadata, Technology},
    },
};

/// Identity Panel - displays NAS identity information
#[derive(serde::Deserialize, serde::Serialize, Default)]
pub struct Identity {
    /// Current index
    #[serde(skip)]
    current_index: usize,

    /// Cached metadata for UI rendering
    #[serde(skip)]
    metadata: FileMetadata,

    /// Identity in force at `current_index`
    #[serde(skip)]
    shown: NasIdentity,
}

impl Identity {
    /// Create a new Identity panel
    pub fn new() -> Self {
        Self::default()
    }

    /// Show the identity in force at `index`
    fn refresh_display(&mut self, index: usize, cell_state: &CellState) {
        self.shown = cell_state.identity.history.at(index).cloned().unwrap_or_default();
    }

    /// Render a field row with theme-aware colors
    fn render_field(ui: &mut egui::Ui, label: &str, value: &Option<String>) {
        let theme = ThemeColors::get(ui);
        ui.horizontal(|ui| {
            ui.label(RichText::new(label).color(theme.text_strong).strong());
            ui.label(RichText::new(value.as_ref().map(|s| s.as_str()).unwrap_or("N/A")).color(theme.text));
        });
    }

    /// Render a field row with a specific value (not Option)
    fn render_field_value(ui: &mut egui::Ui, label: &str, value: &str) {
        let theme = ThemeColors::get(ui);
        ui.horizontal(|ui| {
            ui.label(RichText::new(label).color(theme.text_strong).strong());
            ui.label(RichText::new(value).color(theme.text));
        });
    }
}

impl EventSubscriber for Identity {
    fn name(&self) -> &'static str {
        "Identity"
    }

    fn group(&self) -> PanelGroup {
        PanelGroup::Nas
    }

    fn on_metadata_changed(&mut self, metadata: &FileMetadata) {
        self.metadata = metadata.clone();
    }

    fn on_event_added(&mut self, _event: &Trace, index: usize, context: &EventContext) {
        if index <= self.current_index {
            self.refresh_display(self.current_index, context.cell_state);
        }
    }

    fn on_event_focused(&mut self, _event: &Trace, index: usize, context: &EventContext) {
        // The identity persists when navigating to other layers (RRC, etc.): it is the one in force at `index`
        self.current_index = index;
        self.refresh_display(index, context.cell_state);
    }

    fn on_events_cleared(&mut self) {
        log::debug!("Identity: Clearing all state");
        self.current_index = 0;
        self.shown = NasIdentity::default();
    }

    fn show_window(&mut self, ctx: &egui::Context, open: &mut bool) -> Result<(), tramex_tools::errors::TramexError> {
        egui::Window::new("Identity")
            .open(open)
            .resizable(true)
            .default_width(400.0)
            .show(ctx, |ui| {
                self.ui(ui);
            });
        Ok(())
    }
}

impl PanelView for Identity {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let id = &self.shown;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.heading("NAS Identity Information");
            ui.separator();

            let theme = ThemeColors::get(ui);

            // Use Technology from metadata to determine which section to show
            match self.metadata.technology {
                Technology::LTE => {
                    // PDN Address section (4G)
                    ui.group(|ui| {
                        ui.label(RichText::new("PDN Address").strong().color(theme.header));
                        Self::render_field(ui, "PDN Type:", &id.lte_pdn_type);
                        Self::render_field(ui, "IPv4:", &id.lte_pdn_ipv4);
                        Self::render_field(ui, "IPv6:", &id.lte_pdn_ipv6);
                    });

                    ui.add_space(5.0);

                    // Network section (4G)
                    ui.group(|ui| {
                        ui.label(RichText::new("Network").strong().color(theme.header));
                        Self::render_field(ui, "APN:", &id.lte_apn);
                        Self::render_field(ui, "DNS IPv4:", &id.lte_dns_ipv4);
                        Self::render_field(ui, "DNS IPv6:", &id.lte_dns_ipv6);
                    });

                    ui.add_space(5.0);

                    // GUTI section (4G - MME)
                    ui.group(|ui| {
                        ui.label(RichText::new("GUTI (MME)").strong().color(theme.header));
                        Self::render_field(ui, "MCC:", &id.lte_guti_mcc);
                        Self::render_field(ui, "MNC:", &id.lte_guti_mnc);
                        Self::render_field(ui, "MME Group ID:", &id.lte_mme_group_id);
                        Self::render_field(ui, "MME Code:", &id.lte_mme_code);
                        Self::render_field(ui, "M-TMSI:", &id.lte_m_tmsi);
                    });

                    ui.add_space(5.0);

                    // TAI List section (4G)
                    ui.group(|ui| {
                        ui.label(RichText::new("TAI List").strong().color(theme.header));
                        if let Some(raw) = &id.lte_tai_info.raw_data {
                            Self::render_field_value(ui, "Raw Data:", raw);
                        } else {
                            Self::render_field(ui, "MCC:", &id.lte_tai_info.mcc);
                            Self::render_field(ui, "MNC:", &id.lte_tai_info.mnc);
                            if !id.lte_tai_info.tacs.is_empty() {
                                let tacs_str = id.lte_tai_info.tacs.join(", ");
                                Self::render_field_value(ui, "TAC(s):", &tacs_str);
                            } else {
                                Self::render_field_value(ui, "TAC(s):", "N/A");
                            }
                        }
                    });
                }
                Technology::NR => {
                    // PDU Address section (5G)
                    ui.group(|ui| {
                        ui.label(RichText::new("PDU Address").strong().color(theme.header));
                        Self::render_field(ui, "Session Type:", &id.nr_pdu_session_type);
                        Self::render_field(ui, "IPv4:", &id.nr_pdu_ipv4);
                        Self::render_field(ui, "IPv6:", &id.nr_pdu_ipv6);
                    });

                    ui.add_space(5.0);

                    // Network section (5G)
                    ui.group(|ui| {
                        ui.label(RichText::new("Network").strong().color(theme.header));
                        Self::render_field(ui, "DNN:", &id.nr_dnn);
                        Self::render_field(ui, "DNS IPv4:", &id.nr_dns_ipv4);
                    });

                    ui.add_space(5.0);

                    // 5G-GUTI section
                    ui.group(|ui| {
                        ui.label(RichText::new("5G-GUTI (AMF)").strong().color(theme.header));
                        Self::render_field(ui, "MCC:", &id.nr_guti_mcc);
                        Self::render_field(ui, "MNC:", &id.nr_guti_mnc);
                        Self::render_field(ui, "AMF Region ID:", &id.nr_guti_amf_region_id);
                        Self::render_field(ui, "AMF Set ID:", &id.nr_guti_amf_set_id);
                        Self::render_field(ui, "AMF Pointer:", &id.nr_guti_amf_pointer);
                        Self::render_field(ui, "5G-TMSI:", &id.nr_guti_5g_tmsi);
                    });

                    ui.add_space(5.0);

                    // TAI List section (5G)
                    ui.group(|ui| {
                        ui.label(RichText::new("TAI List").strong().color(theme.header));
                        if let Some(raw) = &id.nr_tai_info.raw_data {
                            Self::render_field_value(ui, "Raw Data:", raw);
                        } else {
                            Self::render_field(ui, "MCC:", &id.nr_tai_info.mcc);
                            Self::render_field(ui, "MNC:", &id.nr_tai_info.mnc);
                            if !id.nr_tai_info.tacs.is_empty() {
                                let tacs_str = id.nr_tai_info.tacs.join(", ");
                                Self::render_field_value(ui, "TAC(s):", &tacs_str);
                            } else {
                                Self::render_field_value(ui, "TAC(s):", "N/A");
                            }
                        }
                    });

                    ui.add_space(5.0);

                    // Session AMBR section
                    ui.group(|ui| {
                        ui.label(RichText::new("Session AMBR").strong().color(theme.header));
                        Self::render_field(ui, "Downlink:", &id.nr_session_ambr_dl);
                        Self::render_field(ui, "Uplink:", &id.nr_session_ambr_ul);
                    });

                    ui.add_space(5.0);

                    // QoS Rules section
                    ui.group(|ui| {
                        ui.label(RichText::new("QoS Rules").strong().color(theme.header));
                        Self::render_field(ui, "5QI:", &id.nr_fiveqi);

                        if id.nr_qos_rules.is_empty() {
                            Self::render_field_value(ui, "Rules:", "N/A");
                        } else {
                            for (i, rule) in id.nr_qos_rules.iter().enumerate() {
                                ui.add_space(3.0);
                                ui.label(RichText::new(format!("Rule {}:", i + 1)).color(theme.text_weak).italics());
                                Self::render_field(ui, "  Identifier:", &rule.identifier);
                                Self::render_field(ui, "  DQR:", &rule.dqr);
                                Self::render_field(ui, "  QoS rule precedence:", &rule.precedence);
                                Self::render_field(ui, "  QFI:", &rule.qfi);
                            }
                        }
                    });
                }
                Technology::Unknown => {
                    ui.label(RichText::new("No NAS identity data available").color(theme.text_weak));
                }
            }
        });
    }
}
