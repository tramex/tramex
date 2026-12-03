//! Chronograph MAC-RLC-PDCP Panel
//!
//! Displays a visual timeline of MAC, RLC, and PDCP message exchanges between UE and BST

use crate::event_system::{EventContext, EventSubscriber, PanelGroup};
use crate::panels::NAVIGATE_REQUEST_ID;
use crate::theme::{ArrowColors, ChannelColors, ThemeColors};
use egui::{self, CursorIcon, PopupAnchor, Pos2, Rect, Stroke, Vec2};
use std::collections::BTreeSet;
use tramex_tools::{
    data::Trace,
    errors::TramexError,
    interface::{layer::Layer, types::Direction},
};

/// Hardware element in the chronograph (only UE and BST for MAC/RLC/PDCP)
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(clippy::upper_case_acronyms)]
enum Hardware {
    /// User Equipment
    UE,
    /// Base Station
    BST,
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
    /// Full message content (direction + raw data)
    message: String,
    /// Channels (SRB/DRB) carried by this trace
    channels: Vec<String>,
    /// Frame:slot of the PHY trace carrying this message, if associated
    frame_slot: Option<String>,
}

impl MessageArrow {
    /// Determine arrow direction based on layer and direction
    fn from_trace(trace: &Trace, index: usize, events: &[Trace]) -> Option<Self> {
        // Only handle MAC, RLC, and PDCP layers
        let layer = match &trace.layer {
            Layer::MAC | Layer::RLC | Layer::PDCP => trace.layer.clone(),
            _ => return None,
        };

        // For MAC/RLC/PDCP, direction is extracted from the raw text
        // Format: "HH:MM:SS.mmm [LAYER] DIR ..."
        let direction = Self::extract_direction_from_text(trace)?;

        let (from, to) = match direction {
            Direction::UL => (Hardware::UE, Hardware::BST),
            Direction::DL => (Hardware::BST, Hardware::UE),
            _ => return None,
        };

        // Extract the full message from raw text (everything after direction)
        let message = Self::extract_message_from_text(trace, &direction);

        Some(MessageArrow {
            trace_index: index,
            from,
            to,
            layer,
            message,
            channels: Self::extract_channels(trace),
            frame_slot: crate::panels::phy_frame_slot(trace, events),
        })
    }

    /// Extract the SRB/DRB channel(s) carried by the trace.
    ///
    /// - RLC/PDCP: the bearer name appears directly in the line (`... DRB1 ...`)
    /// - MAC: every `LCID:N` token is mapped to a channel (a trace can carry several)
    fn extract_channels(trace: &Trace) -> Vec<String> {
        let Some(line) = trace.text.as_ref().and_then(|t| t.first()) else {
            return Vec::new();
        };
        match trace.layer {
            Layer::RLC | Layer::PDCP => line
                .split_whitespace()
                .find(|token| Self::is_bearer_token(token))
                .map(|bearer| vec![bearer.to_string()])
                .unwrap_or_default(),
            Layer::MAC => {
                let mut channels: Vec<String> = line
                    .split_whitespace()
                    .filter_map(|token| token.strip_prefix("LCID:"))
                    .filter_map(|lcid| lcid.parse::<u32>().ok())
                    .filter_map(Self::lcid_to_channel)
                    .map(str::to_string)
                    .collect();
                channels.sort();
                channels.dedup();
                channels
            }
            _ => Vec::new(),
        }
    }

    /// Check if a token looks like a bearer name (`SRB1`, `DRB2`, ...)
    fn is_bearer_token(token: &str) -> bool {
        (token.starts_with("SRB") || token.starts_with("DRB"))
            && token.len() > 3
            && token[3..].chars().all(|c| c.is_ascii_digit())
    }

    /// Map a MAC LCID to its SRB/DRB channel (`0` is not applicable)
    fn lcid_to_channel(lcid: u32) -> Option<&'static str> {
        match lcid {
            1 => Some("SRB0"),
            2 => Some("SRB1"),
            3 => Some("SRB2"),
            4 => Some("SRB3"),
            5 => Some("DRB1"),
            6 => Some("DRB2"),
            7 => Some("DRB3"),
            _ => None,
        }
    }

    /// Extract direction from trace text
    fn extract_direction_from_text(trace: &Trace) -> Option<Direction> {
        // First check if additional_infos has direction
        if let Some(dir) = trace.additional_infos.get_direction() {
            return Some(dir);
        }

        // Otherwise, parse from raw text
        let text = trace.text.as_ref()?;
        let first_line = text.first()?;
        let parts: Vec<&str> = first_line.split_whitespace().collect();

        // Format: "HH:MM:SS.mmm [LAYER] DIR ..."
        if parts.len() >= 3 {
            match parts[2] {
                "UL" => Some(Direction::UL),
                "DL" => Some(Direction::DL),
                _ => None,
            }
        } else {
            None
        }
    }

    /// Extract the message content from trace text
    fn extract_message_from_text(trace: &Trace, direction: &Direction) -> String {
        let dir_str = match direction {
            Direction::UL => "UL",
            Direction::DL => "DL",
            _ => "",
        };

        if let Some(text) = &trace.text
            && let Some(first_line) = text.first()
        {
            // Format: "HH:MM:SS.mmm [LAYER] DIR rest_of_message"
            // We want to extract everything after [LAYER] (including direction)
            let parts: Vec<&str> = first_line.split_whitespace().collect();
            if parts.len() >= 4 {
                // Skip timestamp and layer, take direction + rest
                let msg_parts: Vec<&str> = parts[2..].to_vec();
                return msg_parts.join(" ");
            }
        }

        // Fallback: just show direction and layer
        format!("{} {:?}", dir_str, trace.layer)
    }
}

/// Layer filter selection. `None` means every supported layer is shown.
type LayerFilter = Option<BTreeSet<String>>;

/// Layers that can be displayed and filtered in this chronograph.
const SUPPORTED_LAYERS: [Layer; 3] = [Layer::MAC, Layer::RLC, Layer::PDCP];

/// Return whether an arrow for `layer` should be displayed.
fn layer_enabled(filter: &LayerFilter, layer: &Layer) -> bool {
    filter
        .as_ref()
        .is_none_or(|selected| selected.contains(&format!("{layer:?}")))
}

/// Default maximum number of arrows kept in the buffer
pub const DEFAULT_MAX_ARROWS: usize = 100;

/// Create a label with a background color (same style as the Bearer Status panel)
fn make_label(ui: &mut egui::Ui, label: &str, show: bool, color: egui::Color32) {
    let mut job = egui::text::LayoutJob::default();
    let theme = ThemeColors::get(ui);
    job.append(
        label,
        0.0,
        egui::TextFormat {
            color: if show { ChannelColors::TEXT_ON_COLOR } else { theme.text },
            background: if show { color } else { egui::Color32::TRANSPARENT },
            ..Default::default()
        },
    );
    ui.label(job);
}

/// Chronograph MAC-RLC-PDCP Panel
#[derive(serde::Deserialize, serde::Serialize)]
pub struct ChronographMac {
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

    /// Hovered arrow trace index (for click-to-navigate)
    #[serde(skip)]
    hovered_arrow: Option<usize>,

    /// Layers shown in the timeline. `None` shows all supported layers.
    #[serde(default)]
    layer_filter: LayerFilter,

    /// Maximum number of arrows kept in the buffer (from Parameters)
    #[serde(skip)]
    max_arrows: usize,
}

impl Default for ChronographMac {
    fn default() -> Self {
        Self::new()
    }
}

impl ChronographMac {
    /// Create a new ChronographMac panel
    pub fn new() -> Self {
        Self {
            current_index: 0,
            arrows: Vec::new(),
            scroll_offset: 0.0,
            should_scroll: false,
            related_parent: None,
            related_child: None,
            hovered_arrow: None,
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

    /// Get X position for a hardware element
    fn get_hardware_x(hardware: Hardware, rect: &Rect) -> f32 {
        let width = rect.width();
        let padding = width * 0.15; // 15% padding on each side
        match hardware {
            Hardware::UE => rect.left() + padding,
            Hardware::BST => rect.right() - padding,
        }
    }

    /// Draw the chronograph: layer filters on top, then a horizontal split —
    /// timeline on the left, bearer status on the right.
    fn draw_chronograph(&mut self, ui: &mut egui::Ui) {
        self.draw_layer_filter(ui);

        egui::Panel::right(egui::Id::new("chronograph_mac_bearers"))
            .default_size(120.0)
            .max_size(200.0)
            .resizable(true)
            .show_inside(ui, |ui| {
                self.draw_bearer_column(ui);
            });
        egui::CentralPanel::default().show_inside(ui, |ui| {
            self.draw_timeline(ui);
        });
    }

    /// Draw the bearer status column (right side): which SRB/DRB channels are
    /// used by the focused trace, styled like the Bearer Status panel.
    fn draw_bearer_column(&mut self, ui: &mut egui::Ui) {
        let focused = self.arrows.iter().find(|a| a.trace_index == self.current_index);
        let is_active = |name: &str| focused.is_some_and(|a| a.channels.iter().any(|c| c == name));

        ui.add_space(5.0);
        ui.label(egui::RichText::new("CHANNELS").size(12.0).strong());
        ui.add_space(8.0);

        ui.horizontal(|ui| {
            // SRB column (signaling)
            ui.vertical(|ui| {
                ui.label(egui::RichText::new("SRB").size(11.0).strong());
                for name in ["SRB3", "SRB2", "SRB1", "SRB0"] {
                    ui.add_space(4.0);
                    make_label(ui, name, is_active(name), ChannelColors::ORANGE);
                }
            });

            ui.separator();

            // DRB column (traffic)
            ui.vertical(|ui| {
                ui.label(egui::RichText::new("DRB").size(11.0).strong());
                for name in ["DRB3", "DRB2", "DRB1"] {
                    ui.add_space(4.0);
                    make_label(ui, name, is_active(name), ChannelColors::GREEN);
                }
            });
        });
    }

    /// Draw the timeline of arrows (left side)
    fn draw_timeline(&mut self, ui: &mut egui::Ui) {
        let available_size = ui.available_size();

        // Use a scroll area for the timeline
        let scroll_area = egui::ScrollArea::vertical().auto_shrink([false, false]);

        // Conditionally scroll to current arrow if flag is set
        let scroll_area = if self.should_scroll {
            if let Some(current_arrow_idx) = self
                .arrows
                .iter()
                .filter(|arrow| layer_enabled(&self.layer_filter, &arrow.layer))
                .position(|a| a.trace_index == self.current_index)
            {
                let arrow_height = 40.0;
                let header_height = 50.0;
                let arrow_y_position = (current_arrow_idx as f32 * arrow_height) + header_height + 10.0;

                // Center the arrow in the viewport by subtracting half the viewport height
                let viewport_height = available_size.y;
                let centered_offset = (arrow_y_position - viewport_height / 2.0).max(0.0);

                log::debug!(
                    "ChronographMac: Scrolling to centered offset {} (arrow at index {})",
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

        // Reset hovered arrow before drawing
        self.hovered_arrow = None;

        scroll_area.show(ui, |ui| {
            let displayed: Vec<&MessageArrow> = self
                .arrows
                .iter()
                .filter(|arrow| layer_enabled(&self.layer_filter, &arrow.layer))
                .collect();

            // Reserve space for all arrows + padding
            let arrow_height = 40.0;
            let total_height = displayed.len() as f32 * arrow_height + 100.0;
            let (rect, response) =
                ui.allocate_exact_size(Vec2::new(available_size.x - 20.0, total_height), egui::Sense::click());

            let painter = ui.painter();

            // Add padding at the top for headers
            let header_height = 50.0;
            let arrow_start_y = rect.top() + header_height;

            // Draw vertical lines for hardware (starting after header)
            let theme = ThemeColors::get(ui);
            let line_stroke = Stroke::new(2.0, theme.text_weak);

            let ue_x = Self::get_hardware_x(Hardware::UE, &rect);
            let bst_x = Self::get_hardware_x(Hardware::BST, &rect);

            painter.line_segment([Pos2::new(ue_x, arrow_start_y), Pos2::new(ue_x, rect.bottom())], line_stroke);
            painter.line_segment(
                [Pos2::new(bst_x, arrow_start_y), Pos2::new(bst_x, rect.bottom())],
                line_stroke,
            );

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

            // Get mouse position for hover detection. `hover_pos` is layer-aware:
            // it returns None when the pointer is outside the panel or above a
            // window that covers it, so hover/click never triggers off-panel.
            let mouse_pos = response.hover_pos();

            // Draw arrows
            let start_y = arrow_start_y + 10.0;
            for (i, arrow) in displayed.iter().enumerate() {
                let y = start_y + (i as f32 * arrow_height);
                let is_current: bool = arrow.trace_index == self.current_index;
                let is_related_parent = self.related_parent.as_ref().is_some_and(|v| v.contains(&arrow.trace_index));
                let is_related_child = self.related_child.as_ref().is_some_and(|v| v.contains(&arrow.trace_index));

                let from_x = Self::get_hardware_x(arrow.from, &rect);
                let to_x = Self::get_hardware_x(arrow.to, &rect);

                // Check if mouse is hovering over this arrow
                let arrow_rect = Rect::from_min_max(
                    Pos2::new(from_x.min(to_x) - 10.0, y - 15.0),
                    Pos2::new(from_x.max(to_x) + 10.0, y + 15.0),
                );
                let is_hovered = mouse_pos.is_some_and(|pos| arrow_rect.contains(pos));

                if is_hovered {
                    self.hovered_arrow = Some(arrow.trace_index);
                }

                // Determine arrow color and thickness
                // Current: bright blue, Related (parent/child): lighter blue, Hovered: highlight, Others: theme-aware
                let (arrow_color, arrow_width) = if is_current {
                    (ArrowColors::CURRENT, 3.0) // Blue and thicker for current
                } else if is_hovered {
                    (ArrowColors::CURRENT, 2.5) // Highlight on hover
                } else if is_related_parent || is_related_child {
                    (ArrowColors::RELATED, 2.5) // Lighter blue for related traces
                } else {
                    (theme.text, 1.5) // Theme-aware for others
                };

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
                // Format: "frame:slot LAYER - message" (frame:slot only when the PHY carrier is known)
                let text = match &arrow.frame_slot {
                    Some(fs) => format!("{} {:?} - {}", fs, arrow.layer, arrow.message),
                    None => format!("{:?} - {}", arrow.layer, arrow.message),
                };
                let text_pos = Pos2::new((from_x + to_x) / 2.0, y - 10.0);

                // Truncate text if too long
                let max_chars = 60;
                let display_text = if text.len() > max_chars {
                    format!("{}...", &text[..max_chars])
                } else {
                    text
                };

                painter.text(
                    text_pos,
                    egui::Align2::CENTER_CENTER,
                    display_text,
                    egui::FontId::proportional(10.0),
                    arrow_color,
                );
            }

            // Handle hover cursor and click-to-navigate
            if let Some(hovered_trace_index) = self.hovered_arrow
                && let Some(arrow) = self.arrows.iter().find(|arrow| arrow.trace_index == hovered_trace_index)
            {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);

                // Show tooltip with full message
                egui::Tooltip::always_open(
                    ui.ctx().clone(),
                    ui.layer_id(),
                    egui::Id::new("chronograph_mac_tooltip"),
                    PopupAnchor::Pointer,
                )
                .at_pointer()
                .show(|ui| {
                    ui.label(egui::RichText::new(format!("{:?}", arrow.layer)).strong());
                    ui.label(&arrow.message);
                    ui.label(egui::RichText::new("Click to navigate").small().weak());
                });

                // Handle click
                if response.clicked() {
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(egui::Id::new(NAVIGATE_REQUEST_ID), hovered_trace_index));
                    log::debug!("ChronographMac: Click-to-navigate to trace {}", hovered_trace_index);
                }
            }
        });

        // Reset scroll flag after drawing
        self.should_scroll = false;
    }
}

// EventSubscriber implementation for new event system
impl EventSubscriber for ChronographMac {
    fn name(&self) -> &'static str {
        "Chronograph MAC-RLC-PDCP"
    }
    fn group(&self) -> PanelGroup {
        PanelGroup::Radio
    }
    fn on_metadata_changed(&mut self, _metadata: &tramex_tools::interface::parse_config::FileMetadata) {}

    fn on_associations_updated(&mut self, indices: &[usize], context: &EventContext) {
        for &index in indices {
            if let Ok(position) = self.arrows.binary_search_by_key(&index, |arrow| arrow.trace_index)
                && let Some(event) = context.all_events.get(index)
            {
                self.arrows[position].frame_slot = crate::panels::phy_frame_slot(event, context.all_events);
            }
        }
    }

    fn on_event_added(&mut self, event: &Trace, index: usize, context: &EventContext) {
        // When a new event is added, create an arrow for it
        if let Some(arrow) = MessageArrow::from_trace(event, index, context.all_events) {
            // Check if arrow already exists (avoid duplicates when changing filters)
            if self.arrows.iter().any(|a| a.trace_index == index) {
                log::trace!("ChronographMac: Arrow for event {} already exists, skipping", index);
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
                "ChronographMac: Inserting arrow at position {} for event {} (layer: {:?})",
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
            "ChronographMac: Focused on event {}, parent={:?}, child={:?}",
            index,
            self.related_parent,
            self.related_child
        );
    }

    fn on_events_cleared(&mut self) {
        log::debug!("ChronographMac: Clearing all arrows");
        self.arrows.clear();
        self.current_index = 0;
        self.scroll_offset = 0.0;
        self.should_scroll = false;
        self.related_parent = None;
        self.related_child = None;
        self.hovered_arrow = None;
    }

    fn set_parameters(&mut self, params: &crate::parameters::Parameters) {
        self.max_arrows = params.chronograph_mac_max_arrows;
        // Shrink the buffer immediately if it now exceeds the new limit
        if self.arrows.len() > self.max_arrows {
            let overflow = self.arrows.len() - self.max_arrows;
            self.arrows.drain(0..overflow);
        }
    }

    fn show_window(&mut self, ctx: &egui::Context, open: &mut bool) -> Result<(), TramexError> {
        egui::Window::new("Chronograph MAC-RLC-PDCP")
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
impl super::PanelView for ChronographMac {
    fn ui(&mut self, ui: &mut egui::Ui) {
        self.draw_chronograph(ui);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;
    use crate::event_system::EventStore;
    use tramex_tools::interface::association::AssociationRules;
    use tramex_tools::interface::layer::Layers;
    use tramex_tools::interface::parse_config::FileMetadata;
    use tramex_tools::interface::parser::{FileParser, parser_basic::BasicParser, parser_phy::PHYParser};

    #[test]
    fn late_phy_parent_refreshes_a_buffered_arrow_beyond_32_traces() {
        let mac =
            BasicParser::parse_with_layer(&["10:32:34.714 [MAC] DL 0001 01 LCID:4 len=58".into()], Layer::MAC).unwrap();
        let filler = BasicParser::parse_with_layer(&["10:32:34.714 [SDAP] DL 0001 01 data".into()], Layer::SDAP).unwrap();
        let phy =
            PHYParser::parse(&["10:32:34.715 [PHY] DL 0001 01 4601 431.16 PDSCH: harq=0 prb=50 symb=1:13".into()]).unwrap();
        let mut store = EventStore::new();
        let rules = AssociationRules::with_windows(10, 64);
        let layers = Layers::default();
        let metadata = FileMetadata::default();
        let mut chronograph = ChronographMac::new();
        store.add_events(vec![mac]);
        store.add_events(vec![filler; 39]);
        assert!(store.update_associations(&rules, 0).is_empty());
        let context = EventContext {
            all_events: store.events(),
            current_index: 0,
            layers: &layers,
            metadata: &metadata,
        };
        chronograph.on_event_added(&store.events()[0], 0, &context);
        assert_eq!(chronograph.arrows[0].frame_slot, None);

        let batch = store.add_events(vec![phy]);
        assert_eq!(batch.start, 40);
        let updated = store.update_associations(&rules, batch.start);
        assert_eq!(updated, [0]);
        let context = EventContext {
            all_events: store.events(),
            current_index: 0,
            layers: &layers,
            metadata: &metadata,
        };
        chronograph.on_event_added(&store.events()[40], 40, &context);
        chronograph.on_associations_updated(&updated, &context);
        assert_eq!(chronograph.arrows[0].frame_slot.as_deref(), Some("431:16"));
        assert!(store.update_associations(&rules, batch.start).is_empty());
    }
}
