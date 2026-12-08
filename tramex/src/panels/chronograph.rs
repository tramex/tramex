//! Chronograph RAN Panel
//!
//! Displays a visual timeline of RRC, NAS, and GTPU message exchanges between UE, BST, and CN

use crate::event_system::{EventContext, EventSubscriber, PanelGroup};
use crate::panels::NAVIGATE_REQUEST_ID;
use crate::theme::{ArrowColors, ThemeColors};
use egui::{self, CursorIcon, Pos2, Rect, Sense, Stroke, Vec2};
use std::collections::BTreeSet;
use tramex_tools::{
    data::{Data, Trace},
    errors::TramexError,
    interface::{
        association::ASSOCIATION_LOOKBACK_WINDOW,
        layer::Layer,
        types::{Direction, SourceLog},
    },
};

/// Hardware element in the chronograph
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(clippy::upper_case_acronyms)]
enum Hardware {
    /// User Equipment
    UE,
    /// Base Station
    BST,
    /// Core Network
    CN,
}

/// Arrow representation for a message exchange
#[derive(Debug, Clone)]
struct MessageArrow {
    /// Index in the trace list
    trace_index: usize,
    /// Source hardware
    from: Hardware,
    /// Destination hardware
    to: Hardware,
    /// Layer type
    layer: Layer,
    /// Capture observer, distinct from the sender of the message.
    observer: Option<SourceLog>,
    /// Message description
    message: String,
    /// Frame:slot of the PHY trace carrying this message, if associated
    frame_slot: Option<String>,
}

impl MessageArrow {
    fn label(&self) -> String {
        super::chronograph_label(self.observer, &self.layer, &self.message, self.frame_slot.as_deref())
    }

    /// Determine arrow direction based on layer and direction
    fn from_trace(trace: &Trace, index: usize, events: &[Trace]) -> Option<Self> {
        let direction = trace.additional_infos.get_direction()?;
        let message = trace.additional_infos.get_message_name()?;
        if trace.layer == Layer::RRC
            && trace
                .enriched
                .as_ref()
                .is_some_and(|info| info.prefix.source == SourceLog::MME)
        {
            return None; // A core-side RRC observation has no reliable UE/BST air-interface endpoints.
        }

        let (from, to) = match trace.layer {
            Layer::RRC => {
                // RRC: UE <-> BST
                match direction {
                    Direction::UL => (Hardware::UE, Hardware::BST),
                    Direction::DL => (Hardware::BST, Hardware::UE),
                    _ => return None,
                }
            }
            Layer::NAS => {
                // NAS: UE <-> CN (direct line, conceptually through BST)
                match direction {
                    Direction::UL => (Hardware::UE, Hardware::CN),
                    Direction::DL => (Hardware::CN, Hardware::UE),
                    _ => return None,
                }
            }
            Layer::NGAP => {
                let source = trace.enriched.as_ref().map_or(SourceLog::ENB, |info| info.prefix.source);
                match (source, direction) {
                    (SourceLog::ENB, Direction::TO) | (SourceLog::MME, Direction::FROM) => (Hardware::BST, Hardware::CN),
                    (SourceLog::ENB, Direction::FROM) | (SourceLog::MME, Direction::TO) => (Hardware::CN, Hardware::BST),
                    _ => return None,
                }
            }
            Layer::GTPU => {
                if trace
                    .enriched
                    .as_ref()
                    .is_some_and(|info| info.prefix.source != SourceLog::ENB)
                {
                    return None;
                }
                match direction {
                    Direction::TO => (Hardware::BST, Hardware::CN),
                    Direction::FROM => (Hardware::CN, Hardware::BST),
                    _ => return None,
                }
            }
            _ => return None, // Other layers are ignored
        };

        Some(MessageArrow {
            trace_index: index,
            from,
            to,
            layer: trace.layer.clone(),
            observer: trace.enriched.as_ref().map(|info| info.prefix.source),
            message,
            frame_slot: crate::panels::phy_frame_slot(trace, events),
        })
    }
}

/// Layer filter selection. `None` means every supported layer is shown.
type LayerFilter = Option<BTreeSet<String>>;

/// Layers that can be displayed and filtered in this chronograph.
const SUPPORTED_LAYERS: [Layer; 4] = [Layer::RRC, Layer::NAS, Layer::NGAP, Layer::GTPU];

/// Return whether an arrow for `layer` should be displayed.
fn layer_enabled(filter: &LayerFilter, layer: &Layer) -> bool {
    filter
        .as_ref()
        .is_none_or(|selected| selected.contains(&format!("{layer:?}")))
}

/// Default maximum number of arrows kept in the buffer
pub const DEFAULT_MAX_ARROWS: usize = 100;

/// Chronograph Panel
#[derive(serde::Deserialize, serde::Serialize)]
pub struct Chronograph {
    /// Current trace index
    #[serde(skip)]
    current_index: usize,

    /// Cached arrows (to avoid regenerating when navigating back)
    #[serde(skip)]
    arrows: Vec<MessageArrow>,

    /// Scroll offset
    scroll_offset: f32,

    /// Flag to trigger scroll on next frame
    should_scroll: bool,

    /// Parent trace index of the current focused trace (if any)
    #[serde(skip)]
    related_parent: Option<Vec<usize>>,

    /// Child trace index of the current focused trace (if any)
    #[serde(skip)]
    related_child: Option<Vec<usize>>,

    /// Layers shown in the timeline. `None` shows all supported layers.
    #[serde(default)]
    layer_filter: LayerFilter,

    /// Maximum number of arrows kept in the buffer (from Parameters)
    #[serde(skip)]
    max_arrows: usize,
}

impl Default for Chronograph {
    fn default() -> Self {
        Self::new()
    }
}

impl Chronograph {
    /// Create a new Chronograph panel
    pub fn new() -> Self {
        Self {
            current_index: 0,
            arrows: Vec::new(),
            scroll_offset: 0.0,
            should_scroll: false,
            related_parent: None,
            related_child: None,
            layer_filter: None,
            max_arrows: DEFAULT_MAX_ARROWS,
        }
    }

    /// Trace index range currently held in the arrow buffer
    fn buffered_range(&self) -> Option<(usize, usize)> {
        Some((self.arrows.first()?.trace_index, self.arrows.last()?.trace_index))
    }

    /// Rebuild the arrow buffer centered on `index`.
    ///
    /// Used when navigating to an event that was dropped from the buffer
    /// (older than `max_arrows` back) so arrows are regenerated on demand.
    fn rebuild_window(&mut self, all_events: &[Trace], index: usize) {
        if all_events.is_empty() {
            return;
        }
        let center = index.min(all_events.len() - 1);
        let half = self.max_arrows / 2;

        // Walk backwards from the focused event until half the buffer is filled
        let mut arrows: Vec<MessageArrow> = Vec::new();
        let mut i = center;
        loop {
            if let Some(arrow) = MessageArrow::from_trace(&all_events[i], i, all_events) {
                arrows.push(arrow);
            }
            if i == 0 || arrows.len() >= half {
                break;
            }
            i -= 1;
        }
        arrows.reverse();

        // Then forwards until the buffer is full
        for (j, event) in all_events.iter().enumerate().skip(center + 1) {
            if arrows.len() >= self.max_arrows {
                break;
            }
            if let Some(arrow) = MessageArrow::from_trace(event, j, all_events) {
                arrows.push(arrow);
            }
        }

        self.arrows = arrows;
    }

    /// Draw layer filter toggles.
    fn draw_layer_filter(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Layers:");
            for layer in SUPPORTED_LAYERS {
                let name = format!("{layer:?}");
                let mut enabled = layer_enabled(&self.layer_filter, &layer);
                if ui.checkbox(&mut enabled, name.clone()).changed() {
                    let mut selected: BTreeSet<String> = self
                        .layer_filter
                        .clone()
                        .unwrap_or_else(|| SUPPORTED_LAYERS.iter().map(|l| format!("{l:?}")).collect());
                    if enabled {
                        selected.insert(name);
                    } else {
                        selected.remove(&name);
                    }
                    self.layer_filter = (selected.len() != SUPPORTED_LAYERS.len()).then_some(selected);
                }
            }
        });
        ui.separator();
    }

    /// Add arrow for current trace if it doesn't exist yet
    fn _add_arrow_for_current(&mut self, data: &Data) {
        let current_idx = data.current_index;

        // Check if we already have an arrow for this index
        if self.arrows.iter().any(|a| a.trace_index == current_idx) {
            log::debug!("Arrow already exists for index {}", current_idx);
            return;
        }

        // Limit to max_arrows arrows - drop the oldest tenth when reaching limit
        if self.arrows.len() >= self.max_arrows {
            let count = (self.max_arrows / 10).max(1);
            log::debug!("Reached maximum of {} arrows, dropping first {}", self.max_arrows, count);
            self.arrows.drain(0..count);
        }

        // Try to create arrow for current trace
        if let Some(trace) = data.events.get(current_idx) {
            if let Some(arrow) = MessageArrow::from_trace(trace, current_idx, &data.events) {
                self.arrows.push(arrow);
                log::debug!("Added arrow for index {}, total now: {}", current_idx, self.arrows.len());
            } else {
                // log::debug!("No arrow created for index {} (layer not supported)", current_idx);
            }
        }
    }

    /// Get X position for a hardware element
    fn get_hardware_x(hardware: Hardware, rect: &Rect) -> f32 {
        let width = rect.width();
        let padding = width * 0.1; // 10% width
        match hardware {
            Hardware::UE => rect.left() + padding,
            Hardware::BST => rect.left() + width * 0.5,
            Hardware::CN => rect.right() - padding,
        }
    }

    /// Draw the chronograph
    fn draw_chronograph(&mut self, ui: &mut egui::Ui) {
        self.draw_layer_filter(ui);
        let available_size = ui.available_size();

        // Use a scroll area for the timeline
        let scroll_area = egui::ScrollArea::vertical().auto_shrink([false, false]);

        // Conditionally scroll to current arrow if flag is set
        let scroll_area = if self.should_scroll {
            if let Some(current_arrow_idx) = self
                .arrows
                .iter()
                .filter(|arrow| layer_enabled(&self.layer_filter, &arrow.layer))
                .position(|arrow| arrow.trace_index == self.current_index)
            {
                let arrow_height = 40.0;
                let header_height = 50.0;
                let arrow_y_position = (current_arrow_idx as f32 * arrow_height) + header_height + 10.0;

                // Center the arrow in the viewport by subtracting half the viewport height
                let viewport_height = available_size.y;
                let centered_offset = (arrow_y_position - viewport_height / 2.0).max(0.0);

                log::debug!(
                    "Chronograph: Scrolling to centered offset {} (arrow at index {})",
                    centered_offset,
                    self.current_index
                );
                scroll_area.vertical_scroll_offset(centered_offset)
            } else {
                scroll_area
            }
        } else {
            scroll_area
        };

        let mut clicked_index = None;
        scroll_area.show(ui, |ui| {
            let displayed: Vec<&MessageArrow> = self
                .arrows
                .iter()
                .filter(|arrow| layer_enabled(&self.layer_filter, &arrow.layer))
                .collect();

            // Reserve space for all arrows + padding
            let arrow_height = 40.0;
            let total_height = displayed.len() as f32 * arrow_height + 100.0;
            let (rect, _response) =
                ui.allocate_exact_size(Vec2::new(available_size.x - 20.0, total_height), egui::Sense::hover());

            let painter = ui.painter();

            // Add padding at the top for headers
            let header_height = 50.0;
            let arrow_start_y = rect.top() + header_height;

            // Draw vertical lines for hardware (starting after header)
            let theme = ThemeColors::get(ui);
            let line_stroke = Stroke::new(2.0, theme.text_weak);

            let ue_x = Self::get_hardware_x(Hardware::UE, &rect);
            let bst_x = Self::get_hardware_x(Hardware::BST, &rect);
            let cn_x = Self::get_hardware_x(Hardware::CN, &rect);

            painter.line_segment([Pos2::new(ue_x, arrow_start_y), Pos2::new(ue_x, rect.bottom())], line_stroke);
            painter.line_segment(
                [Pos2::new(bst_x, arrow_start_y), Pos2::new(bst_x, rect.bottom())],
                line_stroke,
            );
            painter.line_segment([Pos2::new(cn_x, arrow_start_y), Pos2::new(cn_x, rect.bottom())], line_stroke);

            // Draw labels at the top - use theme-aware text color
            let text_color = theme.text;
            painter.text(
                Pos2::new(ue_x, rect.top() + 20.0),
                egui::Align2::CENTER_CENTER,
                "UE",
                egui::FontId::proportional(16.0),
                text_color,
            );
            painter.text(
                Pos2::new(bst_x, rect.top() + 20.0),
                egui::Align2::CENTER_CENTER,
                "BST",
                egui::FontId::proportional(16.0),
                text_color,
            );
            painter.text(
                Pos2::new(cn_x, rect.top() + 20.0),
                egui::Align2::CENTER_CENTER,
                "CN",
                egui::FontId::proportional(16.0),
                text_color,
            );

            // Draw arrows
            let start_y = arrow_start_y + 10.0;
            for (i, arrow) in displayed.iter().enumerate() {
                let y = start_y + (i as f32 * arrow_height);
                let is_current: bool = arrow.trace_index == self.current_index;
                let is_related_parent = self.related_parent.as_ref().is_some_and(|v| v.contains(&arrow.trace_index));
                let is_related_child = self.related_child.as_ref().is_some_and(|v| v.contains(&arrow.trace_index));

                let row_rect = Rect::from_min_max(
                    Pos2::new(rect.left(), y - arrow_height / 2.0),
                    Pos2::new(rect.right(), y + arrow_height / 2.0),
                );
                let row_response = ui.interact(row_rect, egui::Id::new("chronograph_arrow_row").with(i), Sense::click());
                if row_response.clicked() {
                    clicked_index = Some(arrow.trace_index);
                }
                if row_response.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if arrow.observer.is_some()
                    && let Some(slot) = &arrow.frame_slot
                {
                    row_response.on_hover_text(format!("PHY frame:slot {slot}"));
                }

                // Determine arrow color and thickness
                // Current: bright blue, Related (parent/child): lighter blue, Others: theme-aware
                let (arrow_color, arrow_width) = if is_current {
                    (ArrowColors::CURRENT, 3.0) // Blue and thicker for current
                } else if is_related_parent || is_related_child {
                    (ArrowColors::RELATED, 2.5) // Lighter blue for related traces
                } else {
                    (theme.text, 1.5) // Theme-aware for others
                };

                let from_x = Self::get_hardware_x(arrow.from, &rect);
                let to_x = Self::get_hardware_x(arrow.to, &rect);

                // Draw arrow line
                painter.line_segment(
                    [Pos2::new(from_x, y), Pos2::new(to_x, y)],
                    Stroke::new(arrow_width, arrow_color),
                );

                // Draw arrowhead
                let arrow_size = 8.0;
                let direction = if to_x > from_x { 1.0 } else { -1.0 };
                let tip = Pos2::new(to_x, y);
                let base1 = Pos2::new(to_x - direction * arrow_size, y - arrow_size / 2.0);
                let base2 = Pos2::new(to_x - direction * arrow_size, y + arrow_size / 2.0);

                painter.add(egui::Shape::convex_polygon(
                    vec![tip, base1, base2],
                    arrow_color,
                    Stroke::NONE,
                ));

                // Draw message text on top of arrow
                let text = arrow.label();
                let text_pos = Pos2::new((from_x + to_x) / 2.0, y - 10.0);
                painter.text(
                    text_pos,
                    egui::Align2::CENTER_CENTER,
                    text,
                    egui::FontId::proportional(10.0),
                    arrow_color,
                );
            }
        });

        if let Some(index) = clicked_index {
            ui.ctx()
                .data_mut(|data| data.insert_temp(egui::Id::new(NAVIGATE_REQUEST_ID), index));
        }

        // Reset scroll flag after drawing
        self.should_scroll = false;
    }
}

// EventSubscriber implementation for new event system
impl EventSubscriber for Chronograph {
    fn name(&self) -> &'static str {
        "Chronograph RAN"
    }

    fn group(&self) -> PanelGroup {
        PanelGroup::Nas
    }

    fn on_metadata_changed(&mut self, _metadata: &tramex_tools::interface::parse_config::FileMetadata) {}

    fn on_event_added(&mut self, event: &Trace, index: usize, context: &EventContext) {
        // Late associations: a DL trace at the end of a batch only gets its PHY
        // parent once the next batch is processed. Refresh recent arrows that are
        // still missing their carrier's frame:slot.
        if event.enriched.is_none() {
            for arrow in self
                .arrows
                .iter_mut()
                .rev()
                .take_while(|a| a.trace_index + ASSOCIATION_LOOKBACK_WINDOW >= index)
            {
                if arrow.frame_slot.is_none()
                    && let Some(t) = context.all_events.get(arrow.trace_index)
                {
                    arrow.frame_slot = crate::panels::phy_frame_slot(t, context.all_events);
                }
            }
        }

        // When a new event is added, create an arrow for it
        if let Some(arrow) = MessageArrow::from_trace(event, index, context.all_events) {
            // Check if arrow already exists (avoid duplicates when changing filters)
            if self.arrows.iter().any(|a| a.trace_index == index) {
                log::trace!("Chronograph: Arrow for event {} already exists, skipping", index);
                return;
            }

            // Find the correct position to insert based on trace_index
            // This ensures arrows are always in chronological order
            let insert_pos = self
                .arrows
                .iter()
                .position(|a| a.trace_index > index)
                .unwrap_or(self.arrows.len());

            log::trace!(
                "Chronograph: Inserting arrow at position {} for event {} (layer: {:?})",
                insert_pos,
                index,
                event.layer
            );

            self.arrows.insert(insert_pos, arrow);

            // Limit arrow history — drop the oldest half when reaching limit
            if self.arrows.len() >= self.max_arrows {
                self.arrows.drain(0..(self.max_arrows / 2).max(1));
            }
        }
    }

    fn on_event_focused(&mut self, event: &Trace, index: usize, context: &EventContext) {
        // When user navigates to an event, update current index and scroll
        self.current_index = index;
        self.should_scroll = true;

        // The buffer only keeps max_arrows entries: navigating outside that window
        // (typically backwards to dropped events) requires regenerating the arrows.
        let needs_rebuild = match self.buffered_range() {
            // Backwards out of the window: arrows were dropped, rebuild.
            Some((lo, _)) if index < lo => true,
            // Forwards out of the window: only rebuild if arrows are missing in between
            // (otherwise the buffer already holds the newest arrows).
            Some((_, hi)) if index > hi => context
                .all_events
                .get((hi + 1)..=index.min(context.all_events.len().saturating_sub(1)))
                .is_some_and(|slice| {
                    slice
                        .iter()
                        .enumerate()
                        .any(|(offset, ev)| MessageArrow::from_trace(ev, hi + 1 + offset, context.all_events).is_some())
                }),
            Some(_) => false,
            None => true,
        };
        if needs_rebuild {
            self.rebuild_window(context.all_events, index);
        }

        // Update related parent/child indices for highlighting
        self.related_parent = crate::panels::without_phy(event.relation.get_parent_indices(), context.all_events);
        self.related_child = crate::panels::without_phy(event.relation.get_child_indices(), context.all_events);

        log::trace!(
            "Chronograph: Focused on event {}, parent={:?}, child={:?}",
            index,
            self.related_parent,
            self.related_child
        );
    }

    fn on_events_cleared(&mut self) {
        log::debug!("Chronograph: Clearing all arrows");
        self.arrows.clear();
        self.current_index = 0;
        self.scroll_offset = 0.0;
        self.should_scroll = false;
        self.related_parent = None;
        self.related_child = None;
    }

    fn set_parameters(&mut self, params: &crate::parameters::Parameters) {
        self.max_arrows = params.chronograph_max_arrows;
        // Shrink the buffer immediately if it now exceeds the new limit
        if self.arrows.len() > self.max_arrows {
            let overflow = self.arrows.len() - self.max_arrows;
            self.arrows.drain(0..overflow);
        }
    }

    fn show_window(&mut self, ctx: &egui::Context, open: &mut bool) -> Result<(), TramexError> {
        egui::Window::new("Chronograph RAN")
            .resizable(true)
            .default_width(640.0)
            .default_height(480.0)
            .open(open)
            .show(ctx, |ui| {
                self.draw_chronograph(ui);
            });
        Ok(())
    }
}

// PanelView implementation for rendering UI
impl super::PanelView for Chronograph {
    fn ui(&mut self, ui: &mut egui::Ui) {
        // Note: Data is not available here, so we show arrows without it
        // This is fine since EventSubscriber updates the arrows
        self.draw_chronograph(ui);
    }
}

#[cfg(test)]
mod enriched_tests {
    use super::*;
    use crate::panels::enriched_test_utils::{enrich, phy, trace};
    use tramex_tools::data::AdditionalInfos;
    use tramex_tools::interface::parser::parser_gtpu::GTPUInfos;
    use tramex_tools::interface::parser::parser_ngap::NGAPInfos;
    use tramex_tools::interface::parser::parser_phy::{PHYChannelData, PHYChannelType};
    use tramex_tools::interface::types::SourceLog;

    fn ngap(direction: Direction, source: SourceLog) -> Trace {
        let t = trace(
            Layer::NGAP,
            AdditionalInfos::NGAPInfos(NGAPInfos {
                direction,
                message_type: "Initial UE message".to_owned(),
                connection_info: None,
            }),
        );
        enrich(t, source, None)
    }

    #[test]
    fn enriched_ngap_uses_observer_direction_and_gtpu_shows_source() {
        let events = Vec::new();
        let arrow = MessageArrow::from_trace(&ngap(Direction::FROM, SourceLog::MME), 7, &events).unwrap();
        assert_eq!((arrow.from, arrow.to), (Hardware::BST, Hardware::CN));
        assert_eq!(arrow.trace_index, 7);
        assert_eq!(arrow.label(), "[MME] NGAP - Initial UE message");
        let arrow = MessageArrow::from_trace(&ngap(Direction::TO, SourceLog::MME), 8, &events).unwrap();
        assert_eq!((arrow.from, arrow.to), (Hardware::CN, Hardware::BST));

        let unknown = enrich(
            trace(Layer::Other("IMS".to_owned()), AdditionalInfos::None),
            SourceLog::MME,
            None,
        );
        assert!(MessageArrow::from_trace(&unknown, 0, &events).is_none());

        let gtpu = |source| {
            enrich(
                trace(
                    Layer::GTPU,
                    AdditionalInfos::GTPUInfos(GTPUInfos {
                        direction: Direction::TO,
                        message_type: "G-PDU".to_owned(),
                        ..GTPUInfos::default()
                    }),
                ),
                source,
                None,
            )
        };
        assert!(MessageArrow::from_trace(&gtpu(SourceLog::MME), 0, &events).is_none());
        let arrow = MessageArrow::from_trace(&gtpu(SourceLog::ENB), 3, &events).unwrap();
        assert_eq!(arrow.label(), "[GNB] GTPU - G-PDU");
    }

    #[test]
    fn carrier_label_comes_from_saved_relation() {
        let phy = phy(
            PHYChannelType::PDSCH,
            Direction::DL,
            20,
            3,
            PHYChannelData::Pdsch {
                retx: None,
                rv_idx: None,
            },
        );
        let mut rrc = trace(
            Layer::RRC,
            AdditionalInfos::RRCInfos(tramex_tools::interface::parser::parser_rrc::RRCInfos {
                direction: Direction::DL,
                canal: "DCCH".to_owned(),
                canal_msg: "RRC setup".to_owned(),
            }),
        );
        rrc.relation.add_parent(0);
        let events = vec![phy, rrc];
        let arrow = MessageArrow::from_trace(&events[1], 1, &events).unwrap();
        assert_eq!(arrow.frame_slot.as_deref(), Some("20:3"));
        assert_eq!(arrow.label(), "20:3 RRC - RRC setup");
        assert_eq!(arrow.trace_index, 1);
    }
}
