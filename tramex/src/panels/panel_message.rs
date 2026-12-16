//! Message panel
use crate::event_system::{EventContext, EventSubscriber, PanelGroup};
use crate::panels::PanelView;
use eframe::egui;

#[cfg(feature = "ai")]
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
#[cfg(feature = "ai")]
use tramex_tools::ai::{AIExplainStatus, AIProvider, create_connector};
use tramex_tools::data::{AdditionalInfos, Trace};
use tramex_tools::errors::TramexError;
use tramex_tools::interface::association::AssociationStatus;
use tramex_tools::interface::layer::Layer;
use tramex_tools::interface::parser::parser_phy::PHYChannelData;

/// Message box
pub struct MessageBox {
    /// current trace
    current_trace: Option<Trace>,

    /// Link lines of the current trace
    links: Vec<(LinkKind, Links)>,

    /// events length
    events_len: usize,

    /// current index
    current_index: usize,

    /// show full message
    show_full: bool,

    /// save text
    save_text: Vec<String>,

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
            links: Vec::new(),
            events_len: 0,
            current_index: 0,
            show_full: false,
            save_text: Vec::new(),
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
            display_log(ui, one_trace, &self.links, &mut self.show_full, &self.save_text);
        }

        #[cfg(feature = "ai")]
        self.ui_ai_section(ui);
    }
}

/// Kinds of link shown under the header, one line each
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinkKind {
    /// The trace carrying this one (a PHY channel, an RRC message...)
    Carrier,
    /// The traces this one carries
    Carried,
    /// On a PDCCH: the PDSCH/PUSCH it schedules
    Schedules,
    /// On a PDSCH/PUSCH: the PDCCH scheduling it
    ScheduledBy,
    /// On a PDSCH: the uplink row carrying its HARQ ACK
    FeedbackAt,
    /// On an uplink row carrying HARQ ACK bits: the PDSCHs it answers
    FeedbackFor,
}

impl LinkKind {
    /// Line title
    fn title(self) -> &'static str {
        match self {
            LinkKind::Carrier => "⬆ carrier",
            LinkKind::Carried => "⬇ carries",
            LinkKind::Schedules => "➡ schedules",
            LinkKind::ScheduledBy => "⬅ scheduled by",
            LinkKind::FeedbackAt => "↪ feedback at",
            LinkKind::FeedbackFor => "↩ feedback for",
        }
    }
}

/// A linked trace, as shown on a link line
#[derive(Debug, Clone, PartialEq)]
struct LinkTarget {
    /// Index of the linked trace
    index: usize,
    /// Its layer
    layer: Layer,
    /// Condensed name: channel and frame.slot for PHY, message name otherwise
    label: String,
    /// HARQ ACK bits it carries
    ack: Option<String>,
    /// Its full header, shown on hover
    header: String,
}

impl LinkTarget {
    /// The trace at `index` of `events`
    fn new(index: usize, events: &[Trace]) -> Option<Self> {
        let trace = events.get(index)?;
        let ack = match &trace.additional_infos {
            AdditionalInfos::PHYInfos(phy) => match &phy.channel_data {
                PHYChannelData::Pucch { ack, .. } | PHYChannelData::Pusch { ack, .. } => ack.clone(),
                _ => None,
            },
            _ => None,
        };
        Some(Self {
            index,
            layer: trace.layer.clone(),
            label: link_label(trace),
            ack,
            header: header_line(trace).to_string(),
        })
    }
}

/// What a link line shows
#[derive(Debug, Clone, PartialEq)]
enum Links {
    /// The linked traces
    Found(Vec<LinkTarget>),
    /// Still searched while traces are loaded
    Pending,
    /// Searched, nothing found
    NotFound,
}

/// The link lines of `trace`, in display order. A kind that does not apply to the
/// trace has no line; carried traces and answered PDSCHs only show once found.
fn link_lines(trace: &Trace, events: &[Trace]) -> Vec<(LinkKind, Links)> {
    let relation = &trace.relation;
    [
        (LinkKind::Carrier, &relation.parent, true),
        (LinkKind::Carried, &relation.child, false),
        (LinkKind::Schedules, &relation.schedules, true),
        (LinkKind::ScheduledBy, &relation.scheduled_by, true),
        (LinkKind::FeedbackAt, &relation.feedback_at, true),
        (LinkKind::FeedbackFor, &relation.feedback_for, false),
    ]
    .into_iter()
    .filter_map(|(kind, status, searched_from_here)| {
        let links = match status {
            AssociationStatus::Found(indices) => {
                Links::Found(indices.iter().filter_map(|index| LinkTarget::new(*index, events)).collect())
            }
            AssociationStatus::Pending if searched_from_here => Links::Pending,
            AssociationStatus::NotFound if searched_from_here => Links::NotFound,
            _ => return None,
        };
        Some((kind, links))
    })
    .collect()
}

/// First line of a trace without its time and `[LAYER]`
fn header_line(trace: &Trace) -> &str {
    let first = trace.text.as_ref().and_then(|text| text.first()).map_or("", String::as_str);
    match first.split_once("] ") {
        Some((prefix, rest)) if prefix.contains('[') => rest,
        _ => first,
    }
}

/// Lines of a trace after its header
fn body_lines(trace: &Trace) -> &[String] {
    trace.text.as_deref().map_or(&[], |text| text.get(1..).unwrap_or(&[]))
}

/// Condensed name of a trace: channel and frame.slot for PHY, the message name for
/// layers that parse one, the header without direction and identifiers otherwise
fn link_label(trace: &Trace) -> String {
    if let AdditionalInfos::PHYInfos(phy) = &trace.additional_infos {
        return format!("{:?} {}.{}", phy.channel_type, phy.frame, phy.slot);
    }
    if let Some(name) = trace.additional_infos.get_message_name().filter(|name| !name.is_empty()) {
        return name;
    }
    // `DIR ue_id [cell] message`: MAC also logs the cell
    let identifiers = if trace.layer == Layer::MAC { 3 } else { 2 };
    let header = header_line(trace);
    let message = header.split_whitespace().skip(identifiers).collect::<Vec<_>>().join(" ");
    if message.is_empty() { header.to_string() } else { message }
}

/// Most targets shown on a link line; the rest go to a "+N" menu
const LINKS_PER_LINE: usize = 6;

/// Display a Trace type
fn display_log(ui: &mut egui::Ui, curr_trace: &Trace, links: &[(LinkKind, Links)], show_full: &mut bool, _text: &[String]) {
    let colors = crate::theme::ThemeColors::get(ui);

    // Line 1: Show full message, the layer and the header
    ui.horizontal_wrapped(|ui| {
        ui.toggle_value(show_full, "Show full message");
        layer_pill(ui, &curr_trace.layer, false);
        ui.label(egui::RichText::new(header_line(curr_trace)).monospace().strong());
        // Rows of a merged log: Node that logged it and its line in that Node's Capture,
        // plus the other Node's line for a Merged row
        if let Some(merged) = &curr_trace.merged {
            use tramex_tools::interface::interface_file::merged::node_label;
            let mut node_lines = format!("{} · line {}", node_label(merged.node), merged.line);
            if let Some((other, line)) = merged.counterpart {
                node_lines.push_str(&format!(" + {} · line {line}", node_label(other)));
            }
            ui.label(egui::RichText::new(node_lines).small().color(colors.text_weak));
        }
    });

    // One line per kind of link
    for (kind, links) in links {
        ui.horizontal_wrapped(|ui| {
            ui.add_sized(
                [96.0, ui.spacing().interact_size.y],
                egui::Label::new(egui::RichText::new(kind.title()).color(colors.text_weak)),
            );
            match links {
                Links::Found(targets) => {
                    for target in targets.iter().take(LINKS_PER_LINE) {
                        link_chip(ui, target);
                    }
                    if targets.len() > LINKS_PER_LINE {
                        ui.menu_button(format!("+{}", targets.len() - LINKS_PER_LINE), |ui| {
                            for target in &targets[LINKS_PER_LINE..] {
                                link_chip(ui, target);
                            }
                        });
                    }
                }
                Links::Pending => {
                    ui.label(egui::RichText::new("pending…").italics().color(colors.text_weak));
                }
                Links::NotFound => {
                    ui.label(egui::RichText::new("not found").italics().color(colors.text_weak));
                }
            }
        });
    }

    if !*show_full {
        return;
    }
    ui.separator();
    // Fields the merger added to this row (SFN epoch, the other Node's values)
    if let Some(merged) = curr_trace.merged.as_ref().filter(|merged| !merged.fields.is_empty()) {
        let fields: Vec<String> = merged.fields.iter().map(|(key, value)| format!("{key}={value}")).collect();
        ui.label(egui::RichText::new(fields.join("  ")).small().color(colors.text_weak));
    }
    let body = body_lines(curr_trace);
    if body.is_empty() {
        ui.weak("No more lines for this trace");
    } else {
        ui.horizontal(|ui| {
            if ui.small_button("📋").on_hover_text("Copy the whole trace").clicked()
                && let Some(text) = &curr_trace.text
            {
                ui.ctx().copy_text(text.join("\n"));
            }
        });
        let full_text = body.join("\n");
        let mut text_copy = full_text.as_str();
        ui.add(
            egui::TextEdit::multiline(&mut text_copy)
                .desired_width(f32::INFINITY)
                .font(egui::TextStyle::Monospace)
                .interactive(true),
        );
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

/// Layer badge, as in the header
fn layer_pill(ui: &mut egui::Ui, layer: &Layer, small: bool) {
    let colors = crate::theme::ThemeColors::get(ui);
    let (x, y) = if small { (5, 0) } else { (8, 2) };
    egui::Frame::new()
        .fill(colors.accent_fill)
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(x, y))
        .show(ui, |ui| {
            let text = egui::RichText::new(layer.to_string()).color(colors.on_accent).strong();
            ui.label(if small { text.small() } else { text });
        });
}

/// A linked trace: its layer, its condensed name and its ACK bits; a click goes to it
fn link_chip(ui: &mut egui::Ui, target: &LinkTarget) {
    let colors = crate::theme::ThemeColors::get(ui);
    let response = egui::Frame::new()
        .stroke(egui::Stroke::new(1.0, colors.line_medium))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(5, 1))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                layer_pill(ui, &target.layer, true);
                ui.label(egui::RichText::new(&target.label).monospace());
                if let Some(ack) = &target.ack {
                    ack_bits(ui, ack);
                }
            });
        })
        .response
        .interact(egui::Sense::click())
        .on_hover_text(&target.header);
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if response.clicked() {
        ui.ctx()
            .data_mut(|d| d.insert_temp(egui::Id::new(super::NAVIGATE_REQUEST_ID), target.index));
        ui.close();
    }
}

/// HARQ ACK bits as squares: ACK in the success colour, NACK in the error colour
fn ack_bits(ui: &mut egui::Ui, ack: &str) {
    let colors = crate::theme::ThemeColors::get(ui);
    ui.spacing_mut().item_spacing.x = 2.0;
    for bit in ack.chars() {
        let (color, meaning) = if bit == '1' {
            (colors.success, "ACK")
        } else {
            (colors.error, "NACK")
        };
        let (rect, response) = ui.allocate_exact_size(egui::vec2(9.0, 9.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 1.5, color);
        response.on_hover_text(meaning);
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

    fn on_event_added(&mut self, _event: &Trace, _index: usize, _context: &EventContext) {
        // MessageBox doesn't need to process every event as it arrives
        // It only displays the currently focused event
        // So this can be a no-op
        self.events_len = _context.all_events.len();
    }

    fn on_event_focused(&mut self, event: &Trace, index: usize, _context: &EventContext) {
        // When user navigates to an event, update the displayed message
        self.current_index = index;
        self.current_trace = Some(event.clone());
        self.links = link_lines(event, _context.all_events);
        self.events_len = _context.all_events.len();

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

    fn on_relations_updated(&mut self, indices: &[usize], context: &EventContext) {
        if self.current_trace.is_some()
            && indices.contains(&self.current_index)
            && let Some(trace) = context.all_events.get(self.current_index)
        {
            self.current_trace = Some(trace.clone());
            self.links = link_lines(trace, context.all_events);
        }
    }

    fn on_events_cleared(&mut self) {
        log::debug!("MessageBox: Clearing all state");
        self.current_trace = None;
        self.links.clear();
        self.events_len = 0;
        self.current_index = 0;
        self.save_text.clear();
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
    #![allow(clippy::missing_panics_doc)]
    use super::*;
    use tramex_tools::data::Data;
    use tramex_tools::interface::layer::Layer;

    /// The gNB capture excerpt of the association tests, associated
    fn capture() -> Vec<Trace> {
        let mut data = Data {
            events: super::super::tests::load_log(include_str!("../../../tramex-tools/tests/gnb_feedback.log")),
            ..Data::default()
        };
        data.compute_all_associations(&tramex_tools::interface::association::AssociationRules::new());
        data.events
    }

    fn index_of(events: &[Trace], header: &str) -> usize {
        events
            .iter()
            .position(|t| t.text.as_ref().is_some_and(|text| text[0].contains(header)))
            .unwrap()
    }

    /// (layer, label, ack bits) of a linked trace
    type Shown = (Layer, String, Option<String>);

    /// Kind and targets of each line, `None` for a line still pending / not found
    fn shown(events: &[Trace], header: &str) -> Vec<(LinkKind, Option<Vec<Shown>>)> {
        let index = index_of(events, header);
        link_lines(&events[index], events)
            .into_iter()
            .map(|(kind, links)| {
                let targets = match links {
                    Links::Found(targets) => Some(
                        targets
                            .into_iter()
                            .map(|target| (target.layer, target.label, target.ack))
                            .collect(),
                    ),
                    Links::Pending | Links::NotFound => None,
                };
                (kind, targets)
            })
            .collect()
    }

    #[test]
    fn a_pdsch_shows_what_it_carries_and_its_feedback() {
        let events = capture();
        let lines = shown(&events, "981.10 PDSCH");
        assert_eq!(
            lines.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
            [LinkKind::Carried, LinkKind::ScheduledBy, LinkKind::FeedbackAt]
        );
        assert!(
            lines[0]
                .1
                .as_ref()
                .unwrap()
                .contains(&(Layer::MAC, "LCID:1 len=11 PAD:len=18".into(), None)),
            "{lines:?}"
        );
        assert_eq!(lines[1].1, Some(vec![(Layer::PHY, "PDCCH 981.10".into(), None)]));
        assert_eq!(lines[2].1, Some(vec![(Layer::PHY, "PUCCH 981.18".into(), Some("11".into()))]));
    }

    #[test]
    fn an_ack_row_shows_the_pdsch_it_answers() {
        let events = capture();
        assert_eq!(
            shown(&events, "983.18 PUCCH"),
            [(LinkKind::FeedbackFor, Some(vec![(Layer::PHY, "PDSCH 983.6".into(), None)]))]
        );
    }

    #[test]
    fn a_pdcch_shows_the_data_it_schedules() {
        let events = capture();
        assert_eq!(
            shown(&events, "982.15 PDCCH"),
            [(LinkKind::Schedules, Some(vec![(Layer::PHY, "PUSCH 982.19".into(), None)]))]
        );
        // The PDCCH of this PDSCH is not in the excerpt
        assert!(shown(&events, "987.7 PDSCH").contains(&(LinkKind::ScheduledBy, None)));
    }

    #[test]
    fn a_message_shows_its_carrier_by_name() {
        let events = capture();
        let lines = shown(&events, "Security mode command");
        assert_eq!(lines[0].0, LinkKind::Carrier);
        let carriers = lines[0].1.as_ref().unwrap();
        assert!(
            carriers
                .iter()
                .all(|(layer, label, _)| *layer == Layer::PHY && label.starts_with("PDSCH ")),
            "{lines:?}"
        );
        let mac = shown(&events, "LCID:1 len=11 PAD:len=18");
        assert_eq!(
            mac[0],
            (LinkKind::Carrier, Some(vec![(Layer::PHY, "PDSCH 981.10".into(), None)]))
        );
        let pdsch = index_of(&events, "981.10 PDSCH");
        let rrc = index_of(&events, "Security mode command");
        assert!(
            link_lines(&events[pdsch], &events)
                .iter()
                .any(|(_, links)| matches!(links, Links::Found(targets)
                if targets.iter().any(|t| t.index == rrc && t.label == "Security mode command"))),
            "the PDSCH lists the RRC message by its name"
        );
    }
}
