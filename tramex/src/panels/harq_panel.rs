//! HARQ Panel
//!
//! Displays a chronograph-like timeline of PHY events (PDCCH, PDSCH, PUSCH, PUCCH),
//! colored by HARQ process number, with the UL and DL processes apart. The focused event arrow is highlighted.

use crate::event_system::{EventContext, EventSubscriber, PanelGroup};
use crate::panels::{HfnTracker, LinkKind, NAVIGATE_REQUEST_ID};
use crate::theme::ThemeColors;
use egui::{self, Color32, CursorIcon, Pos2, Rect, Sense, Stroke, Vec2};
use std::collections::BTreeSet;
use tramex_tools::{
    data::{AdditionalInfos, Trace},
    errors::TramexError,
    interface::layer::Layer,
    interface::parser::parser_phy::{PHYChannelData, PHYChannelType},
    interface::types::{Direction, SourceLog},
};

/// Default maximum number of arrows kept in the buffer
pub const DEFAULT_MAX_ARROWS: usize = 100;

/// Colors of the DL HARQ processes 0-15
const DL_HARQ_COLORS: [Color32; 16] = [
    Color32::from_rgb(230, 25, 75),   // 0  Red
    Color32::from_rgb(60, 180, 75),   // 1  Green
    Color32::from_rgb(0, 130, 200),   // 2  Blue
    Color32::from_rgb(255, 178, 29),  // 3  Orange
    Color32::from_rgb(145, 30, 180),  // 4  Purple
    Color32::from_rgb(70, 240, 240),  // 5  Cyan
    Color32::from_rgb(240, 50, 230),  // 6  Magenta
    Color32::from_rgb(210, 245, 60),  // 7  Lime
    Color32::from_rgb(250, 190, 212), // 8  Pink
    Color32::from_rgb(0, 128, 128),   // 9  Teal
    Color32::from_rgb(220, 190, 255), // 10 Lavender
    Color32::from_rgb(170, 110, 40),  // 11 Brown
    Color32::from_rgb(128, 0, 0),     // 12 Maroon
    Color32::from_rgb(170, 255, 195), // 13 Mint
    Color32::from_rgb(128, 128, 0),   // 14 Olive
    Color32::from_rgb(255, 215, 180), // 15 Apricot
];

/// Colors of the UL HARQ processes 0-15, chosen away from the DL ones
const UL_HARQ_COLORS: [Color32; 16] = [
    Color32::from_rgb(135, 15, 255),  // 0 Violet
    Color32::from_rgb(165, 60, 120),  // 1 Plum
    Color32::from_rgb(0, 225, 0),     // 2 Bright green
    Color32::from_rgb(0, 105, 255),   // 3 Azure
    Color32::from_rgb(255, 90, 0),    // 4 Vivid orange
    Color32::from_rgb(255, 0, 150),   // 5 Hot pink
    Color32::from_rgb(255, 135, 120), // 6 Salmon
    Color32::from_rgb(120, 90, 180),  // 7 Slate purple
    Color32::from_rgb(255, 135, 240), // 8 Orchid
    Color32::from_rgb(150, 90, 90),   // 9 Dusty rose
    Color32::from_rgb(180, 210, 105), // 10 Pistachio
    Color32::from_rgb(90, 105, 60),   // 11 Moss
    Color32::from_rgb(240, 195, 105), // 12 Gold
    Color32::from_rgb(15, 195, 240),  // 13 Sky
    Color32::from_rgb(255, 105, 150), // 14 Rose
    Color32::from_rgb(0, 180, 135),   // 15 Emerald
];

/// Way the data of a HARQ process goes
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum HarqWay {
    /// PDSCH data
    Dl,
    /// PUSCH data
    Ul,
}

/// A HARQ process. UL and DL processes are numbered apart: UL 3 and DL 3 have
/// nothing in common.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct HarqProcess {
    /// Way of the data
    way: HarqWay,
    /// Process number
    id: u8,
}

impl HarqProcess {
    /// Process `id` of the data a PDCCH with format `dci` schedules: PUSCH for
    /// `0_x`, PDSCH otherwise. The PDCCH itself is always sent in DL.
    fn scheduled_by(dci: &str, id: u8) -> Self {
        let way = if dci.starts_with('0') { HarqWay::Ul } else { HarqWay::Dl };
        Self { way, id }
    }

    /// Color of the process, different in UL and DL
    fn color(self) -> Color32 {
        let colors = match self.way {
            HarqWay::Dl => &DL_HARQ_COLORS,
            HarqWay::Ul => &UL_HARQ_COLORS,
        };
        colors[usize::from(self.id) % colors.len()]
    }
}

impl std::fmt::Display for HarqProcess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let way = match self.way {
            HarqWay::Ul => "UL",
            HarqWay::Dl => "DL",
        };
        write!(f, "{way} {}", self.id)
    }
}

/// Sort key for chronological ordering: (HFN, frame, slot)
type SfnKey = (u32, u16, u8);

/// Arrow representation for a PHY event with HARQ info
#[derive(Debug, Clone)]
struct HarqArrow {
    /// Index in the trace list
    trace_index: usize,
    /// Direction (UL / DL)
    direction: Direction,
    /// Channel type
    _channel_type: PHYChannelType,
    /// HARQ process (None for PUCCH which has no direct harq id)
    harq: Option<HarqProcess>,
    /// HARQ processes whose data this row acknowledges
    answers: BTreeSet<HarqProcess>,
    /// Label text displayed on the arrow
    label: String,
    /// Whether the gNB and the UE logged different HARQ feedback for this
    /// Merged row
    feedback_mismatch: bool,
    /// Hyper Frame Number (for frame wrap handling)
    hfn: u32,
    /// System Frame Number
    frame: u16,
    /// Slot number within frame
    slot: u8,
}

/// Format helper: display Option<u8> as value or "-"
fn fmt_opt(v: Option<u8>) -> String {
    v.map_or("-".to_string(), |v| v.to_string())
}

/// A CRC verdict as shown on the arrows
fn fmt_crc(ok: bool) -> &'static str {
    if ok { "OK" } else { "KO" }
}

/// What the UE logged about a row of a merged log: its own row, or the `ue_`
/// fields of a Merged row. Empty for ordinary logs.
#[derive(Debug, Default)]
struct UeView<'a> {
    /// Whether the row is the UE's own
    ue_row: bool,
    /// `ue_crc=` of a Merged row
    crc: Option<&'a str>,
    /// `ue_ack=` of a Merged row
    ack: Option<&'a str>,
}

impl<'a> UeView<'a> {
    /// The UE's view of `trace`
    fn of(trace: &'a Trace) -> Self {
        let Some(merged) = trace.merged.as_deref() else {
            return Self::default();
        };
        Self {
            ue_row: merged.node == SourceLog::UE,
            crc: merged.field("ue_crc"),
            ack: merged.field("ue_ack"),
        }
    }

    /// The UE's DL CRC verdict on a PDSCH whose own row logged `crc`, as
    /// ` ue_crc=…`, or nothing
    fn dl_crc(&self, crc: Option<bool>) -> String {
        let verdict = if self.ue_row {
            crc.map(fmt_crc)
        } else {
            self.crc.map(|crc| fmt_crc(crc == "OK"))
        };
        verdict.map_or(String::new(), |verdict| format!(" ue_crc={verdict}"))
    }

    /// The HARQ feedback of a row that logged `ack`, as `ack=…` from the gNB
    /// and `ue_ack=…` from the UE, and whether both exist and differ. `None`
    /// when neither Node logged any.
    fn feedback(&self, ack: Option<&str>) -> Option<(String, bool)> {
        if self.ue_row {
            return ack.map(|ack| (format!("ue_ack={ack}"), false));
        }
        match (ack, self.ack) {
            (Some(gnb), Some(ue)) => Some((format!("ack={gnb} ue_ack={ue}"), gnb != ue)),
            (Some(gnb), None) => Some((format!("ack={gnb}"), false)),
            (None, Some(ue)) => Some((format!("ack=- ue_ack={ue}"), false)),
            (None, None) => None,
        }
    }
}

impl HarqArrow {
    /// Try to create a HarqArrow from a trace, at `index` of `events`
    fn from_trace(trace: &Trace, index: usize, events: &[Trace]) -> Option<Self> {
        let phy = match &trace.additional_infos {
            AdditionalInfos::PHYInfos(info) => info,
            _ => return None,
        };

        // Skip harq=si events (MIB/SIB carry)
        if phy.harq_si {
            return None;
        }

        // Only keep PDCCH, PDSCH, PUSCH, PUCCH
        if !matches!(
            phy.channel_type,
            PHYChannelType::PDCCH | PHYChannelType::PDSCH | PHYChannelType::PUSCH | PHYChannelType::PUCCH
        ) {
            return None;
        }

        let ue = UeView::of(trace);
        let mut feedback_mismatch = false;
        let (harq, label) = match &phy.channel_data {
            PHYChannelData::Pdcch {
                dci,
                harq_process,
                ndi,
                rv_idx,
                ..
            } => {
                // Skip PDCCH without harq_process (e.g. DCI 1_0 for SIB)
                let label = format!(
                    "{}:{} PDCCH dci={} ndi={} rv_idx={}",
                    phy.frame,
                    phy.slot,
                    dci,
                    fmt_opt(*ndi),
                    fmt_opt(*rv_idx)
                );
                (harq_process.map(|id| HarqProcess::scheduled_by(dci, id)), label)
            }
            PHYChannelData::Pdsch { retx, rv_idx, crc, .. } => {
                let label = format!(
                    "{}:{} PDSCH retx={} rv_idx={}{}",
                    phy.frame,
                    phy.slot,
                    fmt_opt(*retx),
                    fmt_opt(*rv_idx),
                    ue.dl_crc(*crc),
                );
                (phy.harq.map(|id| HarqProcess { way: HarqWay::Dl, id }), label)
            }
            PHYChannelData::Pusch {
                retx, rv_idx, crc, ack, ..
            } => {
                // The UL data CRC, apart from the feedback; `ue_crc=` on a UE row
                let crc_key = if ue.ue_row { "ue_crc" } else { "crc" };
                let crc_str = crc.map_or("-", fmt_crc);
                let (feedback, mismatch) = ue.feedback(ack.as_deref()).unwrap_or(("ack=-".to_string(), false));
                feedback_mismatch = mismatch;
                let label = format!(
                    "{}:{} PUSCH retx={} rv_idx={} {}={} {}",
                    phy.frame,
                    phy.slot,
                    fmt_opt(*retx),
                    fmt_opt(*rv_idx),
                    crc_key,
                    crc_str,
                    feedback,
                );
                (phy.harq.map(|id| HarqProcess { way: HarqWay::Ul, id }), label)
            }
            PHYChannelData::Pucch { format, ack, .. } => {
                // Skip PUCCH without HARQ feedback (SR-only, CSI-only)
                let (feedback, mismatch) = ue.feedback(ack.as_deref())?;
                feedback_mismatch = mismatch;
                let label = format!("{}:{} PUCCH format={} {}", phy.frame, phy.slot, fmt_opt(*format), feedback);
                (None, label) // No HARQ process on PUCCH
            }
            PHYChannelData::None => return None,
        };

        Some(HarqArrow {
            trace_index: index,
            direction: phy.direction.clone(),
            _channel_type: phy.channel_type,
            harq,
            answers: answered_processes(trace, events),
            label,
            feedback_mismatch,
            hfn: 0, // Will be set by HarqPanel during insertion
            frame: phy.frame,
            slot: phy.slot,
        })
    }
}

/// HARQ Panel — chronograph-style view of PHY HARQ events
#[derive(serde::Deserialize, serde::Serialize)]
pub struct HarqPanel {
    /// Current focused trace index
    #[serde(skip)]
    current_index: usize,

    /// Rows highlighted as related to the focused trace, with their link to it (see
    /// [`related_rows`])
    #[serde(skip)]
    related: Vec<(LinkKind, usize)>,

    /// Row the view is centred on: the focused trace, or the PHY trace carrying it
    #[serde(skip)]
    focus_row: usize,

    /// Cached arrows
    #[serde(skip)]
    arrows: Vec<HarqArrow>,

    /// Flag to scroll to current arrow on next frame
    should_scroll: bool,

    /// Hyper-frame numbers of the PHY rows, across SFN wraps
    #[serde(skip)]
    hfn_tracker: HfnTracker,

    /// HARQ process currently used to filter the timeline (None = show all).
    /// Toggled by clicking a process in the legend.
    #[serde(skip)]
    filter_harq: Option<HarqProcess>,

    /// Maximum number of arrows kept in the buffer (from Parameters)
    #[serde(skip)]
    max_arrows: usize,
}

impl Default for HarqPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl HarqPanel {
    /// Create a new HARQ panel
    pub fn new() -> Self {
        Self {
            current_index: 0,
            related: Vec::new(),
            focus_row: 0,
            arrows: Vec::new(),
            should_scroll: false,
            hfn_tracker: HfnTracker::default(),
            filter_harq: None,
            max_arrows: DEFAULT_MAX_ARROWS,
        }
    }

    /// Trace index range currently held in the arrow buffer
    fn buffered_range(&self) -> Option<(usize, usize)> {
        let mut iter = self.arrows.iter().map(|a| a.trace_index);
        let first = iter.next()?;
        Some(iter.fold((first, first), |(lo, hi), i| (lo.min(i), hi.max(i))))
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
        let mut arrows: Vec<HarqArrow> = Vec::new();
        let mut i = center;
        loop {
            if let Some(arrow) = HarqArrow::from_trace(&all_events[i], i, all_events) {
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
            if let Some(arrow) = HarqArrow::from_trace(event, j, all_events) {
                arrows.push(arrow);
            }
        }

        // Recompute HFNs sequentially over the new window
        self.hfn_tracker = HfnTracker::default();
        arrows.retain_mut(|arrow| {
            let hfn = self.hfn_tracker.hfn(&all_events[arrow.trace_index]);
            arrow.hfn = hfn.unwrap_or_default();
            hfn.is_some()
        });
        arrows.sort_by_key(|a| (a.hfn, a.frame, a.slot));

        self.arrows = arrows;
    }

    /// Draw the HARQ chronograph
    fn draw_harq(&mut self, ui: &mut egui::Ui) {
        // ── Fixed legend ──
        self.draw_legend(ui);

        let available_width = ui.available_width();
        let arrow_height = 40.0_f32;
        let theme = ThemeColors::get(ui);

        // Calculate UE/BST X positions based on available width
        let padding = available_width * 0.12;
        let ue_x = padding;
        let bst_x = available_width - padding;

        // ── Fixed header: UE / BST labels ──
        let header_rect = ui.allocate_space(Vec2::new(available_width, 30.0)).1;
        let painter = ui.painter();
        painter.text(
            Pos2::new(header_rect.left() + ue_x, header_rect.center().y),
            egui::Align2::CENTER_CENTER,
            "UE",
            egui::FontId::proportional(16.0),
            theme.text,
        );
        painter.text(
            Pos2::new(header_rect.left() + bst_x, header_rect.center().y),
            egui::Align2::CENTER_CENTER,
            "BST",
            egui::FontId::proportional(16.0),
            theme.text,
        );

        ui.separator();

        // Apply HARQ filter (None = show all)
        let displayed = self.displayed();

        // ── Scrollable arrow area ──
        let scroll_height = ui.available_height();
        let mut scroll_area = egui::ScrollArea::vertical().auto_shrink([false, false]);

        if self.should_scroll
            && let Some(pos) = displayed.iter().position(|a| a.trace_index == self.focus_row)
        {
            let arrow_y = pos as f32 * arrow_height;
            let centered = (arrow_y - scroll_height / 2.0).max(0.0);
            scroll_area = scroll_area.vertical_scroll_offset(centered);
        }

        // Set by a click on an arrow row; forwarded to the shared navigate-request
        // memory slot after the closure so the FrontEnd can trigger navigation.
        let mut clicked_index: Option<usize> = None;

        scroll_area.show(ui, |ui| {
            let total_height = (displayed.len() as f32 * arrow_height).max(100.0);
            let (rect, _) = ui.allocate_exact_size(Vec2::new(available_width - 20.0, total_height), Sense::hover());

            let painter = ui.painter();

            // Recalculate X positions relative to scroll area rect
            let ue_x = rect.left() + padding;
            let bst_x = rect.right() - padding;

            // Vertical lifelines
            let line_stroke = Stroke::new(2.0, theme.text_weak);
            painter.line_segment([Pos2::new(ue_x, rect.top()), Pos2::new(ue_x, rect.bottom())], line_stroke);
            painter.line_segment([Pos2::new(bst_x, rect.top()), Pos2::new(bst_x, rect.bottom())], line_stroke);

            // Draw arrows
            for (i, arrow) in displayed.iter().enumerate() {
                let y = rect.top() + (i as f32 * arrow_height) + arrow_height / 2.0;
                let is_current = arrow.trace_index == self.current_index;
                let link = self
                    .related
                    .iter()
                    .find(|(_, row)| !is_current && *row == arrow.trace_index)
                    .map(|(kind, _)| *kind);

                // Clickable row: navigate to this trace when clicked
                let row_rect = Rect::from_min_max(
                    Pos2::new(rect.left(), y - arrow_height / 2.0),
                    Pos2::new(rect.right(), y + arrow_height / 2.0),
                );
                // Id is keyed by row position (not trace_index): arrows are inserted in
                // sorted SFN order (not always appended), so the row at a given screen
                // position can correspond to a different trace between frames. Keying by
                // position keeps the widget Id stable for that rect and avoids egui's
                // "changed id between passes" warning.
                let row_response = ui.interact(row_rect, egui::Id::new("harq_arrow_row").with(i), Sense::click());
                if row_response.clicked() {
                    clicked_index = Some(arrow.trace_index);
                }
                if row_response.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if let Some(link) = link {
                    row_response.on_hover_text_at_pointer(link.to_string());
                }

                // Arrow direction: UL = UE→BST, DL = BST→UE
                let (from_x, to_x) = match arrow.direction {
                    Direction::UL => (ue_x, bst_x),
                    _ => (bst_x, ue_x),
                };

                // Color by HARQ process
                let base_color = arrow.harq.map(HarqProcess::color).unwrap_or(theme.text_weak); // PUCCH: neutral color
                let is_dark = ui.visuals().dark_mode;

                // Every arrow keeps the color of its process.
                // Focused: thick arrow on a highlight bar
                // Related: the same, lighter, with the sign of the link on the side
                let (arrow_width, label_color, highlight) = if is_current {
                    (3.0, theme.text_strong, if is_dark { 0.3 } else { 0.15 })
                } else if link.is_some() {
                    (2.5, theme.text_strong, if is_dark { 0.1 } else { 0.06 })
                } else {
                    (1.5, theme.text, 0.0)
                };
                if highlight > 0.0 {
                    let highlight_rect = Rect::from_min_max(
                        Pos2::new(rect.left(), y - arrow_height / 2.0 + 2.0),
                        Pos2::new(rect.right(), y + arrow_height / 2.0 - 2.0),
                    );
                    painter.rect_filled(highlight_rect, 2.0, base_color.linear_multiply(highlight));
                }
                if let Some(link) = link {
                    painter.text(
                        Pos2::new((bst_x + rect.right()) / 2.0, y),
                        egui::Align2::CENTER_CENTER,
                        link.sign(),
                        egui::FontId::proportional(18.0),
                        theme.text_strong,
                    );
                }

                // Draw arrow line
                painter.line_segment(
                    [Pos2::new(from_x, y), Pos2::new(to_x, y)],
                    Stroke::new(arrow_width, base_color),
                );

                // Arrowhead
                let arrow_size = 8.0;
                let dir = if to_x > from_x { 1.0 } else { -1.0 };
                let tip = Pos2::new(to_x, y);
                let base1 = Pos2::new(to_x - dir * arrow_size, y - arrow_size / 2.0);
                let base2 = Pos2::new(to_x - dir * arrow_size, y + arrow_size / 2.0);
                painter.add(egui::Shape::convex_polygon(vec![tip, base1, base2], base_color, Stroke::NONE));

                // Label text above arrow; a feedback mismatch is marked in the
                // error color unless the arrow is focused
                let text_pos = Pos2::new((from_x + to_x) / 2.0, y - 10.0);
                let mut label = arrow.label.clone();
                let label_color = if arrow.feedback_mismatch {
                    label.push_str(" (mismatch)");
                    if is_current { label_color } else { theme.error }
                } else {
                    label_color
                };
                painter.text(
                    text_pos,
                    egui::Align2::CENTER_CENTER,
                    label,
                    egui::FontId::proportional(12.0),
                    label_color,
                );
            }
        });

        // Forward click-to-navigate request to FrontEnd via shared egui memory
        if let Some(idx) = clicked_index {
            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new(NAVIGATE_REQUEST_ID), idx));
        }

        self.should_scroll = false;
    }

    /// HARQ processes the legend lists, in order: those of the arrows kept, and the
    /// one filtered on, so that its filter can always be cleared
    fn legend_processes(&self) -> BTreeSet<HarqProcess> {
        self.arrows.iter().filter_map(|a| a.harq).chain(self.filter_harq).collect()
    }

    /// Draw a compact HARQ color legend, one row for DL and one for UL. Clicking a
    /// process toggles filtering the timeline to only that process (click again to clear).
    fn draw_legend(&mut self, ui: &mut egui::Ui) {
        let processes = self.legend_processes();
        for (way, name) in [(HarqWay::Dl, "Process DL:"), (HarqWay::Ul, "Process UL:")] {
            ui.horizontal_wrapped(|ui| {
                ui.label(name);
                for process in processes.iter().filter(|process| process.way == way) {
                    self.draw_legend_process(ui, *process);
                }
            });
        }
    }

    /// Draw the legend button of one process
    fn draw_legend_process(&mut self, ui: &mut egui::Ui, process: HarqProcess) {
        let color = process.color();
        let is_active = self.filter_harq == Some(process);
        let is_dimmed = self.filter_harq.is_some() && !is_active;

        let (response, painter) = ui.allocate_painter(Vec2::new(30.0, 16.0), Sense::click());
        let r = response.rect;

        let swatch_color = if is_dimmed { color.linear_multiply(0.3) } else { color };
        painter.rect_filled(r, 3.0, swatch_color);

        // Use theme text color for dark mode compatibility
        let text_color = ui.visuals().strong_text_color();
        painter.text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            process.id.to_string(),
            egui::FontId::proportional(10.0),
            text_color,
        );

        if response.clicked() {
            self.filter_harq = if is_active { None } else { Some(process) };
        }
        if response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            response.on_hover_text(format!("Filter timeline to HARQ {process}"));
        }
    }

    /// Arrows of the process filtered on, with the rows acknowledging its data (every
    /// arrow without a filter)
    fn displayed(&self) -> Vec<&HarqArrow> {
        self.arrows
            .iter()
            .filter(|a| {
                self.filter_harq
                    .is_none_or(|process| a.harq == Some(process) || a.answers.contains(&process))
            })
            .collect()
    }
}

// ── EventSubscriber ──────────────────────────────────────────────────

impl EventSubscriber for HarqPanel {
    fn name(&self) -> &'static str {
        "HARQ"
    }

    fn group(&self) -> PanelGroup {
        PanelGroup::Radio
    }

    fn on_metadata_changed(&mut self, _metadata: &tramex_tools::interface::parse_config::FileMetadata) {}

    fn on_event_added(&mut self, event: &Trace, index: usize, context: &EventContext) {
        if let Some(mut arrow) = HarqArrow::from_trace(event, index, context.all_events) {
            if self.arrows.iter().any(|a| a.trace_index == index) {
                return;
            }

            // Rows with no known radio position are not plotted
            let Some(hfn) = self.hfn_tracker.hfn(event) else {
                return;
            };
            arrow.hfn = hfn;

            // Insert sorted by (hfn, frame, slot)
            let key: SfnKey = (arrow.hfn, arrow.frame, arrow.slot);
            let insert_pos = self
                .arrows
                .iter()
                .position(|a| (a.hfn, a.frame, a.slot) > key)
                .unwrap_or(self.arrows.len());

            self.arrows.insert(insert_pos, arrow);

            // Limit arrow history — drop the oldest half when reaching limit
            if self.arrows.len() >= self.max_arrows {
                self.arrows.drain(0..(self.max_arrows / 2).max(1));
            }
        }
    }

    fn on_event_focused(&mut self, event: &Trace, index: usize, context: &EventContext) {
        self.current_index = index;
        self.should_scroll = true;

        self.related = related_rows(event, index, context.all_events);
        // A non-PHY event is shown through the PHY trace carrying it
        let focus_index = if event.layer == Layer::PHY {
            index
        } else {
            self.related.first().map_or(index, |(_, row)| *row)
        };
        self.focus_row = focus_index;

        // The buffer only keeps max_arrows entries: navigating outside that window
        // (typically backwards to dropped events) requires regenerating the arrows.
        let needs_rebuild = match self.buffered_range() {
            // Backwards out of the window: arrows were dropped, rebuild.
            Some((lo, _)) if focus_index < lo => true,
            // Forwards out of the window: only rebuild if PHY arrows are missing
            // in between (otherwise the buffer already holds the newest arrows).
            Some((_, hi)) if focus_index > hi => context
                .all_events
                .get((hi + 1)..=focus_index.min(context.all_events.len().saturating_sub(1)))
                .is_some_and(|slice| {
                    slice
                        .iter()
                        .enumerate()
                        .any(|(offset, ev)| HarqArrow::from_trace(ev, hi + 1 + offset, context.all_events).is_some())
                }),
            Some(_) => false,
            None => true,
        };
        if needs_rebuild {
            self.rebuild_window(context.all_events, focus_index);
        }
    }

    fn on_relations_updated(&mut self, indices: &[usize], context: &EventContext) {
        for arrow in self.arrows.iter_mut().filter(|a| indices.contains(&a.trace_index)) {
            arrow.answers = answered_processes(&context.all_events[arrow.trace_index], context.all_events);
        }
        if indices.contains(&self.current_index)
            && let Some(event) = context.all_events.get(self.current_index)
        {
            self.related = related_rows(event, self.current_index, context.all_events);
        }
    }

    fn on_events_cleared(&mut self) {
        self.arrows.clear();
        self.current_index = 0;
        self.related.clear();
        self.focus_row = 0;
        self.should_scroll = false;
        self.hfn_tracker = HfnTracker::default();
    }

    fn set_parameters(&mut self, params: &crate::parameters::Parameters) {
        self.max_arrows = params.harq_max_arrows;
        // Shrink the buffer immediately if it now exceeds the new limit
        if self.arrows.len() > self.max_arrows {
            let overflow = self.arrows.len() - self.max_arrows;
            self.arrows.drain(0..overflow);
        }
    }

    fn show_window(&mut self, ctx: &egui::Context, open: &mut bool) -> Result<(), TramexError> {
        egui::Window::new("HARQ")
            .resizable(true)
            .default_width(640.0)
            .default_height(480.0)
            .open(open)
            .show(ctx, |ui| {
                self.draw_harq(ui);
            });
        Ok(())
    }
}

// ── PanelView ────────────────────────────────────────────────────────

impl super::PanelView for HarqPanel {
    fn ui(&mut self, ui: &mut egui::Ui) {
        self.draw_harq(ui);
    }
}

/// DL HARQ processes of the PDSCHs that `trace` acknowledges
fn answered_processes(trace: &Trace, events: &[Trace]) -> BTreeSet<HarqProcess> {
    let answered = trace.relation.feedback_for.get_indices().into_iter().flatten();
    answered
        .filter_map(|index| match &events.get(*index)?.additional_infos {
            AdditionalInfos::PHYInfos(phy) => phy.harq.map(|id| HarqProcess { way: HarqWay::Dl, id }),
            _ => None,
        })
        .collect()
}

/// Rows directly related to `event` (at `index`): for a PHY trace, the data it schedules
/// or its PDCCH, and its HARQ feedback or the PDSCHs it answers; for any other trace,
/// the PHY trace carrying it. Each comes with its link, read from `event`.
fn related_rows(event: &Trace, index: usize, events: &[Trace]) -> Vec<(LinkKind, usize)> {
    if event.layer != Layer::PHY {
        return crate::panels::focus_phy(event, index, events)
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

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;
    use crate::panels::tests::load_merged;

    /// The gNB capture excerpt of the association tests, associated
    fn capture() -> Vec<Trace> {
        let mut data = tramex_tools::data::Data {
            events: crate::panels::tests::load_log(include_str!("../../../tramex-tools/tests/gnb_feedback.log")),
            ..Default::default()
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

    #[test]
    fn a_row_highlights_its_direct_links_only() {
        let events = capture();
        let pdcch = index_of(&events, "981.10 PDCCH");
        let (pdsch, pucch) = (index_of(&events, "981.10 PDSCH"), index_of(&events, "981.18 PUCCH"));
        assert_eq!(
            related_rows(&events[pdcch], pdcch, &events),
            vec![(LinkKind::Schedules, pdsch)]
        );
        assert_eq!(
            related_rows(&events[pdsch], pdsch, &events),
            vec![(LinkKind::ScheduledBy, pdcch), (LinkKind::FeedbackAt, pucch)]
        );
        assert_eq!(
            related_rows(&events[pucch], pucch, &events),
            vec![(LinkKind::FeedbackFor, pdsch)]
        );
    }

    #[test]
    fn a_message_highlights_its_carrier() {
        let events = capture();
        let mac = index_of(&events, "LCID:1 len=11 PAD:len=18");
        assert_eq!(
            related_rows(&events[mac], mac, &events),
            vec![(LinkKind::Carrier, index_of(&events, "981.10 PDSCH"))]
        );
    }

    /// The arrow of the only row of a merged log
    fn arrow(row: &str) -> HarqArrow {
        let events = load_merged(row);
        HarqArrow::from_trace(&events[0], 0, &events).expect("a HARQ arrow")
    }

    #[test]
    fn a_merged_row_shows_both_feedbacks_and_marks_a_mismatch() {
        let arrow = arrow(
            "GNB line=1 ue_line=4 hfn=0 ue_ack=10 | 10:34:51.305 [PHY] UL 019f 01 479f  203.19 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 ack=11 snr=29.2 epre=-90.3\n",
        );
        assert_eq!(arrow.label, "203:19 PUCCH format=1 ack=11 ue_ack=10");
        assert!(arrow.feedback_mismatch);
    }

    #[test]
    fn feedback_the_ue_logged_the_same_is_not_a_mismatch() {
        let arrow = arrow(
            "GNB line=1 ue_line=4 hfn=0 | 10:34:51.305 [PHY] UL 019f 01 479f  203.19 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 ack=11 snr=29.2 epre=-90.3\n",
        );
        assert_eq!(arrow.label, "203:19 PUCCH format=1 ack=11");
        assert!(!arrow.feedback_mismatch);
    }

    #[test]
    fn a_merged_pdsch_shows_the_ue_dl_crc_verdict() {
        let arrow = arrow(
            "GNB line=1 ue_line=4 hfn=0 ue_crc=KO | 10:34:51.342 [PHY] DL 019f 01 479f   208.1 PDSCH: harq=6 prb=0:2 symb=1:13 k1=7 CW0: tb_len=241 mod=8 rv_idx=0 cr=0.91 retx=0\n",
        );
        assert_eq!(arrow.label, "208:1 PDSCH retx=0 rv_idx=0 ue_crc=KO");
    }

    #[test]
    fn a_ue_row_shows_its_own_verdict_and_feedback_as_the_ue() {
        let pdsch = arrow(
            "UE line=4 hfn=0 | 10:34:51.342 [PHY] DL 019f 00 479f   208.1 PDSCH: harq=6 prb=0:2 symb=1:13 CW0: tb_len=241 mod=8 rv_idx=0 cr=0.91 crc=OK snr=32.5\n",
        );
        assert_eq!(pdsch.label, "208:1 PDSCH retx=- rv_idx=0 ue_crc=OK");
        let pucch = arrow(
            "UE line=5 hfn=0 | 10:34:51.305 [PHY] UL 019f 00 479f  203.19 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 ack=10\n",
        );
        assert_eq!(pucch.label, "203:19 PUCCH format=1 ue_ack=10");
        let pusch = arrow(
            "UE line=6 hfn=0 | 10:34:51.349 [PHY] UL 019f 00 479f   208.8 PUSCH: harq=0 prb=3 symb=0:14 CW0: tb_len=141 mod=8 rv_idx=0 crc=OK ack=111\n",
        );
        assert_eq!(pusch.label, "208:8 PUSCH retx=- rv_idx=0 ue_crc=OK ue_ack=111");
    }

    #[test]
    fn an_ordinary_log_row_reads_as_before() {
        let events = crate::panels::tests::load_log(
            "10:34:51.349 [PHY] UL 019f 01 479f   208.8 PUSCH: harq=0 prb=3 symb=0:14 CW0: tb_len=141 mod=8 rv_idx=0 cr=0.92 retx=0 crc=FAIL snr=26.2 epre=-90.2 ta=-0.1 ack=111\n\
             10:34:51.350 [PHY] DL 019f 01 479f   208.9 PDSCH: harq=6 prb=0:2 symb=1:13 CW0: tb_len=241 mod=8 rv_idx=0 cr=0.91 retx=0 crc=OK\n",
        );
        let labels: Vec<String> = events
            .iter()
            .enumerate()
            .filter_map(|(index, event)| HarqArrow::from_trace(event, index, &events))
            .map(|arrow| arrow.label)
            .collect();
        assert_eq!(
            labels,
            vec!["208:8 PUSCH retx=0 rv_idx=0 crc=KO ack=111", "208:9 PDSCH retx=0 rv_idx=0"]
        );
    }

    #[test]
    fn the_ul_data_crc_stays_apart_from_the_feedback() {
        let arrow = arrow(
            "GNB line=1 ue_line=4 hfn=0 ue_ack=101 | 10:34:51.349 [PHY] UL 019f 01 479f   208.8 PUSCH: harq=0 prb=3 symb=0:14 CW0: tb_len=141 mod=8 rv_idx=0 cr=0.92 retx=0 crc=FAIL snr=26.2 epre=-90.2 ta=-0.1 ack=111\n",
        );
        assert_eq!(arrow.label, "208:8 PUSCH retx=0 rv_idx=0 crc=KO ack=111 ue_ack=101");
        assert!(arrow.feedback_mismatch);
    }

    /// A panel holding a DL grant, its PDSCH, an UL grant and its PUSCH, all on process 3
    fn panel_on_process_3() -> HarqPanel {
        let events = crate::panels::tests::load_log(
            "10:34:51.300 [PHY] DL 019f 01 479f   204.5 PDCCH: ss_id=2 cce_index=2 al=2 dci=1_1 k1=4\n\tharq_process=3\n\tndi1=1\n\trv_idx1=0\n\
             10:34:51.301 [PHY] DL 019f 01 479f   204.5 PDSCH: harq=3 prb=0:2 symb=1:13 k1=4 CW0: tb_len=241 mod=8 rv_idx=0 cr=0.91 retx=0\n\
             10:34:51.302 [PHY] DL 019f 01 479f   204.5 PDCCH: ss_id=2 cce_index=14 al=2 dci=0_1 k2=4\n\tharq_process=3\n\tndi=1\n\trv_idx=0\n\
             10:34:51.305 [PHY] UL 019f 01 479f   204.9 PUSCH: harq=3 prb=3 symb=0:14 CW0: tb_len=141 mod=8 rv_idx=0 cr=0.92 retx=0 crc=OK\n",
        );
        let mut panel = HarqPanel::new();
        panel.rebuild_window(&events, 0);
        assert_eq!(panel.arrows.len(), 4);
        panel
    }

    #[test]
    fn the_same_process_number_is_two_processes_in_ul_and_dl() {
        let mut panel = panel_on_process_3();
        let processes: Vec<String> = panel.legend_processes().iter().map(ToString::to_string).collect();
        assert_eq!(processes, ["DL 3", "UL 3"]);

        let mut rows = |way| {
            panel.filter_harq = Some(HarqProcess { way, id: 3 });
            panel.displayed().iter().map(|a| a.trace_index).collect::<Vec<_>>()
        };
        // Each grant goes with the data it schedules, though both PDCCHs are sent in DL
        assert_eq!(rows(HarqWay::Dl), [0, 1]);
        assert_eq!(rows(HarqWay::Ul), [2, 3]);
    }

    #[test]
    fn a_dl_process_is_shown_with_its_acks() {
        let events = capture();
        let mut panel = HarqPanel::new();
        panel.rebuild_window(&events, 0);
        panel.filter_harq = Some(HarqProcess { way: HarqWay::Dl, id: 1 });
        let rows: Vec<usize> = panel.displayed().iter().map(|a| a.trace_index).collect();
        let exchange = ["981.10 PDCCH", "981.10 PDSCH", "981.18 PUCCH"].map(|header| index_of(&events, header));
        assert_eq!(rows, exchange);
    }

    #[test]
    fn every_process_has_its_own_color() {
        let colors: std::collections::HashSet<Color32> = [HarqWay::Dl, HarqWay::Ul]
            .into_iter()
            .flat_map(|way| (0..16).map(move |id| HarqProcess { way, id }.color()))
            .collect();
        assert_eq!(colors.len(), 32);
    }

    #[test]
    fn a_filter_stays_in_the_legend_when_its_process_has_no_arrow() {
        let mut panel = panel_on_process_3();
        let process = HarqProcess { way: HarqWay::Ul, id: 9 };
        panel.filter_harq = Some(process);
        assert!(panel.displayed().is_empty());
        assert!(panel.legend_processes().contains(&process));
    }
}
