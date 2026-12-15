//! Merge window: merge a gNB Capture with a UE Capture, a core Capture or both, then open or save the result

use poll_promise::Promise;
use std::sync::Arc;
use tramex_merge::{CaptureInput, MergeError, MergeOptions, MergeOutput, merge};
use tramex_tools::interface::interface_file::file_handler::File;

use crate::theme::ThemeColors;

/// File name of the merged log, proposed when saving it
const MERGED_FILE_NAME: &str = "merged.log";

/// A Capture chosen by the user
#[derive(Debug)]
struct Capture {
    /// File name
    name: String,
    /// Whole text
    text: String,
}

/// Result of a file dialog: nothing when the user cancelled it
type Picked = Result<Option<Capture>, String>;

/// One input of the merge
#[derive(Default)]
struct CaptureSlot {
    /// Chosen Capture
    capture: Option<Arc<Capture>>,
    /// File dialog in progress
    picking: Option<Promise<Picked>>,
    /// Why the last chosen file could not be read
    error: Option<String>,
    /// Clock offset in milliseconds, as typed; empty to estimate it
    offset: String,
}

impl CaptureSlot {
    /// Take the chosen file once the dialog is closed. Returns whether the Capture changed.
    fn poll(&mut self) -> bool {
        let Some(promise) = self.picking.take() else {
            return false;
        };
        match promise.try_take() {
            Ok(Ok(Some(capture))) => {
                self.capture = Some(Arc::new(capture));
                self.error = None;
                true
            }
            Ok(Ok(None)) => false,
            Ok(Err(err)) => {
                self.error = Some(err);
                false
            }
            Err(promise) => {
                self.picking = Some(promise);
                false
            }
        }
    }

    /// Offset to give to the merge: none when the field is empty or no Capture is chosen
    ///
    /// # Errors
    ///
    /// Fails when the field is not an integer
    fn offset_ms(&self) -> Result<Option<i64>, String> {
        let text = self.offset.trim();
        if self.capture.is_none() || text.is_empty() {
            return Ok(None);
        }
        text.parse()
            .map(Some)
            .map_err(|_| format!("\"{text}\" is not a whole number of milliseconds"))
    }

    /// Show the row of this input in the grid. Returns whether the input changed.
    fn ui(&mut self, ui: &mut egui::Ui, label: &str, required: bool) -> bool {
        let colors = ThemeColors::get(ui);
        let mut changed = self.poll();

        ui.label(egui::RichText::new(label).strong());
        ui.horizontal(|ui| {
            if self.picking.is_some() {
                ui.spinner();
            } else if ui.button("Choose…").clicked() {
                self.picking = Some(pick_capture());
            }
            match &self.capture {
                Some(capture) => {
                    ui.monospace(&capture.name);
                    if ui.small_button("✖").on_hover_text("Remove this capture").clicked() {
                        self.capture = None;
                        changed = true;
                    }
                }
                None if required => {
                    ui.label(egui::RichText::new("required").color(colors.warning));
                }
                None => {
                    ui.label(egui::RichText::new("optional").color(colors.text_weak));
                }
            }
        });
        if required {
            ui.label("");
        } else {
            changed |= ui
                .add_enabled(
                    self.capture.is_some(),
                    egui::TextEdit::singleline(&mut self.offset)
                        .hint_text("estimated")
                        .desired_width(80.0),
                )
                .on_hover_text("Milliseconds added to this capture's timestamps. Leave empty to estimate them.")
                .changed();
        }
        ui.end_row();
        changed
    }
}

/// Merge window
#[derive(Default)]
pub struct MergeWindow {
    /// Whether the window is shown
    pub open: bool,
    /// gNB Capture (the Backbone)
    gnb: CaptureSlot,
    /// UE Capture
    ue: CaptureSlot,
    /// Core Capture
    mme: CaptureSlot,
    /// Merge in progress
    merging: Option<Promise<Result<MergeOutput, String>>>,
    /// Result of the last merge
    result: Option<Result<Arc<MergeOutput>, String>>,
    /// Save in progress
    saving: Option<Promise<Result<Option<String>, String>>>,
    /// Result of the last save: the name of the file written
    saved: Option<Result<String, String>>,
}

impl MergeWindow {
    /// Show the window. Returns the merged log when the user asks to open it.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<File> {
        let mut open = self.open;
        let mut to_open = None;
        egui::Window::new("Merge captures")
            .open(&mut open)
            .resizable([true, true])
            .default_pos([280.0, 70.0])
            .default_width(460.0)
            .show(ctx, |ui| to_open = self.ui(ui));
        self.open = open && to_open.is_none();
        to_open
    }

    /// Window content
    fn ui(&mut self, ui: &mut egui::Ui) -> Option<File> {
        let colors = ThemeColors::get(ui);
        ui.label("Merge a gNB capture with a UE capture, a core capture, or both, into one log.");
        ui.add_space(6.0);

        let busy = self.merging.is_some() || self.saving.is_some();
        let mut changed = false;
        ui.add_enabled_ui(!busy, |ui| {
            egui::Grid::new("merge_captures")
                .num_columns(3)
                .spacing([16.0, 8.0])
                .show(ui, |ui| {
                    ui.label("");
                    ui.label(egui::RichText::new("File").color(colors.text_weak));
                    ui.label(egui::RichText::new("Offset (ms)").color(colors.text_weak));
                    ui.end_row();
                    changed |= self.gnb.ui(ui, "gNB", true);
                    changed |= self.ue.ui(ui, "UE", false);
                    changed |= self.mme.ui(ui, "Core (MME/AMF)", false);
                });
        });
        if changed {
            self.result = None;
            self.saved = None;
        }
        for slot in [&self.gnb, &self.ue, &self.mme] {
            if let Some(err) = &slot.error {
                ui.colored_label(colors.error, err);
            }
        }

        let options = self.options();
        if let Err(err) = &options {
            ui.colored_label(colors.error, err);
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let ready = !busy && self.gnb.capture.is_some() && options.is_ok();
            if ui.add_enabled(ready, egui::Button::new("Merge")).clicked()
                && let (Ok(options), Some(gnb)) = (options, self.gnb.capture.clone())
            {
                self.result = None;
                self.saved = None;
                let (ue, mme) = (self.ue.capture.clone(), self.mme.capture.clone());
                self.merging = Some(run_in_background(move || {
                    merge_captures(&gnb, ue.as_deref(), mme.as_deref(), &options)
                }));
            }
            if self.merging.is_some() {
                ui.spinner();
                ui.label("Merging…");
            }
        });

        if let Some(promise) = self.merging.take() {
            match promise.try_take() {
                Ok(result) => self.result = Some(result.map(Arc::new)),
                Err(promise) => self.merging = Some(promise),
            }
        }
        self.result_ui(ui, &colors)
    }

    /// Outcome of the last merge: the error, or the report with what to do with the merged log
    fn result_ui(&mut self, ui: &mut egui::Ui, colors: &ThemeColors) -> Option<File> {
        if let Some(promise) = self.saving.take() {
            match promise.try_take() {
                Ok(result) => self.saved = result.transpose(),
                Err(promise) => self.saving = Some(promise),
            }
        }
        let output = match self.result.as_ref()? {
            Ok(output) => Arc::clone(output),
            Err(err) => {
                ui.separator();
                ui.colored_label(colors.error, err);
                return None;
            }
        };

        ui.separator();
        ui.label(egui::RichText::new("Merged").strong().color(colors.success));
        ui.label(egui::RichText::new(output.report.to_string()).monospace().small());
        ui.add_space(6.0);
        let mut to_open = None;
        ui.horizontal(|ui| {
            if ui
                .button("Open in Tramex")
                .on_hover_text("Replaces the source currently open")
                .clicked()
            {
                to_open = Some(File::new(MERGED_FILE_NAME.into(), output.text.clone()));
            }
            if self.saving.is_some() {
                ui.spinner();
            } else if ui.button("Save as…").clicked() {
                self.saved = None;
                self.saving = Some(save(output));
            }
        });
        match &self.saved {
            Some(Ok(name)) => {
                ui.label(egui::RichText::new(format!("Saved to {name}")).color(colors.success));
            }
            Some(Err(err)) => {
                ui.colored_label(colors.error, err);
            }
            None => {}
        }
        to_open
    }

    /// Merge options from the offset fields
    ///
    /// # Errors
    ///
    /// Fails when an offset is not an integer
    fn options(&self) -> Result<MergeOptions, String> {
        Ok(MergeOptions {
            ue_offset_ms: self.ue.offset_ms().map_err(|err| format!("UE offset: {err}"))?,
            mme_offset_ms: self.mme.offset_ms().map_err(|err| format!("Core offset: {err}"))?,
        })
    }
}

/// Merge the chosen Captures; only the gNB's is required
///
/// # Errors
///
/// Fails when the merge does, with a message for the window
fn merge_captures(
    gnb: &Capture,
    ue: Option<&Capture>,
    mme: Option<&Capture>,
    options: &MergeOptions,
) -> Result<MergeOutput, String> {
    /// A chosen Capture, as the merger takes it
    fn input(capture: &Capture) -> CaptureInput<'_> {
        CaptureInput {
            name: &capture.name,
            text: &capture.text,
        }
    }
    merge(ue.map(input), input(gnb), mme.map(input), options).map_err(|err| match err {
        // The library names the command line option
        MergeError::NoClockOffset { link, reason, .. } => {
            format!("{link}: no reliable clock offset ({reason}); enter the offset by hand")
        }
        err => err.to_string(),
    })
}

/// Text of a chosen file
///
/// # Errors
///
/// Fails when the file is not UTF-8 text
fn capture_from_bytes(name: String, bytes: Vec<u8>) -> Picked {
    match String::from_utf8(bytes) {
        Ok(text) => Ok(Some(Capture { name, text })),
        Err(_) => Err(format!("{name} is not a UTF-8 text file")),
    }
}

/// Run `work` out of the UI thread (the web version has none: the page waits for it)
fn run_in_background<T: Send>(work: impl FnOnce() -> T + Send + 'static) -> Promise<T> {
    #[cfg(target_arch = "wasm32")]
    {
        Promise::spawn_local(async move { work() })
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        Promise::spawn_thread("merge", work)
    }
}

/// Ask for a Capture and read it
fn pick_capture() -> Promise<Picked> {
    #[cfg(target_arch = "wasm32")]
    {
        Promise::spawn_local(async {
            match rfd::AsyncFileDialog::new().pick_file().await {
                Some(file) => capture_from_bytes(file.file_name(), file.read().await),
                None => Ok(None),
            }
        })
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        run_in_background(|| {
            let Some(path) = rfd::FileDialog::new().pick_file() else {
                return Ok(None);
            };
            let bytes = std::fs::read(&path).map_err(|err| format!("cannot read {}: {err}", path.display()))?;
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            capture_from_bytes(name, bytes)
        })
    }
}

/// Ask where to write the merged log and write it. The result is the file written, or nothing when cancelled.
fn save(output: Arc<MergeOutput>) -> Promise<Result<Option<String>, String>> {
    #[cfg(target_arch = "wasm32")]
    {
        Promise::spawn_local(async move {
            let dialog = rfd::AsyncFileDialog::new().set_file_name(MERGED_FILE_NAME);
            let Some(file) = dialog.save_file().await else {
                return Ok(None);
            };
            match file.write(output.text.as_bytes()).await {
                Ok(()) => Ok(Some(file.file_name())),
                Err(err) => Err(format!("cannot save the merged log: {err}")),
            }
        })
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        run_in_background(move || {
            let Some(path) = rfd::FileDialog::new().set_file_name(MERGED_FILE_NAME).save_file() else {
                return Ok(None);
            };
            std::fs::write(&path, &output.text).map_err(|err| format!("cannot write {}: {err}", path.display()))?;
            Ok(Some(path.display().to_string()))
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;

    const GNB: &str = include_str!("../../tramex-tools/tests/full/enb-export.log");
    const UE: &str = include_str!("../../tramex-tools/tests/full/ue-export.log");
    const MME: &str = include_str!("../../tramex-tools/tests/full/mme-export.log");

    fn capture(text: &str) -> Capture {
        Capture {
            name: "capture.log".into(),
            text: text.into(),
        }
    }

    #[test]
    fn only_the_gnb_capture_is_required() {
        let (gnb, ue, mme) = (capture(GNB), capture(UE), capture(MME));
        let rows = |ue: Option<&Capture>, mme: Option<&Capture>| {
            let report = merge_captures(&gnb, ue, mme, &MergeOptions::default()).unwrap().report;
            (report.gnb_rows > 0, report.ue_rows > 0, report.mme_rows > 0)
        };
        assert_eq!(rows(None, None), (true, false, false));
        assert_eq!(rows(Some(&ue), None), (true, true, false));
        assert_eq!(rows(None, Some(&mme)), (true, false, true));
        assert_eq!(rows(Some(&ue), Some(&mme)), (true, true, true));
    }

    #[test]
    fn an_offset_is_used_only_with_its_capture() {
        let mut slot = CaptureSlot {
            offset: " -12 ".into(),
            ..Default::default()
        };
        assert_eq!(slot.offset_ms(), Ok(None));
        slot.capture = Some(Arc::new(capture("")));
        assert_eq!(slot.offset_ms(), Ok(Some(-12)));
        slot.offset = "1.5".into();
        assert!(slot.offset_ms().is_err());
        slot.offset.clear();
        assert_eq!(slot.offset_ms(), Ok(None));
    }
}
