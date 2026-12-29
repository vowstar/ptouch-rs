// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Unified Print Preview & Cut/Copies confirmation dialog.
//!
//! Absorbs both single/multi-label print confirmation and CSV batch preview
//! into one consistent pre-print screen: shows every label that will hit the
//! tape, total tape usage, copy count, host cut mode, trailing margin, and
//! live printer readiness before any data is sent to hardware.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ptouch_core::protocol::CutMode;
use ptouch_render::bitmap::LabelBitmap;
use ptouch_render::document::LabelDocument;
use std::sync::Arc;

use crate::state::AppState;

/// One rendered label entry in the Print Preview list.
pub struct PreviewJobItem {
    /// 1-based display number.
    pub index: usize,
    /// Human-readable label title (track name or first CSV column).
    pub summary: String,
    pub bitmap: Arc<LabelBitmap>,
    pub stretch_y: u32,
    /// Physical length of the rendered label in millimeters.
    pub length_mm: f32,
    /// Cached GPU texture for crisp preview display.
    pub texture: Option<egui::TextureHandle>,
}

impl std::fmt::Debug for PreviewJobItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreviewJobItem")
            .field("index", &self.index)
            .field("summary", &self.summary)
            .field("length_mm", &self.length_mm)
            .finish()
    }
}

/// A loaded CSV batch attached to Print Preview.
#[derive(Debug)]
pub struct CsvBatchData {
    pub csv_path: PathBuf,
    pub rows: Vec<(String, BTreeMap<String, String>)>,
    pub track_id: u64,
}

/// Trailing margin preset for HOST_CUT_MODE printers (PT-E560BT).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum MarginPreset {
    /// 14 dots (~2.0 mm @ 180 dpi) — Brother minimum.
    Tight,
    /// 24 dots (~3.4 mm @ 180 dpi) — verified readable default.
    #[default]
    Standard,
    /// 36 dots (~5.1 mm @ 180 dpi) — extra breathing room.
    Wide,
}

impl MarginPreset {
    pub const ALL: [Self; 3] = [Self::Tight, Self::Standard, Self::Wide];

    pub fn dots(self) -> u16 {
        match self {
            Self::Tight => 14,
            Self::Standard => 24,
            Self::Wide => 36,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Tight => "Tight (2.0 mm)",
            Self::Standard => "Standard (3.4 mm)",
            Self::Wide => "Wide (5.1 mm)",
        }
    }

    pub fn approx_mm(self) -> f32 {
        match self {
            Self::Tight => 2.0,
            Self::Standard => 3.4,
            Self::Wide => 5.1,
        }
    }
}

/// Actions emitted by the Print Preview modal for `PtouchApp` to execute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrintPreviewAction {
    /// Confirm and print all previewed labels × `copies` with selected cut mode.
    ConfirmPrintAll,
    /// Print just one specific item (0-based index) × 1 copy.
    PrintSingleItem(usize),
    /// Load a CSV file from disk and populate the preview list.
    LoadCsv(PathBuf),
    /// Detach the active CSV and return to previewing the editor's labels.
    ClearCsv,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintScope {
    Current,
    All,
    Generated,
}

/// Persistent settings for the Print Preview dialog.
#[derive(Debug)]
pub struct PrintPreviewState {
    pub open: bool,
    pub copies: u16,
    pub cut_mode: CutMode,
    pub margin: MarginPreset,
    /// Packed output pages shared with the printer worker.
    pub editor_items: Vec<PreviewJobItem>,
    /// Optional CSV rows for the current label.
    pub csv_batch: Option<CsvBatchData>,
    /// Dirty flag telling `app.rs` to rebuild `editor_items` before displaying.
    pub needs_refresh: bool,
    pub scope: PrintScope,
    pub generated: Option<std::ops::Range<u64>>,
    pub network_chain: bool,
    pub source: Option<PreviewSource>,
    pub error: Option<String>,
    pub page: usize,
}

#[derive(Debug, PartialEq)]
pub struct PreviewSource {
    revision: u64,
    track: usize,
    dots: u32,
    dpi: u16,
    calibration: Option<f64>,
    range: crate::output_tools::OutputSelection,
}
impl PreviewSource {
    pub fn from_state(state: &AppState) -> Self {
        Self {
            revision: state.edit_revision,
            track: state.active_track,
            dots: state.tape_width_px,
            dpi: state.preview_render_dpi(),
            calibration: state
                .calibration_enabled
                .then_some(state.calibration.offset_mm),
            range: state.output_range.clone(),
        }
    }
}

impl Default for PrintPreviewState {
    fn default() -> Self {
        Self {
            open: false,
            copies: 1,
            cut_mode: CutMode::FullCutEach,
            margin: MarginPreset::Standard,
            editor_items: Vec::new(),
            csv_batch: None,
            needs_refresh: true,
            scope: PrintScope::All,
            generated: None,
            network_chain: false,
            source: None,
            error: None,
            page: 0,
        }
    }
}

impl PrintPreviewState {
    pub fn open_current(&mut self) {
        self.open = true;
        self.scope = PrintScope::Current;
        self.generated = None;
        self.page = 0;
        self.needs_refresh = true;
    }

    pub fn active_items(&self) -> &[PreviewJobItem] {
        &self.editor_items
    }

    /// Clear any loaded CSV batch and cached previews (e.g. on New/Open).
    pub fn reset(&mut self) {
        self.open = false;
        self.csv_batch = None;
        self.source = None;
        self.error = None;
        self.page = 0;
        self.scope = PrintScope::All;
        self.generated = None;
        self.network_chain = false;
        self.copies = 1;
        self.editor_items.clear();
        self.needs_refresh = true;
    }
}

/// The CSV paired with a layout: `<stem>.csv` beside the `.ptl` file.
pub fn adjacent_csv(layout: &Path) -> Option<PathBuf> {
    let stem = layout.file_stem()?;
    let csv = layout.with_file_name(format!("{}.csv", stem.display()));
    csv.is_file().then_some(csv)
}

impl PreviewJobItem {
    pub fn new(
        index: usize,
        summary: String,
        bitmap: LabelBitmap,
        dpi: u16,
        stretch_y: u32,
    ) -> Self {
        let length_mm = bitmap.width() as f32 / dpi as f32 * 25.4;
        Self {
            index,
            summary,
            bitmap: Arc::new(bitmap),
            stretch_y,
            length_mm,
            texture: None,
        }
    }
    fn upload(&mut self, ctx: &egui::Context) {
        if self.texture.is_some() {
            return;
        }
        let limit = ctx.input(|i| i.max_texture_side).min(1536) as u32;
        let (w, h) = (self.bitmap.width(), self.bitmap.height() * self.stretch_y);
        let scale = (limit as f32 / w.max(h) as f32).min(1.);
        let size = [
            ((w as f32 * scale) as usize).max(1),
            ((h as f32 * scale) as usize).max(1),
        ];
        let mut image = egui::ColorImage::filled(size, egui::Color32::WHITE);
        for y in 0..size[1] {
            for x in 0..size[0] {
                if self.bitmap.get_pixel(
                    (x * w as usize / size[0]) as u32,
                    (y * self.bitmap.height() as usize / size[1]) as u32,
                ) {
                    image.pixels[y * size[0] + x] = egui::Color32::BLACK;
                }
            }
        }
        self.texture = Some(ctx.load_texture(
            format!("label_{}", self.index),
            image,
            egui::TextureOptions::NEAREST,
        ));
    }
}

/// Read only the row values here. Preview and output share the same rendering pass.
pub fn load_csv_batch(
    doc: &LabelDocument,
    csv_path: &Path,
    track_id: u64,
) -> Result<CsvBatchData, String> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .flexible(false)
        .from_path(csv_path)
        .map_err(|e| format!("Cannot read {}: {e}", csv_path.display()))?;
    let headers: Vec<String> = reader
        .headers()
        .map_err(|e| format!("CSV header error: {e}"))?
        .iter()
        .map(|h| h.trim().to_string())
        .collect();

    let missing: Vec<String> = doc
        .placeholders()
        .into_iter()
        .filter(|p| !headers.iter().any(|h| h == p))
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "CSV is missing column(s) required by the layout: {}",
            missing.join(", ")
        ));
    }

    let mut rows = Vec::new();
    for (i, record) in reader.records().enumerate() {
        let record = record.map_err(|e| format!("CSV parse error on row {}: {e}", i + 1))?;
        let mut values: BTreeMap<String, String> = BTreeMap::new();
        for (header, value) in headers.iter().zip(record.iter()) {
            values.insert(header.clone(), value.to_string());
        }
        let summary = headers
            .first()
            .and_then(|h| values.get(h))
            .cloned()
            .unwrap_or_default();

        rows.push((summary, values));
    }
    if rows.is_empty() {
        return Err("The CSV contains no data rows.".into());
    }
    Ok(CsvBatchData {
        csv_path: csv_path.to_path_buf(),
        track_id,
        rows,
    })
}

pub fn cut_mode_label(mode: CutMode) -> &'static str {
    match mode {
        CutMode::HalfCutCoil => "Half-cut strip",
        CutMode::FullCutEach => "Full cut each",
        CutMode::ContinuousStrip => "Continuous strip",
        CutMode::NoCut => "No cuts (Special tape)",
    }
}

pub fn cut_mode_description(mode: CutMode) -> &'static str {
    match mode {
        CutMode::HalfCutCoil => {
            "Half-cut between every label (backing stays intact) with one full cut at the end."
        }
        CutMode::FullCutEach => "Full cut after every individual label.",
        CutMode::ContinuousStrip => {
            "No half-cuts between labels; one full cut at the end of the strip."
        }
        CutMode::NoCut => {
            "Disable all cutting (for heat-shrink tube, fabric iron-on, or scissors-only tapes)."
        }
    }
}

/// Draw the unified Print Preview modal and return any user actions.
pub fn show_print_preview(ctx: &egui::Context, state: &mut AppState) -> Vec<PrintPreviewAction> {
    let mut actions = Vec::new();
    if !state.print_preview.open {
        return actions;
    }

    if state.printer_target.is_usb() && !state.auto_cut {
        state.print_preview.cut_mode = CutMode::NoCut;
    }
    if state.printer_target.is_network() && state.print_preview.cut_mode == CutMode::ContinuousStrip
    {
        state.print_preview.cut_mode = CutMode::FullCutEach;
    }
    // Only this page uses GPU textures. All output stays packed at one bit per dot.
    const PER_PAGE: usize = 10;
    let pages = state
        .print_preview
        .editor_items
        .len()
        .div_ceil(PER_PAGE)
        .max(1);
    state.print_preview.page = state.print_preview.page.min(pages - 1);
    let page = state.print_preview.page;
    for (i, item) in state.print_preview.editor_items.iter_mut().enumerate() {
        if i / PER_PAGE == page {
            item.upload(ctx);
        } else {
            item.texture = None;
        }
    }
    let mut adjacent = None;
    let mut open = true;
    let mut close_clicked = false;
    let mut confirm_print = false;
    let mut print_single: Option<usize> = None;
    let mut pick_csv = false;
    let mut clear_csv = false;

    let vp = ctx.content_rect();
    let default_w = (vp.width() * 0.80).clamp(580.0, 780.0);
    let default_h = (vp.height() * 0.86).clamp(420.0, 740.0);

    let can_print = state.printer_ready_for_output();
    let disabled_reason = if state.operation_in_progress {
        "A print job is already in progress."
    } else if state.connecting {
        "Waiting for printer connection..."
    } else if state.printer_needs_check {
        "Check the printer and confirm it has stopped before printing again."
    } else if !state.printer_connected {
        "Connect a printer before printing."
    } else {
        "Printer is not ready for the selected tape width."
    };

    let item_count = state.print_preview.active_items().len();
    let copies = state.print_preview.copies.max(1);
    let total_labels = item_count * usize::from(copies);
    let base_tape_mm: f32 = state
        .print_preview
        .active_items()
        .iter()
        .map(|item| item.length_mm)
        .sum();
    let margin_mm = state.print_preview.margin.approx_mm();
    let estimated_tape_mm = if total_labels > 0 {
        // Leading tab (~20.7 mm) + per-label ink length + trailing margin.
        20.7 + (base_tape_mm * f32::from(copies)) + (margin_mm * total_labels as f32)
    } else {
        0.0
    };

    let csv_info = state.print_preview.csv_batch.as_ref().map(|b| {
        let full = b.csv_path.display().to_string();
        let name = b
            .csv_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| full.clone());
        (name, full)
    });

    egui::Window::new("Print Preview")
        .open(&mut open)
        .fade_in(false)
        .collapsible(false)
        .order(egui::Order::Foreground)
        .default_size((default_w, default_h))
        .min_size((560.0, 360.0))
        .resizable(true)
        .show(ctx, |ui| {
            // --- Top header: job summary + live printer badge + CSV actions ---
            ui.horizontal(|ui| {
                ui.strong(format!(
                    "{total_labels} label{}",
                    if total_labels == 1 { "" } else { "s" }
                ));
                if copies > 1 {
                    ui.label(
                        egui::RichText::new(format!("({item_count} × {copies} copies)"))
                            .small()
                            .color(crate::theme::TEXT_SECONDARY),
                    );
                }
                ui.label(
                    egui::RichText::new(format!("· ~{estimated_tape_mm:.1} mm tape"))
                        .color(crate::theme::TEXT_SECONDARY),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if csv_info.is_some()
                        && ui
                            .button("Clear CSV")
                            .on_hover_text("Return to printing the labels in the editor")
                            .clicked()
                    {
                        clear_csv = true;
                    }
                    if ui
                        .button("Load CSV…")
                        .on_hover_text("Load a CSV file to generate batch labels from {{placeholders}}")
                        .clicked()
                    {
                        pick_csv = true;
                    }
                    let (dot_color, printer_text) = if can_print {
                        (
                            crate::theme::SUCCESS,
                            match &state.printer_target {
                                crate::state::PrinterTarget::Network(ip) => format!("Network {ip}"),
                                _ => state.printer_model.clone().unwrap_or_else(|| "Printer ready".into()),
                            },
                        )
                    } else if state.connecting || state.operation_in_progress {
                        (
                            crate::theme::ACCENT,
                            if state.operation_in_progress {
                                "Printing…".to_string()
                            } else {
                                "Connecting…".to_string()
                            },
                        )
                    } else {
                        (
                            crate::theme::WARNING,
                            state
                                .printer_status
                                .as_deref()
                                .unwrap_or("Not connected")
                                .to_string(),
                        )
                    };
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&printer_text)
                                .small()
                                .color(crate::theme::TEXT_SECONDARY),
                        )
                        .truncate(),
                    );
                    let (dot_rect, _) =
                        ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot_rect.center(), 3.5, dot_color);
                });
            });

            if let Some(notice) = state.tape_change_notice.clone() {
                let mut dismiss = false;
                egui::Frame::NONE
                    .fill(egui::Color32::from_rgba_unmultiplied(245, 158, 11, 28))
                    .stroke(egui::Stroke::new(1.0, crate::theme::WARNING))
                    .corner_radius(egui::CornerRadius::same(4))
                    .inner_margin(egui::Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(notice)
                                    .small()
                                    .color(crate::theme::WARNING),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.small_button("Dismiss").clicked() {
                                        dismiss = true;
                                    }
                                },
                            );
                        });
                    });
                if dismiss {
                    state.tape_change_notice = None;
                }
                ui.add_space(4.0);
            }

            if let Some(err) = &state.print_preview.error {
                ui.colored_label(crate::theme::DANGER, err);
            }
            if csv_info.is_none() {
                ui.horizontal_wrapped(|ui| {
                    if state.tracks.len() > 1 {
                        ui.label("Print");
                        let preview = &mut state.print_preview;
                        let old = preview.scope;
                        ui.selectable_value(&mut preview.scope, PrintScope::Current, "Current label");
                        if preview.generated.is_some() {
                            ui.selectable_value(&mut preview.scope, PrintScope::Generated, "Generated labels");
                        }
                        ui.selectable_value(&mut preview.scope, PrintScope::All, "All labels");
                        if old != preview.scope {
                            preview.needs_refresh = true;
                            preview.page = 0;
                        }
                    }
                    if let Some(path) = state.document_session.current_path().and_then(adjacent_csv)
                        && ui.button(format!("Use {}", path.file_name().unwrap_or_default().to_string_lossy())).clicked()
                    {
                        adjacent = Some(path);
                    }
                });
            }
            if let Some((name, full)) = &csv_info {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(format!("CSV batch: {name}"))
                            .small()
                            .color(crate::theme::ACCENT_HOVER),
                    )
                    .truncate(),
                )
                .on_hover_text(full);
            }

            ui.add_space(6.0);

            // --- Print options card: Copies, Cut Mode, Trailing Margin, Resolution ---
            egui::Frame::NONE
                .fill(crate::theme::CARD_BG)
                .stroke(egui::Stroke::new(1.0, crate::theme::BORDER))
                .corner_radius(egui::CornerRadius::same(6))
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        // Copies stepper
                        ui.label(
                            egui::RichText::new("Copies:")
                                .small()
                                .color(crate::theme::TEXT_SECONDARY),
                        );
                        if ui
                            .add_enabled(state.print_preview.copies > 1, egui::Button::new("−"))
                            .on_hover_text("Decrease number of copies")
                            .clicked()
                        {
                            state.print_preview.copies =
                                state.print_preview.copies.saturating_sub(1).max(1);
                        }
                        ui.add(
                            egui::DragValue::new(&mut state.print_preview.copies)
                                .range(1..=100)
                                .speed(0.2),
                        )
                        .on_hover_text("Number of copies of this label set to print");
                        if ui
                            .add_enabled(state.print_preview.copies < 100, egui::Button::new("+"))
                            .on_hover_text("Increase number of copies")
                            .clicked()
                        {
                            state.print_preview.copies = (state.print_preview.copies + 1).min(100);
                        }

                        ui.add_space(10.0);

                        // Cut mode selector
                        ui.label(
                            egui::RichText::new("Cut mode:")
                                .small()
                                .color(crate::theme::TEXT_SECONDARY),
                        );
                        let current_cut = state.print_preview.cut_mode;
                        egui::ComboBox::from_id_salt("print_preview_cut_mode")
                            .selected_text(cut_mode_label(current_cut))
                            .width(150.0)
                            .show_ui(ui, |ui| {
                                for mode in [
                                    CutMode::HalfCutCoil,
                                    CutMode::FullCutEach,
                                    CutMode::ContinuousStrip,
                                    CutMode::NoCut,
                                ] {
                                    if state.printer_target.is_network() && mode == CutMode::ContinuousStrip {
                                        continue;
                                    }
                                    if ui
                                        .selectable_value(
                                            &mut state.print_preview.cut_mode,
                                            mode,
                                            cut_mode_label(mode),
                                        )
                                        .on_hover_text(cut_mode_description(mode))
                                        .changed()
                                    {
                                        if state.printer_target.is_usb() {
                                            state.auto_cut = mode != CutMode::NoCut;
                                        }
                                        state.remember_current_printer_profile();
                                    }
                                }
                            })
                            .response
                            .on_hover_text(cut_mode_description(current_cut));

                        ui.add_space(10.0);

                        if state.printer_target.is_network() {
                            if state.print_preview.cut_mode == CutMode::HalfCutCoil {
                                ui.checkbox(&mut state.print_preview.network_chain, "Chain printing")
                                    .on_hover_text("Keep the backing attached after the last half cut.");
                            }
                        } else {
                            // Trailing margin preset
                            ui.label(
                                egui::RichText::new("Margin:")
                                    .small()
                                    .color(crate::theme::TEXT_SECONDARY),
                            );
                            let current_margin = state.print_preview.margin;
                            egui::ComboBox::from_id_salt("print_preview_margin")
                                .selected_text(current_margin.label())
                                .width(126.0)
                                .show_ui(ui, |ui| {
                                    for preset in MarginPreset::ALL {
                                        if ui
                                            .selectable_value(
                                                &mut state.print_preview.margin,
                                                preset,
                                                preset.label(),
                                            )
                                            .changed()
                                        {
                                            state.remember_current_printer_profile();
                                        }
                                    }
                                })
                                .response
                                .on_hover_text(
                                    "Trailing blank margin between the end of ink and the cut line.",
                                );
                        }
                    });
                    if state.can_use_quality_modes() {
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("Resolution:")
                                    .small()
                                    .color(crate::theme::TEXT_SECONDARY),
                            );
                            let is_180 = state.target_dpi() == 180;
                            let q_label = |q: ptouch_core::protocol::PrintQuality| match (is_180, q)
                            {
                                (true, ptouch_core::protocol::PrintQuality::HighRes) => {
                                    "180×360 High-Res"
                                }
                                (true, _) => "180×180 Standard",
                                (false, ptouch_core::protocol::PrintQuality::HighRes) => {
                                    "High resolution"
                                }
                                (false, ptouch_core::protocol::PrintQuality::Draft) => "Draft",
                                (false, ptouch_core::protocol::PrintQuality::Standard) => {
                                    "Standard"
                                }
                            };
                            let choices: &[ptouch_core::protocol::PrintQuality] = if is_180 {
                                &[
                                    ptouch_core::protocol::PrintQuality::Standard,
                                    ptouch_core::protocol::PrintQuality::HighRes,
                                ]
                            } else {
                                &[
                                    ptouch_core::protocol::PrintQuality::Standard,
                                    ptouch_core::protocol::PrintQuality::HighRes,
                                    ptouch_core::protocol::PrintQuality::Draft,
                                ]
                            };
                            egui::ComboBox::from_id_salt("print_preview_quality")
                                .selected_text(q_label(state.print_quality))
                                .width(156.0)
                                .show_ui(ui, |ui| {
                                    for &q in choices {
                                        let old_dpi = state.preview_render_dpi();
                                        if ui
                                            .selectable_value(&mut state.print_quality, q, q_label(q))
                                            .changed()
                                        {
                                            state.rescale_zoom_for_dpi(
                                                old_dpi,
                                                state.preview_render_dpi(),
                                            );
                                            state.mark_all_tracks_dirty();
                                            state.print_preview.needs_refresh = true;
                                            state.remember_current_printer_profile();
                                        }
                                    }
                                })
                                .response
                                .on_hover_text(
                                    "180×360 High-Res doubles horizontal dot density along the tape length (vertical head is fixed at 180 dpi / 128 dots).",
                                );
                            ui.add_space(6.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(cut_mode_description(
                                        state.print_preview.cut_mode,
                                    ))
                                    .small()
                                    .color(crate::theme::TEXT_SECONDARY),
                                )
                                .truncate(),
                            )
                            .on_hover_text(cut_mode_description(state.print_preview.cut_mode));
                        });
                    } else {
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(if state.printer_target.is_network()
                                && state.print_preview.network_chain
                                && state.print_preview.cut_mode == CutMode::HalfCutCoil
                            {
                                "Half-cut between labels and keep the backing attached at the end."
                            } else {
                                cut_mode_description(state.print_preview.cut_mode)
                            })
                                .small()
                                .color(crate::theme::TEXT_SECONDARY),
                        );
                    }
                    let non_lam_media = state.is_high_res_180x360().then(|| {
                        state
                            .preview_status
                            .as_ref()
                            .filter(|s| !s.supports_e560bt_high_res())
                            .map(|s| format!("{} (0x{:02x})", s.media_type_name(), s.media_type))
                    }).flatten();
                    if let Some(media_name) = non_lam_media {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.colored_label(
                                crate::theme::WARNING,
                                format!(
                                    "180×360 High-Res is not supported on {media_name}."
                                ),
                            );
                            if ui.small_button("Switch to 180×180 Standard").clicked() {
                                let old_dpi = state.preview_render_dpi();
                                state.print_quality = ptouch_core::protocol::PrintQuality::Standard;
                                state.rescale_zoom_for_dpi(old_dpi, state.preview_render_dpi());
                                state.mark_all_tracks_dirty();
                                state.print_preview.needs_refresh = true;
                            }
                        });
                    }
                });

            ui.add_space(6.0);

            // --- Primary action bar ---
            ui.horizontal(|ui| {
                let can_submit = can_print && total_labels > 0 && !state.print_preview.needs_refresh;
                let primary_label = if total_labels == 1 {
                    "Confirm & Print (1 label)".to_string()
                } else {
                    format!("Confirm & Print ({total_labels} labels)")
                };
                let primary_btn = if can_submit {
                    egui::Button::new(
                        egui::RichText::new(primary_label)
                            .strong()
                            .color(egui::Color32::WHITE),
                    )
                    .fill(crate::theme::ACCENT)
                } else {
                    egui::Button::new(primary_label)
                };
                let tip = if total_labels == 0 {
                    "Add content to at least one label before printing."
                } else if !can_print {
                    disabled_reason
                } else {
                    "Send the previewed job to the connected printer with the chosen cut mode and copy count."
                };
                if ui
                    .add_enabled(can_submit, primary_btn)
                    .on_hover_text(tip)
                    .on_disabled_hover_text(tip)
                    .clicked()
                {
                    confirm_print = true;
                }

                if ui
                    .button("Close")
                    .on_hover_text("Close Print Preview without printing")
                    .clicked()
                {
                    close_clicked = true;
                }

                ui.add_space(8.0);
                let status = if !can_print && state.status_message == "Ready" {
                    disabled_reason
                } else {
                    state.status_message.as_str()
                };
                let status_color = if state.status_message.starts_with("Render error:")
                    || state.status_message.contains("failed")
                    || state.status_message.contains("error")
                    || state.status_message.contains("timed out")
                {
                    crate::theme::DANGER
                } else {
                    crate::theme::TEXT_SECONDARY
                };
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(status)
                            .small()
                            .color(status_color),
                    )
                    .truncate(),
                )
                .on_hover_text(status);
            });

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);

            // --- Stacked label previews ---
            if item_count == 0 {
                ui.add_space(24.0);
                ui.vertical_centered(|ui| {
                    ui.strong("Nothing to print yet");
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(
                            "Add text, shapes, symbols, or images to a label—or load a CSV file above.",
                        )
                        .color(crate::theme::TEXT_SECONDARY),
                    );
                });
            } else {
                if pages > 1 {
                    ui.horizontal(|ui| {
                        if ui.add_enabled(page > 0, egui::Button::new("Previous")).clicked() {
                            state.print_preview.page -= 1;
                        }
                        ui.label(format!("Preview page {} of {pages}", page + 1));
                        if ui.add_enabled(page + 1 < pages, egui::Button::new("Next")).clicked() {
                            state.print_preview.page += 1;
                        }
                        ui.small("Confirm prints all pages.");
                    });
                }
                egui::ScrollArea::vertical()
                    .id_salt(("print_rows", page))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let items = state.print_preview.active_items();
                        for (idx, item) in items.iter().enumerate().skip(page * PER_PAGE).take(PER_PAGE) {
                            egui::Frame::NONE
                                .fill(crate::theme::CARD_BG)
                                .stroke(egui::Stroke::new(1.0, crate::theme::BORDER))
                                .corner_radius(egui::CornerRadius::same(6))
                                .inner_margin(egui::Margin::same(10))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let label = format!("Label {}", item.index);
                                        ui.strong(&label);
                                        if !item.summary.is_empty() && item.summary != label {
                                            ui.label(
                                                egui::RichText::new(&item.summary)
                                                    .color(crate::theme::TEXT_SECONDARY),
                                            );
                                        }
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                let single_tip = if can_print {
                                                    "Print just 1 copy of this label immediately."
                                                } else {
                                                    disabled_reason
                                                };
                                                if ui
                                                    .add_enabled(
                                                        can_print,
                                                        egui::Button::new("Print 1"),
                                                    )
                                                    .on_hover_text(single_tip)
                                                    .on_disabled_hover_text(single_tip)
                                                    .clicked()
                                                {
                                                    print_single = Some(idx);
                                                }
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "{:.1} mm",
                                                        item.length_mm
                                                    ))
                                                    .small()
                                                    .color(crate::theme::TEXT_SECONDARY),
                                                );
                                            },
                                        );
                                    });
                                    ui.add_space(6.0);
                                    match &item.texture {
                                        Some(tex) => {
                                            let [w, h] = tex.size();
                                            let max_w = (ui.available_width() - 8.0).max(64.0);
                                            let max_h = 128.0_f32;
                                            let scale = (max_w / w as f32)
                                                .min(max_h / h as f32)
                                                .min(1.5);
                                            egui::Frame::NONE
                                                .fill(egui::Color32::WHITE)
                                                .stroke(egui::Stroke::new(
                                                    1.0,
                                                    crate::theme::BORDER_STRONG,
                                                ))
                                                .corner_radius(egui::CornerRadius::same(2))
                                                .inner_margin(egui::Margin::same(3))
                                                .show(ui, |ui| {
                                                    ui.add(
                                                        egui::Image::from_texture(tex)
                                                            .fit_to_exact_size(egui::vec2(
                                                                w as f32 * scale,
                                                                h as f32 * scale,
                                                            )),
                                                    );
                                                });
                                        }
                                        None => {
                                            ui.label("(preview unavailable)");
                                        }
                                    }
                                });
                            ui.add_space(8.0);
                        }
                    });
            }
        });

    state.print_preview.open = open && !close_clicked;

    if let Some(path) = adjacent {
        actions.push(PrintPreviewAction::LoadCsv(path));
    }
    if clear_csv {
        actions.push(PrintPreviewAction::ClearCsv);
    }
    if pick_csv
        && let Some(path) = rfd::FileDialog::new()
            .add_filter("CSV", &["csv"])
            .pick_file()
    {
        actions.push(PrintPreviewAction::LoadCsv(path));
    }
    if let Some(idx) = print_single {
        actions.push(PrintPreviewAction::PrintSingleItem(idx));
    }
    if confirm_print {
        actions.push(PrintPreviewAction::ConfirmPrintAll);
    }
    actions
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    use crate::app::PtouchApp;
    use crate::panels::toolbar::{ToolbarAction, execute_action};
    use crate::state::{PrinterCommand, PrinterTarget};

    fn test_app_with_printer() -> (PtouchApp, mpsc::Receiver<PrinterCommand>) {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (_resp_tx, resp_rx) = mpsc::channel();
        let mut frame = [0u8; 32];
        frame[0] = 0x80;
        frame[1] = 0x20;
        frame[2] = b'B';
        frame[3] = 0x30;
        frame[4] = 0x7f; // PT-E560BT
        frame[10] = 24;
        frame[11] = 0x01;
        let bt_status = ptouch_core::PrinterStatus::from_bytes(&frame);
        let mut state = AppState {
            printer_cmd_tx: Some(cmd_tx),
            printer_connected: true,
            printer_target: PrinterTarget::Bluetooth {
                name: "PT-E560BT_4402".into(),
                address: "20:70:6A:20:00:00".into(),
            },
            preview_status: bt_status,
            tape_width_mm: 24,
            tape_width_px: 128,
            printer_max_px: 128,
            printer_dpi: 180,
            ..Default::default()
        };
        state.add_text();
        let app = PtouchApp::from_parts(state, resp_rx);
        (app, cmd_rx)
    }

    #[test]
    fn open_print_preview_refreshes_and_submits_copies_with_cut_mode() {
        let (mut app, cmd_rx) = test_app_with_printer();
        execute_action(&mut app.state, ToolbarAction::OpenPrintPreview);
        assert!(app.state.print_preview.open);
        assert!(app.state.print_preview.needs_refresh);

        app.refresh_print_preview_items();
        assert_eq!(app.state.print_preview.active_items().len(), 1);
        assert!(app.state.print_preview.active_items()[0].length_mm > 0.0);

        app.state.print_preview.copies = 3;
        app.state.print_preview.cut_mode = CutMode::FullCutEach;
        app.state.print_preview.margin = MarginPreset::Tight;
        app.submit_print_preview_job(None);

        let cmd = cmd_rx.try_recv().expect("expected PrintBatch command");
        match cmd {
            PrinterCommand::PrintBatch {
                raster_rows,
                options,
                ..
            } => {
                assert_eq!(raster_rows.len(), 3);
                assert_eq!(options.cut_mode, CutMode::FullCutEach);
                assert_eq!(options.trailing_margin_dots, Some(14));
                assert_eq!(options.media_width, 24);
            }
            _ => panic!("expected PrintBatch"),
        }
    }

    #[test]
    fn print_single_item_sends_one_copy_even_when_copies_gt_one() {
        let (mut app, cmd_rx) = test_app_with_printer();
        app.refresh_print_preview_items();
        app.state.print_preview.copies = 5;
        app.state.print_preview.cut_mode = CutMode::ContinuousStrip;
        app.state.print_preview.margin = MarginPreset::Wide;
        app.submit_print_preview_job(Some(0));

        let cmd = cmd_rx.try_recv().expect("expected Print command");
        match cmd {
            PrinterCommand::Print { options, .. } => {
                assert_eq!(options.cut_mode, CutMode::ContinuousStrip);
                assert_eq!(options.trailing_margin_dots, Some(36));
            }
            _ => panic!("expected single Print"),
        }
    }

    #[test]
    fn e560bt_feed_resolution_preserves_length_on_flexible_id() {
        let (mut app, rx) = test_app_with_printer();
        let status = app.state.preview_status.as_mut().unwrap();
        for media in [0x03, 0x04, 0x11, 0x17, 0xff] {
            status.media_type = media;
            assert!(!status.supports_e560bt_high_res());
        }
        for media in [0x01, 0x13, 0x14] {
            status.media_type = media;
            assert!(status.supports_e560bt_high_res());
        }
        app.state.printer_quality_modes = true;
        app.state.print_quality = ptouch_core::PrintQuality::HighRes;
        app.state.set_track_manual_width(0, Some(80.0));
        app.refresh_print_preview_items();
        assert!((app.state.print_preview.active_items()[0].length_mm - 80.).abs() < 0.1);
        app.submit_print_preview_job(None);
        let PrinterCommand::Print {
            options,
            raster_lines,
            ..
        } = rx.try_recv().unwrap()
        else {
            panic!()
        };
        assert_eq!(options.quality, ptouch_core::PrintQuality::HighRes);
        assert_eq!(raster_lines.len(), 1134);
        assert!(raster_lines.iter().all(|line| line.len() == 16));
    }
    #[test]
    fn preview_honors_usb_no_cut() {
        let (mut app, rx) = test_app_with_printer();
        app.state.printer_target = PrinterTarget::Usb;
        app.state.auto_cut = false;
        execute_action(&mut app.state, ToolbarAction::OpenPrintPreview);
        app.refresh_print_preview_items();
        app.submit_print_preview_job(None);
        let PrinterCommand::Print { options, .. } = rx.try_recv().unwrap() else {
            panic!()
        };
        assert!(!options.precut && options.chain_print && !options.half_cut);
    }

    #[test]
    fn csv_preview_width_matches_printed_page() {
        let (mut app, rx) = test_app_with_printer();
        app.state.set_track_manual_width(0, Some(180.0));
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("name.csv");
        std::fs::write(&file, "name\nMike\n").unwrap();
        if let ptouch_render::document::LabelElement::Object(o) = &mut app.state.elements[0] {
            let ptouch_render::document::ObjectContent::Text { content, .. } = &mut o.content
            else {
                panic!()
            };
            *content = "{{name}}".into();
        }
        assert!(!app.state.document().placeholders().is_empty());
        let csv = load_csv_batch(
            &app.state.document(),
            &file,
            app.state.tracks[app.state.active_track].id,
        )
        .unwrap();

        app.state.print_preview.csv_batch = Some(csv);
        app.refresh_print_preview_items();
        let preview_mm = app.state.print_preview.active_items()[0].length_mm;
        assert!((preview_mm - 180.).abs() < 0.15);
        app.submit_print_preview_job(None);
        let PrinterCommand::Print { raster_lines, .. } = rx.try_recv().unwrap_or_else(|e| {
            panic!(
                "preview={preview_mm} error={e} {}",
                app.state.status_message
            )
        }) else {
            panic!()
        };
        let print_mm = raster_lines.len() as f32 * 25.4 / 180.;
        assert!((preview_mm - print_mm).abs() < 0.15);
    }

    #[test]
    fn adjacent_csv_requires_an_explicit_choice() {
        let (mut app, _) = test_app_with_printer();
        let s = &mut app.state;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.ptl");
        assert!(crate::file_workflow::save_to(
            s,
            crate::document_session::SaveKind::SaveAs,
            Some(&path)
        ));
        assert!(s.document().placeholders().is_empty());
        std::fs::write(path.with_extension("csv"), "name\nMike\nMary\n").unwrap();
        crate::file_workflow::open_path(s, &path).unwrap();
        assert!(!s.print_preview.open && s.print_preview.csv_batch.is_none());
    }
    #[test]
    fn network_copies_stay_in_one_job_with_half_cut_and_chain() {
        let (mut app, rx) = test_app_with_printer();
        app.state.printer_target = PrinterTarget::Network("192.0.2.5".into());
        app.state.print_preview.copies = 100;
        app.state.print_preview.cut_mode = CutMode::HalfCutCoil;
        app.state.print_preview.network_chain = true;
        app.refresh_print_preview_items();
        app.submit_print_preview_job(None);
        let PrinterCommand::Print { network_job, .. } = rx.try_recv().unwrap() else {
            panic!()
        };
        assert!(network_job.chain && network_job.half_cut);
        assert_eq!(network_job.copies, 100);
    }

    #[test]
    fn appended_templates_preview_only_the_new_labels_by_default() {
        let (mut app, _) = test_app_with_printer();
        let first = app.state.next_track_id;
        app.state.duplicate_track(0);
        app.state.duplicate_track(1);
        app.state.print_preview.generated = Some(first..app.state.next_track_id);
        app.state.print_preview.scope = PrintScope::Generated;
        app.refresh_print_preview_items();
        assert_eq!(app.state.print_preview.active_items().len(), 2);
        app.state.print_preview.scope = PrintScope::All;
        app.refresh_print_preview_items();
        assert_eq!(app.state.print_preview.active_items().len(), 3);
    }

    #[test]
    fn current_only_uses_active_pixels_and_batch_copies_share_storage() {
        let (mut app, rx) = test_app_with_printer();
        app.state.duplicate_track(0);
        app.state.set_track_manual_width(1, Some(80.));
        execute_action(&mut app.state, ToolbarAction::OpenPrintPreview);
        app.refresh_print_preview_items();
        assert_eq!(app.state.print_preview.active_items().len(), 1);
        app.state.set_track_manual_width(1, Some(90.));
        app.submit_print_preview_job(None);
        assert!(rx.try_recv().is_err());
        app.refresh_print_preview_items();
        app.state.print_preview.copies = 3;
        app.submit_print_preview_job(None);
        let PrinterCommand::PrintBatch { raster_rows, .. } = rx.try_recv().unwrap() else {
            panic!()
        };
        assert_eq!(raster_rows.len(), 3);
        assert!(Arc::ptr_eq(&raster_rows[0].bitmap, &raster_rows[2].bitmap));
        assert_eq!(raster_rows[0].lines().len(), 638);
    }
}
