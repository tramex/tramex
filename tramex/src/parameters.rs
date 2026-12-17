//! Runtime parameters shared state
//!
//! User-tunable runtime parameters, editable in the Settings window
//! and persisted between sessions.

/// Default maximum number of events requested per `log_get` request
#[cfg(feature = "websocket")]
const DEFAULT_WS_REQUEST_MAX_SIZE: u64 = tramex_tools::interface::websocket::ws_connection::DEFAULT_ASKING_SIZE_MAX;

/// Default maximum number of events requested per `log_get` request
#[cfg(not(feature = "websocket"))]
const DEFAULT_WS_REQUEST_MAX_SIZE: u64 = 1024;

/// Default number of hours back the server is asked for logs
#[cfg(feature = "websocket")]
const DEFAULT_WS_HISTORY_HOURS: i64 = tramex_tools::interface::websocket::ws_connection::DEFAULT_HISTORY_HOURS;

/// Default number of hours back the server is asked for logs
#[cfg(not(feature = "websocket"))]
const DEFAULT_WS_HISTORY_HOURS: i64 = 12;

/// Runtime parameters editable in the Settings window
#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Parameters {
    /// Search window in traces for NAS/RRC and NGAP/NAS relations
    pub relation_search_window: usize,

    /// Search window in milliseconds for higher-layer to PHY relations
    pub phy_relation_window_ms: i64,

    /// Maximum number of arrows kept in the HARQ panel buffer
    pub harq_max_arrows: usize,

    /// Maximum number of arrows kept in the Chronograph RAN panel
    pub chronograph_max_arrows: usize,

    /// Maximum number of arrows kept in the Chronograph MAC-RLC-PDCP panel
    pub chronograph_mac_max_arrows: usize,

    /// Number of events parsed per batch when loading a file
    pub file_batch_size: usize,

    /// Maximum number of events requested per `log_get` request
    pub ws_request_max_size: u64,

    /// How many hours back the server is asked for logs
    pub ws_history_hours: i64,
}

impl Default for Parameters {
    fn default() -> Self {
        Self {
            relation_search_window: tramex_tools::interface::association::ASSOCIATION_SEARCH_WINDOW,
            phy_relation_window_ms: tramex_tools::interface::association::PHY_CARRIER_WINDOW_MS,
            harq_max_arrows: crate::panels::harq_panel::DEFAULT_MAX_ARROWS,
            chronograph_max_arrows: crate::panels::chronograph::DEFAULT_MAX_ARROWS,
            chronograph_mac_max_arrows: crate::panels::chronograph_mac::DEFAULT_MAX_ARROWS,
            file_batch_size: tramex_tools::interface::interface_file::file_handler::BATCH_SIZE,
            ws_request_max_size: DEFAULT_WS_REQUEST_MAX_SIZE,
            ws_history_hours: DEFAULT_WS_HISTORY_HOURS,
        }
    }
}

impl Parameters {
    /// Show the parameters settings UI
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let colors = crate::theme::ThemeColors::get(ui);

        ui.label(egui::RichText::new("Panels").strong());
        ui.horizontal(|ui| {
            ui.label("HARQ max arrows:");
            ui.add(egui::DragValue::new(&mut self.harq_max_arrows).range(10..=1000))
                .on_hover_text("Maximum number of arrows kept in the HARQ panel buffer");
        });
        ui.horizontal(|ui| {
            ui.label("Chronograph RAN max arrows:");
            ui.add(egui::DragValue::new(&mut self.chronograph_max_arrows).range(10..=1000))
                .on_hover_text("Maximum number of arrows kept in the Chronograph RAN panel buffer");
        });
        ui.horizontal(|ui| {
            ui.label("Chronograph MAC max arrows:");
            ui.add(egui::DragValue::new(&mut self.chronograph_mac_max_arrows).range(10..=1000))
                .on_hover_text("Maximum number of arrows kept in the Chronograph MAC-RLC-PDCP panel buffer");
        });
        ui.add_space(4.0);

        ui.label(egui::RichText::new("Relations").strong());
        ui.label(egui::RichText::new("How far to search in each direction; applies to newly computed relations").small());
        ui.horizontal(|ui| {
            ui.label("NAS/RRC and NGAP/NAS window:");
            ui.add(
                egui::DragValue::new(&mut self.relation_search_window)
                    .range(1..=10_000)
                    .suffix(" traces"),
            )
            .on_hover_text("Number of traces searched to link NAS with its RRC or NGAP message");
        });
        ui.horizontal(|ui| {
            ui.label("PHY relation window:");
            ui.add(
                egui::DragValue::new(&mut self.phy_relation_window_ms)
                    .range(1..=1000)
                    .suffix(" ms"),
            )
            .on_hover_text(
                "Longest time between a MAC, RLC, PDCP, RRC or NAS message and the PDSCH/PUSCH carrying it. \
                 A longer window can link messages to the wrong PDSCH/PUSCH",
            );
        });
        ui.add_space(4.0);

        ui.label(egui::RichText::new("File").strong());
        ui.horizontal(|ui| {
            ui.label("Batch size:");
            ui.add(egui::DragValue::new(&mut self.file_batch_size).range(10..=10_000))
                .on_hover_text("Number of events parsed per batch when loading a file");
        });
        ui.add_space(4.0);

        ui.label(egui::RichText::new("WebSocket").strong());
        ui.horizontal(|ui| {
            ui.label("Max events per request:");
            ui.add(egui::DragValue::new(&mut self.ws_request_max_size).range(64..=4096))
                .on_hover_text("Maximum number of events requested per log_get request");
        });
        ui.horizontal(|ui| {
            ui.label("History window (hours):");
            ui.add(egui::DragValue::new(&mut self.ws_history_hours).range(1..=168))
                .on_hover_text("How far back the server is asked for logs");
        });
        ui.label(
            egui::RichText::new("Applies to the next request")
                .small()
                .color(colors.text_weak),
        );

        ui.add_space(8.0);
        if ui.button("Reset to defaults").clicked() {
            *self = Self::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The PHY window saved by older versions counted traces: it must not be read as milliseconds
    #[test]
    fn the_phy_window_saved_in_traces_is_dropped() {
        let saved = r#"{"relation_search_window": 40, "phy_relation_search_window": 1024}"#;
        let params: Parameters = serde_json::from_str(saved).expect("old parameters load");
        assert_eq!(params.relation_search_window, 40);
        assert_eq!(params.phy_relation_window_ms, 50);
    }
}
