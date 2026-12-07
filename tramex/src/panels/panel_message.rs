//! Message panel
use crate::event_system::{EventContext, EventSubscriber, PanelGroup};
use crate::panels::{NAVIGATE_REQUEST_ID, PanelView, elapsed_label, radio_facts};
use eframe::egui;

#[cfg(feature = "ai")]
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use std::collections::HashMap;
#[cfg(feature = "ai")]
use tramex_tools::ai::{AIExplainStatus, AIProvider, create_connector};
use tramex_tools::data::{AdditionalInfos, Trace};
use tramex_tools::errors::TramexError;
use tramex_tools::interface::interface_file::enriched::source_label;
use tramex_tools::interface::types::SourceLog;

/// Message box
pub struct MessageBox {
    /// current trace
    current_trace: Option<Trace>,

    /// events length
    events_len: usize,

    /// current index
    current_index: usize,

    /// show full message
    show_full: bool,

    /// save text
    save_text: Vec<String>,

    /// Reverse map from a PDSCH target to the feedback rows targeting it.
    feedback_sources: HashMap<usize, Vec<usize>>,
    /// Short labels for events referenced by the focused trace.
    relation_labels: HashMap<usize, String>,
    /// Independent full-message preference used only by raw-only rows.
    raw_only_show_full: Option<bool>,

    #[cfg(feature = "ai")]
    /// AI API key (synced from settings)
    ai_api_key: String,

    #[cfg(feature = "ai")]
    /// AI provider (synced from settings)
    ai_provider: AIProvider,

    #[cfg(feature = "ai")]
    /// AI model ID (synced from settings)
    ai_model: String,

    #[cfg(feature = "ai")]
    /// Current AI explanation status
    ai_status: AIExplainStatus,

    #[cfg(feature = "ai")]
    /// In-flight AI request promise
    ai_promise: Option<poll_promise::Promise<Result<String, String>>>,

    #[cfg(feature = "ai")]
    /// Markdown rendering cache
    commonmark_cache: CommonMarkCache,
}

impl Default for MessageBox {
    fn default() -> Self {
        Self {
            current_trace: None,
            events_len: 0,
            current_index: 0,
            show_full: false,
            save_text: Vec::new(),
            feedback_sources: HashMap::new(),
            relation_labels: HashMap::new(),
            raw_only_show_full: None,
            #[cfg(feature = "ai")]
            ai_api_key: String::new(),
            #[cfg(feature = "ai")]
            ai_provider: AIProvider::default(),
            #[cfg(feature = "ai")]
            ai_model: AIProvider::default().default_model().to_string(),
            #[cfg(feature = "ai")]
            ai_status: AIExplainStatus::default(),
            #[cfg(feature = "ai")]
            ai_promise: None,
            #[cfg(feature = "ai")]
            commonmark_cache: CommonMarkCache::default(),
        }
    }
}

impl MessageBox {
    /// Create a new MessageBox
    pub fn new() -> Self {
        Self { ..Default::default() }
    }

    #[cfg(feature = "ai")]
    /// Fire an AI explain request for the current trace
    fn request_ai_explain(&mut self) {
        let trace = match &self.current_trace {
            Some(t) => t.clone(),
            None => return,
        };

        let connector = create_connector(&self.ai_provider, &self.ai_model);
        let request = match connector.build_request(&trace, &self.ai_api_key) {
            Ok(r) => r,
            Err(e) => {
                self.ai_status = AIExplainStatus::Error(e.get_msg());
                return;
            }
        };

        // Build ehttp request
        let mut ehttp_req = ehttp::Request::post(&request.url, request.body.into_bytes());
        // `Request::post` sets default headers (Accept, Content-Type: text/plain).
        // Clear them so our own headers (in particular Content-Type: application/json)
        // aren't sent duplicated, which some APIs (e.g. Mistral) mishandle.
        ehttp_req.headers = ehttp::Headers::default();
        for (key, value) in &request.headers {
            ehttp_req.headers.insert(key.clone(), value.clone());
        }

        let (sender, promise) = poll_promise::Promise::new();
        let provider = self.ai_provider.clone();
        let model_clone = self.ai_model.clone();

        ehttp::fetch(ehttp_req, move |response| {
            let result = match response {
                Ok(resp) => {
                    let body = resp.text().unwrap_or("").to_string();
                    if !resp.ok {
                        let conn = create_connector(&provider, &model_clone);
                        log::error!("{} API returned HTTP {}: {}", conn.name(), resp.status, body);
                        let err_msg = match conn.parse_response(&body) {
                            Err(e) => e.get_msg(),
                            Ok(_) => body,
                        };
                        Err(format!("{} API returned HTTP {}: {}", conn.name(), resp.status, err_msg))
                    } else {
                        let conn = create_connector(&provider, &model_clone);
                        match conn.parse_response(&body) {
                            Ok(explanation) => Ok(explanation),
                            Err(e) => Err(e.get_msg()),
                        }
                    }
                }
                Err(err) => Err(format!("HTTP error: {err}")),
            };
            sender.send(result);
        });

        self.ai_promise = Some(promise);
        self.ai_status = AIExplainStatus::Loading;
    }

    #[cfg(feature = "ai")]
    /// Poll the in-flight AI promise and update status
    fn poll_ai_promise(&mut self) {
        let done = if let Some(promise) = &self.ai_promise {
            promise.ready().is_some()
        } else {
            false
        };

        if done && let Some(promise) = self.ai_promise.take() {
            match promise.block_and_take() {
                Ok(explanation) => {
                    self.ai_status = AIExplainStatus::Done(explanation);
                }
                Err(err) => {
                    self.ai_status = AIExplainStatus::Error(err);
                }
            }
        }
    }

    #[cfg(feature = "ai")]
    /// Render the AI explain button and response section
    fn ui_ai_section(&mut self, ui: &mut egui::Ui) {
        // Poll promise first
        self.poll_ai_promise();

        if self.current_trace.is_none() {
            return;
        }

        ui.separator();

        let can_request = self
            .ai_api_key
            .is_empty()
            .then_some("No API key set (configure in Settings > AI)")
            .or_else(|| matches!(self.ai_status, AIExplainStatus::Loading).then_some("Request in progress…"));

        let colors = crate::theme::ThemeColors::get(ui);
        ui.horizontal(|ui| {
            let button =
                egui::Button::new(egui::RichText::new("AI Explain").color(colors.on_accent)).fill(colors.accent_fill);
            let enabled = can_request.is_none();
            let response = ui.add_enabled(enabled, button);
            let clicked = response.clicked();
            if let Some(tooltip) = can_request {
                response.on_disabled_hover_text(tooltip);
            }
            if clicked {
                self.request_ai_explain();
            }

            match &self.ai_status {
                AIExplainStatus::Loading => {
                    ui.spinner();
                    ui.label("Thinking…");
                }
                AIExplainStatus::Idle => {}
                AIExplainStatus::Done(_) => {
                    ui.colored_label(colors.success, "OK");
                }
                AIExplainStatus::Error(_) => {
                    ui.colored_label(colors.error, "Error");
                }
            }
        });

        // Display response or error
        match &self.ai_status {
            AIExplainStatus::Done(text) => {
                ui.separator();
                let text_clone = text.clone();
                CommonMarkViewer::new()
                    .max_image_width(Some(512))
                    .show(ui, &mut self.commonmark_cache, &text_clone);
            }
            AIExplainStatus::Error(err) => {
                ui.separator();
                ui.colored_label(colors.error, format!("Error: {err}"));
            }
            _ => {}
        }
    }
}

impl super::PanelView for MessageBox {
    fn ui(&mut self, ui: &mut egui::Ui) {
        if let Some(one_trace) = &self.current_trace {
            if let Some(enriched) = one_trace.enriched.as_deref() {
                let empty = &[][..];
                display_enriched(
                    ui,
                    one_trace,
                    one_trace.relation.get_parent_indices().map_or(empty, Vec::as_slice),
                    one_trace.relation.get_child_indices().map_or(empty, Vec::as_slice),
                    enriched.feedback_indices.as_slice(),
                    self.feedback_sources.get(&self.current_index).map_or(empty, Vec::as_slice),
                    &self.relation_labels,
                );
                ui.separator();
            }
            let show_full = if one_trace.enriched.as_ref().is_some_and(|info| info.raw_only) {
                self.raw_only_show_full.get_or_insert(true)
            } else {
                &mut self.show_full
            };
            display_log(ui, one_trace, show_full, &self.save_text);
        }

        #[cfg(feature = "ai")]
        self.ui_ai_section(ui);
    }
}

/// Format an original time-of-day timestamp.
fn clock_label(ms: i64) -> String {
    let ms = ms.rem_euclid(86_400_000);
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1_000 % 60,
        ms % 1_000
    )
}

/// Format a compact linked-event description with observer, layer, message, and radio position.
fn relation_label(index: usize, events: &[Trace]) -> String {
    let Some(event) = events.get(index) else {
        return String::new();
    };
    let layer = match &event.layer {
        tramex_tools::interface::layer::Layer::Other(tag) => tag.clone(),
        layer => format!("{layer:?}"),
    };
    let mut label = format!(" {layer}");
    if let Some(message) = event.additional_infos.get_message_name() {
        label.push(' ');
        label.push_str(&message);
    }
    // if let Some((_, phy)) = crate::panels::focus_phy(event, index, events) {
    //     label.push_str(&format!(" {}:{}", phy.frame, phy.slot));
    // }
    label
}

/// Render a relation link that requests navigation to `index`.
fn link_button(ui: &mut egui::Ui, label: String, index: usize) {
    if ui.link(label).clicked() {
        ui.ctx()
            .data_mut(|data| data.insert_temp(egui::Id::new(NAVIGATE_REQUEST_ID), index));
    }
}

/// Display enriched provenance and validated cross-observer facts.
fn display_enriched(
    ui: &mut egui::Ui,
    trace: &Trace,
    parents: &[usize],
    children: &[usize],
    feedback: &[usize],
    reverse_feedback: &[usize],
    relation_labels: &HashMap<usize, String>,
) {
    let Some(enriched) = trace.enriched.as_deref() else { return };
    let prefix = &enriched.prefix;
    let observer = source_label(prefix.source);
    ui.horizontal_wrapped(|ui| {
        ui.strong(format!(
            "[{observer}] · {} · {}",
            clock_label(trace.timestamp),
            elapsed_label(prefix.t_ms)
        ));
    });
    if let Some(line) = prefix.ue_line {
        ui.label(format!("[UE] Also observed: line {line}"));
    }
    if let Some(line) = prefix.mme_line {
        ui.label(format!("[MME] Also observed: line {line}"));
    }
    if enriched.raw_only {
        ui.weak("Raw-only row: no validated decoder facts; original bytes are preserved.");
    }
    if prefix.ambiguous {
        ui.colored_label(
            crate::theme::ThemeColors::get(ui).warning,
            "Ambiguous matching evidence was not collapsed.",
        );
    }

    let facts = radio_facts(trace);
    if let Some(crc) = facts.ue_crc {
        ui.label(format!("[UE] RX CRC={crc}"));
    }
    if let Some(crc) = facts.gnb_crc {
        ui.label(format!("[gNB] receiver CRC={crc}"));
    }
    if let Some(bits) = facts.ue_tx {
        ui.label(format!("[UE] HARQ TX={bits}"));
    }
    if let Some(bits) = facts.gnb_rx {
        ui.label(format!("[gNB] HARQ RX={bits}"));
    }
    if facts.disagrees() {
        ui.colored_label(crate::theme::ThemeColors::get(ui).warning, "UE and gNB HARQ bits disagree");
    }

    if let AdditionalInfos::NGAPInfos(info) = &trace.additional_infos {
        if let Some(endpoint) = &prefix.gnb_addr {
            ui.label(format!("[gNB] NGAP endpoint (gnb_addr): {endpoint}"));
        }
        if let Some(endpoint) = &prefix.mme_self_addr {
            ui.label(format!("[core] NGAP endpoint (mme_self_addr): {endpoint}"));
        }
        if let Some(endpoint) = info
            .connection_info
            .as_ref()
            .filter(|endpoint| endpoint.parse::<std::net::SocketAddr>().is_ok())
        {
            let label = match prefix.source {
                SourceLog::ENB => "core peer",
                SourceLog::MME => "gNB peer",
                SourceLog::UE => "endpoint",
            };
            ui.label(format!("[NGAP] {label}: {endpoint}"));
        }
    }

    if !parents.is_empty() || !children.is_empty() || !feedback.is_empty() || !reverse_feedback.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for &index in parents {
                let detail = relation_labels.get(&index).map_or("", String::as_str);
                link_button(ui, format!("parent #{}{detail}", index + 1), index);
            }
            for &index in children {
                let detail = relation_labels.get(&index).map_or("", String::as_str);
                link_button(ui, format!("child #{}{detail}", index + 1), index);
            }
            for &index in feedback {
                let detail = relation_labels.get(&index).map_or("", String::as_str);
                link_button(ui, format!("feedback for #{}{detail}", index + 1), index);
            }
            for &index in reverse_feedback {
                let detail = relation_labels.get(&index).map_or("", String::as_str);
                link_button(ui, format!("feedback at #{}{detail}", index + 1), index);
            }
        });
    }
}

/// Display a Trace type
fn display_log(ui: &mut egui::Ui, curr_trace: &Trace, show_full: &mut bool, _text: &[String]) {
    let colors = crate::theme::ThemeColors::get(ui);

    // Layer pill badge + additional infos
    ui.horizontal(|ui| {
        egui::Frame::new()
            .fill(colors.accent_fill)
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(egui::Margin::symmetric(8, 2))
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(match &curr_trace.layer {
                        tramex_tools::interface::layer::Layer::Other(tag) => tag.clone(),
                        layer => format!("{layer:?}"),
                    })
                    .color(colors.on_accent)
                    .strong(),
                );
            });
        ui.label(egui::RichText::new(format!("{:?}", &curr_trace.additional_infos)).color(colors.text_weak));
    });
    ui.separator();

    // Show full message checkbox and copy button
    ui.horizontal(|ui| {
        ui.checkbox(show_full, "Show full message");

        if *show_full {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(vec_text) = &curr_trace.text {
                    let full_text = vec_text.join("\n");
                    if ui.button("📋").on_hover_text("Copy to clipboard").clicked() {
                        ui.ctx().copy_text(full_text);
                    }
                }
            });
        }
    });

    if *show_full {
        ui.separator();
        match &curr_trace.text {
            Some(vec_text) => {
                let full_text = vec_text.join("\n");
                let mut text_copy = full_text.as_str();
                ui.add(
                    egui::TextEdit::multiline(&mut text_copy)
                        .desired_width(f32::INFINITY)
                        // .font(egui::TextStyle::Monospace)
                        .interactive(true),
                );
            }
            None => {
                ui.label("No text available for this trame");
            }
        }
        #[cfg(feature = "types_lte_3gpp")]
        {
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt("scroll_area_types")
                .max_height(250.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for line in _text {
                        ui.label(line);
                    }
                });
        }
    }
}

/// Decode the hexa value with types_lte_3gpp
/// NOTE: This function is deprecated since hexa field was removed from Trace
#[cfg(feature = "types_lte_3gpp")]
#[allow(dead_code)]
pub fn hexe_decoding(_curr_trace: &Trace) -> String {
    #[allow(unused_imports)]
    use types_lte_3gpp::{
        export::asn1_codecs::{PerCodecData, uper::UperCodec},
        uper::spec_rrc,
    };
    // Hexa field no longer exists in Trace
    "Hexe decoding not available".to_string()
}

// EventSubscriber implementation for new event system
impl EventSubscriber for MessageBox {
    fn name(&self) -> &'static str {
        "Messages"
    }

    fn group(&self) -> PanelGroup {
        PanelGroup::Main
    }

    fn show_inline(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .id_salt("scroll_area_message")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.current_trace.is_none() {
                    ui.weak("No event selected — press Start");
                } else {
                    self.ui(ui);
                }
            });
    }

    fn on_metadata_changed(&mut self, _metadata: &tramex_tools::interface::parse_config::FileMetadata) {
        // MessageBox doesn't need to process metadata changes
    }

    fn on_event_added(&mut self, event: &Trace, index: usize, context: &EventContext) {
        if let Some(info) = event.enriched.as_deref() {
            for &target in &info.feedback_indices {
                self.feedback_sources.entry(target).or_default().push(index);
            }
        }
        self.events_len = context.all_events.len();
    }

    fn on_event_focused(&mut self, event: &Trace, index: usize, context: &EventContext) {
        // When user navigates to an event, update the displayed message
        if self.current_index != index {
            self.raw_only_show_full = None;
        }
        self.current_index = index;
        self.current_trace = Some(event.clone());
        self.events_len = context.all_events.len();
        self.relation_labels.clear();
        if event.enriched.is_some() {
            let empty: &[usize] = &[];
            let parents = event.relation.get_parent_indices().map_or(empty, Vec::as_slice);
            let children = event.relation.get_child_indices().map_or(empty, Vec::as_slice);
            let feedback = event
                .enriched
                .as_deref()
                .map_or(empty, |info| info.feedback_indices.as_slice());
            let reverse_feedback = self.feedback_sources.get(&index).map_or(empty, Vec::as_slice);
            for linked in parents.iter().chain(children).chain(feedback).chain(reverse_feedback) {
                self.relation_labels
                    .entry(*linked)
                    .or_insert_with(|| relation_label(*linked, context.all_events));
            }
        }

        // Reset AI state when navigating to a different trace
        #[cfg(feature = "ai")]
        {
            self.ai_status = AIExplainStatus::Idle;
            self.ai_promise = None;
        }

        // Hexe decoding removed since hexa field no longer exists
        #[cfg(feature = "types_lte_3gpp")]
        {
            self.save_text = vec![];
        }
    }

    fn on_events_cleared(&mut self) {
        log::debug!("MessageBox: Clearing all state");
        self.current_trace = None;
        self.events_len = 0;
        self.current_index = 0;
        self.save_text.clear();
        self.feedback_sources.clear();
        self.relation_labels.clear();
        self.raw_only_show_full = None;
        #[cfg(feature = "ai")]
        {
            self.ai_status = AIExplainStatus::Idle;
            self.ai_promise = None;
        }
    }

    #[cfg(feature = "ai")]
    fn set_ai_config(&mut self, key: &str, provider: &tramex_tools::ai::AIProvider, model: &str) {
        self.ai_api_key = key.to_string();
        self.ai_provider = provider.clone();
        self.ai_model = model.to_string();
    }

    /// The Messages panel belongs to the `Main` group and is rendered inline
    /// in the central view via `show_inline`, so there is no window to show.
    fn show_window(&mut self, _ctx: &egui::Context, _open: &mut bool) -> Result<(), TramexError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::enriched_test_utils::{enrich, phy, trace};
    use tramex_tools::interface::layer::Layer;
    use tramex_tools::interface::parser::parser_phy::{PHYChannelData, PHYChannelType};
    use tramex_tools::interface::parser::parser_rrc::RRCInfos;
    use tramex_tools::interface::types::{Direction, SourceLog};

    #[test]
    fn relation_labels_include_source_layer_message_and_radio_position() {
        let mut rrc = trace(
            Layer::RRC,
            AdditionalInfos::RRCInfos(RRCInfos {
                direction: Direction::DL,
                canal: "DCCH".to_owned(),
                canal_msg: "RRC setup".to_owned(),
            }),
        );
        rrc.relation.add_parent(0);
        let events = vec![
            enrich(
                phy(
                    PHYChannelType::PDSCH,
                    Direction::DL,
                    208,
                    1,
                    PHYChannelData::Pdsch {
                        retx: None,
                        rv_idx: None,
                    },
                ),
                SourceLog::ENB,
                None,
            ),
            enrich(rrc, SourceLog::UE, None),
        ];

        assert_eq!(relation_label(0, &events), " [GNB PHY] PDSCH 208:1");
        assert_eq!(relation_label(1, &events), " [UE RRC] RRC setup 208:1");
        assert_eq!(relation_label(2, &events), "");
    }
}
