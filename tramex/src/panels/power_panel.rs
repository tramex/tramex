//! Power Panel
//!
//! Displays four point graphs sharing the same SFN (System Frame Number) X axis,
//! built from the measurements logged on PHY traces by the receiver of each
//! channel: the gNB on PUSCH / PUCCH, the UE on PDSCH / PDCCH. The metrics are
//! EPRE (energy per resource element), SNR, TA (timing advance) and CSI.
//!
//! Only points are drawn (no lines) since events do not arrive in SFN order.
//! The X axis shows a window of frames which is re-centered on the focused event.

use crate::event_system::{EventContext, EventSubscriber, PanelGroup};
use crate::panels::resources_blocks::ResourceType;
use crate::panels::{HfnTracker, NAVIGATE_REQUEST_ID};
use crate::theme::ThemeColors;
use egui::{self, Color32, CursorIcon, PopupAnchor, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use tramex_tools::{
    data::{AdditionalInfos, Trace},
    errors::TramexError,
    interface::parser::parser_phy::{Measurements, PHYChannelType},
    interface::types::SourceLog,
};

/// Number of frames per hyper frame
const FRAMES_PER_HFN: usize = 1024;

/// Slots per frame until the header gives the numerology (2 slots/subframe × 10 subframes)
const DEFAULT_SLOTS_PER_FRAME: usize = 20;

/// Default X window size in frames (1 frame = 10ms)
const DEFAULT_WINDOW_FRAMES: u16 = 50;

/// Width reserved on the left for Y axis labels
const Y_LABEL_WIDTH: f32 = 56.0;

/// Height reserved at the bottom for X axis labels
const X_LABEL_HEIGHT: f32 = 28.0;

/// Height of each graph title row
const GRAPH_TITLE_HEIGHT: f32 = 18.0;

/// Radius of a plotted point
const POINT_RADIUS: f32 = 3.0;

/// Max squared distance (px²) between the pointer and a point for hovering
const HOVER_DIST_SQ: f32 = 8.0 * 8.0;

/// Tooltip anchor
const TOOLTIP_ANCHOR: PopupAnchor = PopupAnchor::Pointer;

/// Compute the absolute slot index of a (hfn, frame, slot) triplet
fn global_slot(hfn: u32, frame: u16, slot: u8, slots_per_frame: usize) -> usize {
    (hfn as usize * FRAMES_PER_HFN + frame as usize) * slots_per_frame + slot as usize
}

/// A measurement sample extracted from a PUSCH, PUCCH, PDSCH or PDCCH trace
#[derive(Debug, Clone)]
struct PowerSample {
    /// Index in the trace list
    trace_index: usize,
    /// Channel type (PUSCH or PUCCH)
    channel_type: PHYChannelType,
    /// Hyper Frame Number (for frame wrap handling)
    hfn: u32,
    /// Absolute slot index, with the cell's slots per frame
    slot_index: usize,
    /// System Frame Number
    frame: u16,
    /// Slot number within frame
    slot: u8,
    /// Parsed measurements
    measurements: Measurements,
}

impl PowerSample {
    /// Try to create a sample from a PHY trace with at least one measurement,
    /// as the receiver of its channel measured it: the gNB for PUSCH / PUCCH,
    /// the UE for PDSCH / PDCCH. In a merged log, values logged by the sending
    /// Node are left out, and a Merged downlink row is plotted with the UE's
    /// `ue_` values.
    fn from_trace(trace: &Trace, index: usize) -> Option<Self> {
        let AdditionalInfos::PHYInfos(phy) = &trace.additional_infos else {
            return None;
        };
        let own = phy.channel_data.measurements()?;
        let uplink = matches!(phy.channel_type, PHYChannelType::PUSCH | PHYChannelType::PUCCH);
        let receiver = if uplink { SourceLog::ENB } else { SourceLog::UE };
        let measurements = match trace.merged.as_deref() {
            // An ordinary log: each Node logs measurements only for what it receives
            None => own.clone(),
            Some(merged) if merged.node == receiver => own.clone(),
            Some(merged) if merged.counterpart.is_some_and(|(node, _)| node == receiver) => {
                Measurements::from_fields(|key| merged.field(&format!("ue_{key}")).map(str::to_string))
            }
            Some(_) => return None,
        };
        if measurements == Measurements::default() {
            return None;
        }
        Some(Self {
            trace_index: index,
            channel_type: phy.channel_type,
            hfn: 0, // Set by PowerPanel during insertion
            slot_index: 0,
            frame: phy.frame,
            slot: phy.slot,
            measurements,
        })
    }

    /// Absolute slot index of this sample
    fn global_slot(&self) -> usize {
        self.slot_index
    }
}

/// Which measurement a graph displays
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Metric {
    /// Energy Per Resource Element
    Epre,
    /// Signal-to-Noise Ratio
    Snr,
    /// Timing Advance
    Ta,
    /// Channel State Information
    Csi,
}

impl Metric {
    /// All metrics, in display order (top to bottom)
    const ALL: [Metric; 4] = [Metric::Epre, Metric::Snr, Metric::Ta, Metric::Csi];

    /// Graph title
    fn title(self) -> &'static str {
        match self {
            Metric::Epre => "EPRE (dB)",
            Metric::Snr => "SNR (dB)",
            Metric::Ta => "Timing Advance (µs)",
            Metric::Csi => "CSI",
        }
    }

    /// Extract the metric value from measurements
    fn value(self, m: &Measurements) -> Option<f64> {
        match self {
            Metric::Epre => m.epre.map(f64::from),
            Metric::Snr => m.snr.map(f64::from),
            Metric::Ta => m.ta.map(f64::from),
            Metric::Csi => m.csi.map(f64::from),
        }
    }

    /// Minimum Y span so that flat data is not zoomed into noise
    fn min_span(self) -> f64 {
        match self {
            Metric::Epre | Metric::Snr => 2.0,
            Metric::Ta => 1.0,
            Metric::Csi => 2.0,
        }
    }

    /// Format a value for axis labels / tooltips
    fn format(self, v: f64) -> String {
        match self {
            Metric::Epre | Metric::Snr | Metric::Ta => format!("{v:.1}"),
            Metric::Csi => format!("{v:.0}"),
        }
    }
}

/// Default of a channel toggle: shown
fn shown() -> bool {
    true
}

/// Power Panel — EPRE / SNR / TA / CSI point graphs over SFN
#[derive(serde::Deserialize, serde::Serialize)]
pub struct PowerPanel {
    /// Samples, sorted by absolute slot index
    #[serde(skip)]
    samples: Vec<PowerSample>,

    /// Start of the X window as absolute slot index
    #[serde(skip)]
    start_slot: usize,

    /// X window size in frames
    window_frames: u16,

    /// Show PUSCH samples
    show_pusch: bool,

    /// Show PUCCH samples
    show_pucch: bool,

    /// Show PDSCH samples
    #[serde(default = "shown")]
    show_pdsch: bool,

    /// Show PDCCH samples
    #[serde(default = "shown")]
    show_pdcch: bool,

    /// Currently focused trace index (for highlight)
    #[serde(skip)]
    focused_trace_index: Option<usize>,

    /// Hyper-frame numbers of the PHY rows, across SFN wraps
    #[serde(skip)]
    hfn_tracker: HfnTracker,

    /// Slots per frame of the cell, from its numerology
    #[serde(skip)]
    slots_per_frame: usize,

    /// Sub-slot drag remainder, so slow drags still pan
    #[serde(skip)]
    drag_remainder: f32,
}

impl Default for PowerPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl PowerPanel {
    /// Create a new Power panel
    pub fn new() -> Self {
        Self {
            samples: Vec::new(),
            start_slot: 0,
            window_frames: DEFAULT_WINDOW_FRAMES,
            show_pusch: true,
            show_pucch: true,
            show_pdsch: true,
            show_pdcch: true,
            focused_trace_index: None,
            hfn_tracker: HfnTracker::default(),
            slots_per_frame: DEFAULT_SLOTS_PER_FRAME,
            drag_remainder: 0.0,
        }
    }

    /// Total number of slots in the display window
    fn window_total_slots(&self) -> usize {
        self.window_frames.max(1) as usize * self.slots_per_frame
    }

    /// HFN of the focused PHY row `trace` (index `trace_index`) at `frame`: its
    /// sample's when it has one, otherwise as [`crate::panels::focus_hfn`] finds it
    fn hfn_for(&self, trace: &Trace, trace_index: usize, frame: u16) -> u32 {
        if let Some(sample) = self.samples.iter().find(|s| s.trace_index == trace_index) {
            return sample.hfn;
        }
        let nearest = self
            .samples
            .iter()
            .min_by_key(|s| s.trace_index.abs_diff(trace_index))
            .map(|s| (s.hfn, s.frame));
        crate::panels::focus_hfn(trace, frame, nearest).unwrap_or(self.hfn_tracker.latest().0)
    }

    /// Center the X window on an absolute slot index
    fn center_on(&mut self, slot: usize) {
        self.start_slot = slot.saturating_sub(self.window_total_slots() / 2);
    }

    /// Shift the X window by a signed number of slots
    fn shift_slots(&mut self, delta: isize) {
        self.start_slot = (self.start_slot as isize + delta).max(0) as usize;
    }

    /// Point color for a channel type
    fn channel_color(channel: PHYChannelType, is_dark: bool) -> Color32 {
        match channel {
            PHYChannelType::PUCCH => ResourceType::Pucch.color(is_dark),
            PHYChannelType::PDSCH => ResourceType::Pdsch.color(is_dark),
            PHYChannelType::PDCCH => ResourceType::Pdcch.color(is_dark),
            _ => ResourceType::Pusch.color(is_dark),
        }
    }

    /// Whether a sample passes the channel filter
    fn is_shown(&self, sample: &PowerSample) -> bool {
        match sample.channel_type {
            PHYChannelType::PUSCH => self.show_pusch,
            PHYChannelType::PUCCH => self.show_pucch,
            PHYChannelType::PDSCH => self.show_pdsch,
            PHYChannelType::PDCCH => self.show_pdcch,
            _ => false,
        }
    }

    /// Control bar: navigation, window size, channel filter
    fn draw_controls(&mut self, ui: &mut egui::Ui) {
        let is_dark = ui.visuals().dark_mode;
        ui.horizontal_wrapped(|ui| {
            ui.label("Window (frames):");
            ui.add(egui::Slider::new(&mut self.window_frames, 5..=500).logarithmic(true));

            ui.separator();

            let spf = self.slots_per_frame as isize;
            if ui.button("◀◀").clicked() {
                self.shift_slots(-spf);
            }
            let sf = self.start_slot / self.slots_per_frame % FRAMES_PER_HFN;
            let ef = (self.start_slot + self.window_total_slots() - 1) / self.slots_per_frame % FRAMES_PER_HFN;
            ui.label(format!("Frames {}-{}", sf, ef));
            if ui.button("▶▶").clicked() {
                self.shift_slots(spf);
            }

            ui.separator();

            for (label, rt, flag) in [
                ("PUSCH", ResourceType::Pusch, &mut self.show_pusch),
                ("PUCCH", ResourceType::Pucch, &mut self.show_pucch),
                ("PDSCH", ResourceType::Pdsch, &mut self.show_pdsch),
                ("PDCCH", ResourceType::Pdcch, &mut self.show_pdcch),
            ] {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(10.0, 10.0), Sense::hover());
                let color = if *flag {
                    rt.color(is_dark)
                } else {
                    rt.color(is_dark).linear_multiply(0.3)
                };
                ui.painter().rect_filled(rect, 2.0, color);
                ui.checkbox(flag, egui::RichText::new(label).small());
            }
        });
    }

    /// Draw the graphs, one per metric
    fn draw_power(&mut self, ui: &mut egui::Ui) {
        self.draw_controls(ui);
        ui.separator();
        let spf = self.slots_per_frame;

        let theme = ThemeColors::get(ui);
        let is_dark = ui.visuals().dark_mode;
        let available = ui.available_size();
        if available.x < Y_LABEL_WIDTH + 40.0
            || available.y < X_LABEL_HEIGHT + Metric::ALL.len() as f32 * (GRAPH_TITLE_HEIGHT + 20.0)
        {
            return;
        }

        let (rect, response) = ui.allocate_exact_size(available, Sense::click_and_drag());
        let painter = ui.painter_at(rect);

        let plot_left = rect.left() + Y_LABEL_WIDTH;
        let plot_right = rect.right() - 8.0;
        let plot_width = plot_right - plot_left;
        let plots_top = rect.top();
        let plots_bottom = rect.bottom() - X_LABEL_HEIGHT;
        let graph_height = (plots_bottom - plots_top) / Metric::ALL.len() as f32;

        // Drag to pan the window
        if response.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            let window_slots = self.window_total_slots() as f32;
            let delta = -response.drag_delta().x / plot_width * window_slots + self.drag_remainder;
            let whole = delta.trunc();
            self.drag_remainder = delta - whole;
            self.shift_slots(whole as isize);
        }

        let start_slot = self.start_slot;
        let window_slots = self.window_total_slots();
        let end_slot = start_slot + window_slots;
        let x_of = |g: usize| -> f32 { plot_left + (g - start_slot) as f32 / window_slots as f32 * plot_width };

        // Visible samples (list is sorted by absolute slot)
        let lo = self.samples.partition_point(|s| s.global_slot() < start_slot);
        let hi = self.samples.partition_point(|s| s.global_slot() < end_slot);
        let visible: Vec<&PowerSample> = self.samples[lo..hi].iter().filter(|s| self.is_shown(s)).collect();

        // Focused sample X position (if it is visible)
        let focused_x = self
            .focused_trace_index
            .and_then(|idx| visible.iter().find(|s| s.trace_index == idx))
            .map(|s| x_of(s.global_slot()));

        // Frame boundaries within the window, shared by every graph and the X axis
        let first_boundary = start_slot.div_ceil(spf) * spf;
        let boundaries: Vec<usize> = (first_boundary..end_slot).step_by(spf).collect();

        let pointer_pos = response.hover_pos();
        let mut hovered: Option<(&PowerSample, Metric)> = None;
        let mut hovered_dist_sq = HOVER_DIST_SQ;

        for (i, metric) in Metric::ALL.iter().copied().enumerate() {
            let top = plots_top + i as f32 * graph_height;
            let graph_rect = Rect::from_min_max(
                Pos2::new(plot_left, top + GRAPH_TITLE_HEIGHT),
                Pos2::new(plot_right, top + graph_height - 6.0),
            );

            painter.text(
                Pos2::new(plot_left + 4.0, top + GRAPH_TITLE_HEIGHT / 2.0),
                egui::Align2::LEFT_CENTER,
                metric.title(),
                egui::FontId::proportional(12.0),
                theme.text_strong,
            );
            painter.rect_stroke(graph_rect, 2.0, Stroke::new(1.0, theme.line_medium), StrokeKind::Inside);

            // Vertical frame boundaries
            for &g in &boundaries {
                let x = x_of(g);
                let is_hfn_boundary = (g / spf).is_multiple_of(FRAMES_PER_HFN);
                let color = if is_hfn_boundary {
                    theme.line_strong
                } else {
                    theme.line_small
                };
                painter.line_segment(
                    [Pos2::new(x, graph_rect.top()), Pos2::new(x, graph_rect.bottom())],
                    Stroke::new(if is_hfn_boundary { 1.5 } else { 0.5 }, color),
                );
            }

            // Y range from visible values
            let (min, max) = visible
                .iter()
                .filter_map(|s| metric.value(&s.measurements))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
            if min > max {
                painter.text(
                    graph_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "No data in window",
                    egui::FontId::proportional(12.0),
                    theme.text_weak,
                );
                continue;
            }
            let span = (max - min).max(metric.min_span());
            let pad = span * 0.1;
            let (y_min, y_max) = ((min + max - span) / 2.0 - pad, (min + max + span) / 2.0 + pad);
            let y_of =
                |v: f64| -> f32 { graph_rect.bottom() - ((v - y_min) / (y_max - y_min)) as f32 * graph_rect.height() };

            // Horizontal grid + Y labels
            const Y_TICKS: usize = 4;
            for k in 0..=Y_TICKS {
                let v = y_min + (y_max - y_min) * k as f64 / Y_TICKS as f64;
                let y = y_of(v);
                painter.line_segment(
                    [Pos2::new(graph_rect.left(), y), Pos2::new(graph_rect.right(), y)],
                    Stroke::new(0.5, theme.line_small),
                );
                painter.text(
                    Pos2::new(plot_left - 4.0, y),
                    egui::Align2::RIGHT_CENTER,
                    metric.format(v),
                    egui::FontId::proportional(9.0),
                    theme.text_weak,
                );
            }

            // Focused event vertical marker
            if let Some(x) = focused_x {
                painter.line_segment(
                    [Pos2::new(x, graph_rect.top()), Pos2::new(x, graph_rect.bottom())],
                    Stroke::new(1.0, theme.accent),
                );
            }

            // Points
            for sample in &visible {
                let Some(v) = metric.value(&sample.measurements) else {
                    continue;
                };
                let pos = Pos2::new(x_of(sample.global_slot()), y_of(v));
                let color = Self::channel_color(sample.channel_type, is_dark);
                let is_focused = self.focused_trace_index == Some(sample.trace_index);

                if is_focused {
                    painter.circle(pos, POINT_RADIUS + 3.0, color, Stroke::new(2.0, theme.accent));
                } else {
                    painter.circle_filled(pos, POINT_RADIUS, color);
                }

                if let Some(p) = pointer_pos {
                    let d = pos.distance_sq(p);
                    if d < hovered_dist_sq {
                        hovered_dist_sq = d;
                        hovered = Some((sample, metric));
                    }
                }
            }
        }

        // X axis labels: frame numbers at frame boundaries, thinned to avoid overlap
        let max_labels = (plot_width / 44.0).max(1.0) as usize;
        let step = boundaries.len().div_ceil(max_labels).max(1);
        let label_y = plots_bottom + X_LABEL_HEIGHT / 2.0;
        for &g in boundaries.iter().step_by(step) {
            let frame = g / spf % FRAMES_PER_HFN;
            painter.text(
                Pos2::new(x_of(g), label_y),
                egui::Align2::CENTER_CENTER,
                frame.to_string(),
                egui::FontId::proportional(10.0),
                theme.text,
            );
        }
        painter.text(
            Pos2::new(plot_left - 4.0, label_y),
            egui::Align2::RIGHT_CENTER,
            "SFN",
            egui::FontId::proportional(10.0),
            theme.text_weak,
        );

        // Hover tooltip + click-to-navigate
        if let Some((sample, metric)) = hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            let channel = match sample.channel_type {
                PHYChannelType::PUCCH => "PUCCH",
                PHYChannelType::PDSCH => "PDSCH",
                PHYChannelType::PDCCH => "PDCCH",
                _ => "PUSCH",
            };
            let m = &sample.measurements;
            egui::Tooltip::always_open(
                ui.ctx().clone(),
                ui.layer_id(),
                egui::Id::new("power_tooltip"),
                TOOLTIP_ANCHOR,
            )
            .at_pointer()
            .show(|ui| {
                ui.label(egui::RichText::new(format!("{} — Frame {} Slot {}", channel, sample.frame, sample.slot)).strong());
                for other in Metric::ALL {
                    if let Some(v) = other.value(m) {
                        let text = format!("{}: {}", other.title(), other.format(v));
                        if other == metric {
                            ui.label(egui::RichText::new(text).strong());
                        } else {
                            ui.label(text);
                        }
                    }
                }
                if let Some(csi) = m.csi {
                    ui.label(egui::RichText::new(format!("CSI bits: {:b}", csi)).small());
                }
            });
            if response.clicked() {
                ui.ctx()
                    .data_mut(|d| d.insert_temp(egui::Id::new(NAVIGATE_REQUEST_ID), sample.trace_index));
            }
        } else if response.hovered() && !response.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
        }
    }
}

// ── EventSubscriber ──────────────────────────────────────────────────

impl EventSubscriber for PowerPanel {
    fn name(&self) -> &'static str {
        "Power"
    }

    fn group(&self) -> PanelGroup {
        PanelGroup::Radio
    }

    fn on_metadata_changed(&mut self, metadata: &tramex_tools::interface::parse_config::FileMetadata) {
        self.slots_per_frame = metadata
            .dl_mu
            .and_then(|mu| 10usize.checked_shl(u32::from(mu))) // 10 subframes of 2**dl_mu slots
            .unwrap_or(DEFAULT_SLOTS_PER_FRAME);
        let spf = self.slots_per_frame;
        for sample in &mut self.samples {
            sample.slot_index = global_slot(sample.hfn, sample.frame, sample.slot, spf);
        }
        self.samples.sort_by_key(PowerSample::global_slot);
    }

    fn on_event_added(&mut self, event: &Trace, index: usize, _context: &EventContext) {
        let Some(mut sample) = PowerSample::from_trace(event, index) else {
            return;
        };
        // Rows with no known radio position are not plotted
        let Some(hfn) = self.hfn_tracker.hfn(event) else {
            return;
        };
        sample.hfn = hfn;
        sample.slot_index = global_slot(hfn, sample.frame, sample.slot, self.slots_per_frame);
        let key = sample.global_slot();
        let pos = self.samples.partition_point(|s| s.global_slot() <= key);
        self.samples.insert(pos, sample);
    }

    fn on_event_focused(&mut self, event: &Trace, index: usize, context: &EventContext) {
        self.focused_trace_index = Some(index);

        // Center the window on the focused event: use the SFN of its PHY trace
        // (the event itself, or the PHY carrying it), otherwise the closest
        // sample (by trace index) as a proxy.
        let target = match crate::panels::focus_phy(event, index, context.all_events) {
            Some((phy_idx, phy)) => {
                self.focused_trace_index = Some(phy_idx);
                Some(global_slot(
                    self.hfn_for(context.all_events.get(phy_idx).unwrap_or(event), phy_idx, phy.frame),
                    phy.frame,
                    phy.slot,
                    self.slots_per_frame,
                ))
            }
            None => self
                .samples
                .iter()
                .min_by_key(|s| s.trace_index.abs_diff(index))
                .map(PowerSample::global_slot),
        };
        if let Some(slot) = target {
            self.center_on(slot);
        }
    }

    fn on_events_cleared(&mut self) {
        self.samples.clear();
        self.start_slot = 0;
        self.focused_trace_index = None;
        self.hfn_tracker = HfnTracker::default();
        self.drag_remainder = 0.0;
    }

    fn show_window(&mut self, ctx: &egui::Context, open: &mut bool) -> Result<(), TramexError> {
        egui::Window::new("Power")
            .resizable(true)
            .default_width(720.0)
            .default_height(520.0)
            .open(open)
            .show(ctx, |ui| {
                self.draw_power(ui);
            });
        Ok(())
    }
}

// ── PanelView ────────────────────────────────────────────────────────

impl super::PanelView for PowerPanel {
    fn ui(&mut self, ui: &mut egui::Ui) {
        self.draw_power(ui);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;
    use crate::panels::tests::load_merged;

    /// EPRE of the samples taken from the rows of a merged log
    fn epres(rows: &str) -> Vec<Option<f32>> {
        load_merged(rows)
            .iter()
            .enumerate()
            .filter_map(|(index, event)| PowerSample::from_trace(event, index))
            .map(|sample| sample.measurements.epre)
            .collect()
    }

    #[test]
    fn each_channel_is_plotted_as_its_receiver_measured_it() {
        let epres = epres(
            "GNB line=1 ue_line=4 hfn=0 ue_epre=-70.0 | 10:34:51.349 [PHY] UL 019f 01 479f   208.8 PUSCH: harq=0 prb=3 symb=0:14 CW0: tb_len=141 mod=8 rv_idx=0 cr=0.92 retx=0 crc=OK snr=26.2 epre=-90.2 ta=-0.1
\
             UE line=5 hfn=0 | 10:34:51.350 [PHY] UL 019f 00 479f   208.9 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 ack=1 epre=-60.0
\
             UE line=6 hfn=0 | 10:34:51.351 [PHY] DL 019f 00 479f   209.1 PDSCH: harq=6 prb=0:2 symb=1:13 CW0: tb_len=241 mod=8 rv_idx=0 crc=OK snr=32.5 epre=-85.7
\
             GNB line=2 ue_line=7 hfn=0 ue_crc=OK ue_epre=-84.0 | 10:34:51.352 [PHY] DL 019f 01 479f   209.2 PDSCH: harq=7 prb=0:2 symb=1:13 CW0: tb_len=241 mod=8 rv_idx=0 retx=0
\
             GNB line=3 | 10:34:51.353 [PHY] DL 019f 01 479f   209.3 PDSCH: harq=8 prb=0:2 symb=1:13 CW0: tb_len=241 mod=8 rv_idx=0 retx=0
\
             UE line=8 hfn=0 | 10:34:51.354 [PHY] DL 019f 00 479f   209.4 PDCCH: ss_id=2 cce_index=6 al=2 dci=1_1 epre=-80.5
",
        );
        assert_eq!(epres, vec![Some(-90.2), Some(-85.7), Some(-84.0), Some(-80.5)]);
    }

    #[test]
    fn snr_is_plotted_as_the_receiver_measured_it() {
        let snrs: Vec<Option<f64>> = load_merged(
            "GNB line=1 ue_line=4 hfn=0 | 10:34:51.349 [PHY] UL 019f 01 479f   208.8 PUSCH: harq=0 prb=3 symb=0:14 CW0: tb_len=141 mod=8 rv_idx=0 crc=OK snr=26.2 epre=-90.2 ta=-0.1\n\
             UE line=6 hfn=0 | 10:34:51.351 [PHY] DL 019f 00 479f   209.1 PDSCH: harq=6 prb=0:2 symb=1:13 CW0: tb_len=241 mod=8 rv_idx=0 crc=OK snr=32.5 epre=-85.7\n\
             GNB line=2 ue_line=7 hfn=0 ue_crc=OK ue_snr=31.0 ue_epre=-84.0 | 10:34:51.352 [PHY] DL 019f 01 479f   209.2 PDSCH: harq=7 prb=0:2 symb=1:13 CW0: tb_len=241 mod=8 rv_idx=0 retx=0\n",
        )
        .iter()
        .enumerate()
        .filter_map(|(index, event)| PowerSample::from_trace(event, index))
        .map(|sample| Metric::Snr.value(&sample.measurements))
        .collect();
        assert_eq!(snrs, vec![Some(26.2_f32.into()), Some(32.5_f32.into()), Some(31.0)]);
    }

    #[test]
    fn an_ordinary_ue_log_plots_what_the_ue_received() {
        let events = crate::panels::tests::load_log(
            "10:34:51.351 [PHY] DL 019f 00 479f   209.1 PDSCH: harq=6 prb=0:2 symb=1:13 CW0: tb_len=241 mod=8 rv_idx=0 crc=OK snr=32.5 epre=-85.7
",
        );
        let sample = PowerSample::from_trace(&events[0], 0).expect("a sample");
        assert_eq!(
            (sample.channel_type, sample.measurements.epre),
            (PHYChannelType::PDSCH, Some(-85.7))
        );
    }

    /// Slot the window centres on after the rows of `log` are added and row
    /// `focused` is focused
    fn centre_after_focus(events: &[Trace], focused: usize) -> usize {
        use tramex_tools::interface::layer::Layers;
        use tramex_tools::interface::parse_config::FileMetadata;
        let (layers, metadata) = (Layers::all_debug(), FileMetadata::default());
        let cell_state = tramex_tools::interface::cell_state::CellState::default();
        let context = |current_index| EventContext {
            all_events: events,
            current_index,
            layers: &layers,
            metadata: &metadata,
            cell_state: &cell_state,
        };
        let mut panel = PowerPanel::new();
        for (index, event) in events.iter().enumerate() {
            panel.on_event_added(event, index, &context(index));
        }
        panel.on_event_focused(&events[focused], focused, &context(focused));
        panel.start_slot + panel.window_total_slots() / 2
    }

    /// A row of an ordinary gNB log at `frame`.`slot`: a PUSCH with an EPRE, or
    /// a PDSCH, which has no power sample
    fn row(channel: &str, frame: u16, slot: u8) -> String {
        match channel {
            "PUSCH" => format!(
                "10:00:00.000 [PHY] UL 0001 01 4601 {frame:4}.{slot} PUSCH: harq=0 prb=3 symb=0:14 CW0: tb_len=141 mod=8 rv_idx=0 crc=OK epre=-90.0\n"
            ),
            _ => format!("10:00:00.000 [PHY] DL 0001 01 4601 {frame:4}.{slot} PDSCH: harq=0 prb=0:2 symb=1:13\n"),
        }
    }

    #[test]
    fn a_focused_row_without_a_sample_is_centred_in_its_own_hfn() {
        // 100.5 has a sample in HFN 0, then the SFN wraps and a PDSCH at 100.5 comes in HFN 1
        let log: String = [
            row("PUSCH", 100, 5),
            row("PUSCH", 600, 0),
            row("PUSCH", 1023, 0),
            row("PUSCH", 0, 0),
            row("PUSCH", 99, 0),
            row("PDSCH", 100, 5),
        ]
        .concat();
        let events = crate::panels::tests::load_log(&log);
        assert_eq!(centre_after_focus(&events, 5), (1024 + 100) * 20 + 5);
    }

    #[test]
    fn a_focused_merged_row_is_centred_in_its_own_hfn() {
        let events = load_merged(
            "GNB line=1 hfn=0 | 10:00:00.000 [PHY] UL 0001 01 4601  100.5 PUSCH: harq=0 prb=3 symb=0:14 CW0: tb_len=141 mod=8 rv_idx=0 crc=OK epre=-90.0\n\
             GNB line=2 hfn=2 | 10:00:20.480 [PHY] DL 0001 01 4601  100.5 PDSCH: harq=0 prb=0:2 symb=1:13\n",
        );
        assert_eq!(centre_after_focus(&events, 1), (2 * 1024 + 100) * 20 + 5);
    }
}
