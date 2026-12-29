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
use ptouch_render::document::{self, LabelDocument};
use ptouch_render::text::TextRenderer;

use crate::state::AppState;

/// One rendered label entry in the Print Preview list.
pub struct PreviewJobItem {
    /// 1-based display number.
    pub index: usize,
    /// Human-readable label title (track name or first CSV column).
    pub summary: String,
    /// Optional placeholder values (set for CSV rows; empty for editor tracks).
    pub values: Option<BTreeMap<String, String>>,
    /// Source track index when built from stacked editor labels.
    #[allow(dead_code)]
    pub track_index: Option<usize>,
    /// Physical length of the rendered label in millimeters.
    pub length_mm: f32,
    /// Rendered pixels pending texture upload.
    pub color_image: Option<egui::ColorImage>,
    /// Cached GPU texture for crisp preview display.
    pub texture: Option<egui::TextureHandle>,
}

impl std::fmt::Debug for PreviewJobItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreviewJobItem")
            .field("index", &self.index)
            .field("summary", &self.summary)
            .field("length_mm", &self.length_mm)
            .field("has_preview", &self.color_image.is_some())
            .finish()
    }
}

/// A loaded CSV batch attached to Print Preview.
#[derive(Debug)]
pub struct CsvBatchData {
    pub csv_path: PathBuf,
    pub rows: Vec<PreviewJobItem>,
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

/// Persistent settings for the Print Preview dialog.
#[derive(Debug)]
pub struct PrintPreviewState {
    pub open: bool,
    pub copies: u16,
    pub cut_mode: CutMode,
    pub margin: MarginPreset,
    /// Cached previews built from the editor's label tracks when no CSV is active.
    pub editor_items: Vec<PreviewJobItem>,
    /// Optional CSV batch; when present, overrides `editor_items` in the preview.
    pub csv_batch: Option<CsvBatchData>,
    /// Dirty flag telling `app.rs` to rebuild `editor_items` before displaying.
    pub needs_refresh: bool,
}

impl Default for PrintPreviewState {
    fn default() -> Self {
        Self {
            open: false,
            copies: 1,
            cut_mode: CutMode::HalfCutCoil,
            margin: MarginPreset::Standard,
            editor_items: Vec::new(),
            csv_batch: None,
            needs_refresh: true,
        }
    }
}

impl PrintPreviewState {
    /// Active list of items currently shown in Print Preview.
    pub fn active_items(&self) -> &[PreviewJobItem] {
        match &self.csv_batch {
            Some(csv) => &csv.rows,
            None => &self.editor_items,
        }
    }

    /// Mutable access to the active preview items (for lazy texture uploads).
    pub fn active_items_mut(&mut self) -> &mut [PreviewJobItem] {
        match &mut self.csv_batch {
            Some(csv) => &mut csv.rows,
            None => &mut self.editor_items,
        }
    }

    /// Clear any loaded CSV batch and cached previews (e.g. on New/Open).
    pub fn reset(&mut self) {
        self.open = false;
        self.csv_batch = None;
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

/// Render a single `LabelDocument` into a `PreviewJobItem`.
#[allow(clippy::too_many_arguments)]
pub fn render_preview_item(
    index: usize,
    summary: String,
    doc: &LabelDocument,
    width_px: u32,
    dpi: u16,
    renderer: &mut TextRenderer,
    values: Option<BTreeMap<String, String>>,
    track_index: Option<usize>,
) -> Result<PreviewJobItem, String> {
    render_preview_item_with_width(
        index,
        summary,
        doc,
        width_px,
        dpi,
        renderer,
        values,
        track_index,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn render_preview_item_with_width(
    index: usize,
    summary: String,
    doc: &LabelDocument,
    width_px: u32,
    dpi: u16,
    renderer: &mut TextRenderer,
    values: Option<BTreeMap<String, String>>,
    track_index: Option<usize>,
    manual_width_mm: Option<f64>,
) -> Result<PreviewJobItem, String> {
    render_preview_item_with_margins(
        index,
        summary,
        doc,
        width_px,
        dpi,
        renderer,
        values,
        track_index,
        manual_width_mm,
        (0.0, 0.0),
    )
}

#[allow(dead_code, clippy::too_many_arguments)]
pub fn render_preview_item_with_margins(
    index: usize,
    summary: String,
    doc: &LabelDocument,
    width_px: u32,
    dpi: u16,
    renderer: &mut TextRenderer,
    values: Option<BTreeMap<String, String>>,
    track_index: Option<usize>,
    manual_width_mm: Option<f64>,
    margins_mm: (f64, f64),
) -> Result<PreviewJobItem, String> {
    let rendered = document::render_document_with_margins(
        doc,
        width_px,
        dpi,
        renderer,
        manual_width_mm,
        margins_mm.0,
        margins_mm.1,
    )
    .map_err(|e| format!("Label {index} failed to render: {e}"))?;
    let bitmap = rendered
        .bitmap
        .ok_or_else(|| format!("Label {index} has no printable content"))?;
    Ok(preview_item_from_bitmap(
        index,
        summary,
        &bitmap,
        dpi,
        values,
        track_index,
    ))
}

#[allow(dead_code)]
pub fn preview_item_from_bitmap(
    index: usize,
    summary: String,
    bitmap: &ptouch_render::bitmap::LabelBitmap,
    dpi: u16,
    values: Option<BTreeMap<String, String>>,
    track_index: Option<usize>,
) -> PreviewJobItem {
    preview_item_from_bitmap_stretched(index, summary, bitmap, dpi, 1, values, track_index)
}

pub fn preview_item_from_bitmap_stretched(
    index: usize,
    summary: String,
    bitmap: &ptouch_render::bitmap::LabelBitmap,
    dpi: u16,
    stretch_y: u32,
    values: Option<BTreeMap<String, String>>,
    track_index: Option<usize>,
) -> PreviewJobItem {
    let length_mm = bitmap.width() as f32 / dpi as f32 * 25.4;
    let rgba = bitmap.to_rgba_image_stretched_y(stretch_y);
    let color_image = egui::ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        &rgba.into_raw(),
    );
    PreviewJobItem {
        index,
        summary,
        values,
        track_index,
        length_mm,
        color_image: Some(color_image),
        texture: None,
    }
}

/// Read a CSV, validate placeholders against `doc`, and render every row offline.
pub fn load_csv_batch(
    doc: &LabelDocument,
    csv_path: &Path,
    width_px: u32,
    dpi: u16,
) -> Result<CsvBatchData, String> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .flexible(true)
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

    let mut renderer = TextRenderer::new();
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

        let mut row_doc = doc.clone();
        row_doc.apply_values(&values);
        let item = render_preview_item(
            i + 1,
            summary,
            &row_doc,
            width_px,
            dpi,
            &mut renderer,
            Some(values),
            None,
        )?;
        rows.push(item);
    }

    if rows.is_empty() {
        return Err("The CSV contains no data rows.".into());
    }
    Ok(CsvBatchData {
        csv_path: csv_path.to_path_buf(),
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

    // Lazily upload pending preview textures (NEAREST keeps thermal dots crisp).
    for item in state.print_preview.active_items_mut() {
        if item.texture.is_none()
            && let Some(image) = item.color_image.take()
        {
            let id = format!("print_preview_tex_{}_{}", item.index, item.summary);
            item.texture = Some(ctx.load_texture(id, image, egui::TextureOptions::NEAREST));
        }
    }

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
                            state
                                .printer_model
                                .as_deref()
                                .unwrap_or("Printer ready")
                                .to_string(),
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
                    ui.horizontal(|ui| {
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
                                .range(1..=99)
                                .speed(0.2),
                        )
                        .on_hover_text("Number of copies of this label set to print");
                        if ui
                            .add_enabled(state.print_preview.copies < 99, egui::Button::new("+"))
                            .on_hover_text("Increase number of copies")
                            .clicked()
                        {
                            state.print_preview.copies = (state.print_preview.copies + 1).min(99);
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
                                    if ui
                                        .selectable_value(
                                            &mut state.print_preview.cut_mode,
                                            mode,
                                            cut_mode_label(mode),
                                        )
                                        .on_hover_text(cut_mode_description(mode))
                                        .changed()
                                    {
                                        state.remember_current_printer_profile();
                                    }
                                }
                            })
                            .response
                            .on_hover_text(cut_mode_description(current_cut));

                        ui.add_space(10.0);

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
                            egui::RichText::new(cut_mode_description(state.print_preview.cut_mode))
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
                let can_submit = can_print && total_labels > 0;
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
                        egui::RichText::new(&state.status_message)
                            .small()
                            .color(status_color),
                    )
                    .truncate(),
                )
                .on_hover_text(&state.status_message);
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
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for (idx, item) in state.print_preview.active_items().iter().enumerate() {
                            egui::Frame::NONE
                                .fill(crate::theme::CARD_BG)
                                .stroke(egui::Stroke::new(1.0, crate::theme::BORDER))
                                .corner_radius(egui::CornerRadius::same(6))
                                .inner_margin(egui::Margin::same(10))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.strong(format!("Label {}", item.index));
                                        if !item.summary.is_empty() {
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
                                                .clamp(0.25, 1.5);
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
}
