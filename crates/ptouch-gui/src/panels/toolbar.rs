// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Top toolbar panel with element addition and action buttons.

use std::path::PathBuf;

use log::{error, info};

use ptouch_core::network::NetworkJob;
use ptouch_render::document::LabelDocument;
use ptouch_render::raster;

use crate::state::{AppState, LabelElement, PrinterCommand};

/// Toolbar actions run after properties commit pending keyboard edits.
#[derive(Clone)]
pub enum ToolbarAction {
    Undo,
    Redo,
    Convert,
    AddText,
    AddImage,
    AddLine,
    AddRectangle,
    AddEllipse,
    AddCircle,
    AddTriangle,
    AddFrame(ptouch_render::frame::FrameKind),
    AddTable,
    AddBarcode(ptouch_render::barcode::BarcodeSymbology),
    OpenSymbols,
    OpenTemplates(Option<crate::templates_dialog::TemplateTab>),
    #[allow(dead_code)]
    AddSymbol(String),
    CutMark,
    Padding,
    ToggleCalibration,
    RefreshPrinter,
    TogglePrinterDrawer,
    RestoreLabel,
    UndoImport,
    #[cfg(unix)]
    ToggleMcp,
    OpenPrintPreview,
    #[allow(dead_code)]
    Print,
    Feed,
    Cancel,
    Export,
    Save,
    SaveAs,
    New,
    Open,
    ImportLbx,
    OpenRecent(usize),
    ClearRecent,
    Info,
}

/// Render the toolbar without consuming a document that still has pending edits.
pub fn show_toolbar(ui: &mut egui::Ui, state: &AppState) -> Option<ToolbarAction> {
    let mut action = None;
    if ui.available_width() < 900.0 {
        ui.set_min_height(ui.spacing().interact_size.y * 2.0 + ui.spacing().item_spacing.y);
    }
    if !state.is_free_layout() {
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("Legacy objects (format v{})", state.document_version));
            if ui.button("Convert to free layout")
                .on_hover_text("Fix every object's current position in millimeters. Natural font sizing and rotated image fitting may change; review the preview before saving.")
                .clicked() { action = Some(ToolbarAction::Convert); }
            ui.small("Legacy spacing stays unchanged until converted.");
        });
    }
    ui.horizontal_wrapped(|ui| {
        ui.menu_button("File", |ui| {
            for (label, command) in [
                ("New", ToolbarAction::New),
                ("Open", ToolbarAction::Open),
                ("Import .lbx...", ToolbarAction::ImportLbx),
            ] {
                if ui.button(label).clicked() {
                    action = Some(command);
                    ui.close();
                }
            }
            #[cfg(unix)]
            let mut enabled = state.mcp_enabled;
            #[cfg(unix)]
            if ui.checkbox(&mut enabled, "Allow local MCP access")
                .on_hover_text("Let local MCP clients read and update this window until you disconnect or quit. Printing still requires your confirmation.")
                .changed() {
                action = Some(ToolbarAction::ToggleMcp);
                ui.close();
            }
            if crate::ipc::can_undo_import(state) && ui.button("Undo MCP import").clicked() {
                action = Some(ToolbarAction::UndoImport);
                ui.close();
            }
            if state.removed_track.is_some() && ui.button("Restore removed label").clicked(){action=Some(ToolbarAction::RestoreLabel);ui.close();}
            ui.add_enabled_ui(!state.recent_files.paths().is_empty(), |ui| {
                ui.menu_button("Open Recent", |ui| {
                    ui.set_max_width(420.0);
                    for (index, path) in state.recent_files.paths().iter().enumerate() {
                        let response = ui
                            .push_id(index, |ui| {
                                ui.add(
                                    egui::Button::new(state.recent_files.caption(path))
                                        .wrap_mode(egui::TextWrapMode::Truncate),
                                )
                                .on_hover_text(crate::recent_files::display_path(path))
                            })
                            .inner;
                        if response.clicked() {
                            action = Some(ToolbarAction::OpenRecent(index));
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui.button("Clear Recent Files").clicked() {
                        action = Some(ToolbarAction::ClearRecent);
                        ui.close();
                    }
                });
            });
            for (label, command) in [
                ("Save", ToolbarAction::Save),
                ("Save As", ToolbarAction::SaveAs),
            ] {
                if ui.button(label).clicked() {
                    action = Some(command);
                    ui.close();
                }
            }
            ui.separator();
            if ui
                .add_enabled(
                    state.preview_bitmap.is_some() && !state.needs_rerender,
                    egui::Button::new("Export Image"),
                )
                .clicked()
            {
                action = Some(ToolbarAction::Export);
                ui.close();
            }
        });
        ui.separator();
        if ui
            .add_enabled(state.history.can_undo(), egui::Button::new("Undo"))
            .on_hover_text("Undo the last edit (Ctrl+Z)")
            .clicked()
        {
            action = Some(ToolbarAction::Undo);
        }
        if ui
            .add_enabled(state.history.can_redo(), egui::Button::new("Redo"))
            .on_hover_text("Redo the undone edit (Ctrl+Y or Ctrl+Shift+Z)")
            .clicked()
        {
            action = Some(ToolbarAction::Redo);
        }
        ui.add_space(4.0);
        if ui
            .button("Add Text")
            .on_hover_text("Insert a new text box onto the active label")
            .clicked()
        {
            action = Some(ToolbarAction::AddText);
        }
        if ui
            .button("Add Image")
            .on_hover_text("Insert a PNG, JPEG, or SVG image onto the active label")
            .clicked()
        {
            action = Some(ToolbarAction::AddImage);
        }
        ui.menu_button("Insert", |ui| {
            if ui
                .add_enabled(state.is_free_layout(), egui::Button::new("Line"))
                .on_hover_text("Add a printed line (free layout only)")
                .clicked()
            {
                action = Some(ToolbarAction::AddLine);
                ui.close();
            }
            ui.add_enabled_ui(state.is_free_layout(), |ui| {
                ui.menu_button("Shape", |ui| {
                    for (label, command) in [
                        ("Rectangle", ToolbarAction::AddRectangle),
                        ("Ellipse", ToolbarAction::AddEllipse),
                        ("Circle", ToolbarAction::AddCircle),
                        ("Triangle", ToolbarAction::AddTriangle),
                    ] {
                        if ui.button(label).clicked() {
                            action = Some(command);
                            ui.close();
                        }
                    }
                });
                ui.menu_button("Frame", |ui| {
                    ui.label("Geometric");
                    for &kind in ptouch_render::frame::FrameKind::GEOMETRIC {
                        if ui.button(kind.label()).clicked() {
                            action = Some(ToolbarAction::AddFrame(kind));
                            ui.close();
                        }
                    }
                    ui.separator();
                    ui.label("Decorative");
                    for &kind in ptouch_render::frame::FrameKind::DECORATIVE {
                        if ui.button(kind.label()).clicked() {
                            action = Some(ToolbarAction::AddFrame(kind));
                            ui.close();
                        }
                    }
                });
                if ui
                    .button("Table")
                    .on_hover_text("Insert a native grid table onto the active label")
                    .clicked()
                {
                    action = Some(ToolbarAction::AddTable);
                    ui.close();
                }
                ui.menu_button("Barcode / QR", |ui| {
                    ui.label("2D Matrix");
                    for &sym in ptouch_render::barcode::BarcodeSymbology::TWO_D {
                        if ui.button(sym.label()).clicked() {
                            action = Some(ToolbarAction::AddBarcode(sym));
                            ui.close();
                        }
                    }
                    ui.separator();
                    ui.label("1D Linear");
                    for &sym in ptouch_render::barcode::BarcodeSymbology::ONE_D {
                        if ui.button(sym.label()).clicked() {
                            action = Some(ToolbarAction::AddBarcode(sym));
                            ui.close();
                        }
                    }
                });
            });
            ui.separator();
            if ui
                .button("Cut Mark (printed guide)")
                .on_hover_text("Add a printed vertical guide line (visual only; does not trigger the cutter)")
                .clicked()
            {
                action = Some(ToolbarAction::CutMark);
                ui.close();
            }
        })
        .response
        .on_hover_text("Insert a line, geometric shape, standalone decorative frame, table, barcode/QR, or printed cut guide");
        if ui
            .add(egui::Button::selectable(
                state.symbol_picker.open,
                "Symbols & Icons…",
            ))
            .on_hover_text(
                "Browse electrical wiring icons, safety warnings, prohibited signage, IT/AV icons, arrows, math, Greek, super/subscript, currency, and any Unicode character",
            )
            .clicked()
        {
            action = Some(ToolbarAction::OpenSymbols);
        }
        ui.add_enabled_ui(state.is_free_layout(), |ui| {
            ui.menu_button("QR / Barcode", |ui| {
                ui.weak("2D Matrix Codes");
                for &sym in ptouch_render::barcode::BarcodeSymbology::TWO_D {
                    if ui.button(sym.label()).clicked() {
                        action = Some(ToolbarAction::AddBarcode(sym));
                        ui.close();
                    }
                }
                ui.separator();
                ui.weak("1D Linear Barcodes");
                for &sym in ptouch_render::barcode::BarcodeSymbology::ONE_D {
                    if ui.button(sym.label()).clicked() {
                        action = Some(ToolbarAction::AddBarcode(sym));
                        ui.close();
                    }
                }
                ui.separator();
                ui.weak("Structured Generators");
                if ui.button("Wi-Fi QR Card…").clicked() {
                    action = Some(ToolbarAction::OpenTemplates(Some(
                        crate::templates_dialog::TemplateTab::WifiQr,
                    )));
                    ui.close();
                }
                if ui.button("IT / Asset Barcode Tag…").clicked() {
                    action = Some(ToolbarAction::OpenTemplates(Some(
                        crate::templates_dialog::TemplateTab::AssetTag,
                    )));
                    ui.close();
                }
            })
            .response
            .on_hover_text(
                "Insert a scannable QR Code, Data Matrix, Code 128, Code 39, Code 93, EAN-13, EAN-8, UPC-A, ITF, or Codabar barcode",
            );
        });
        if ui
            .add(egui::Button::selectable(
                state.templates_dialog.open,
                "Templates…",
            ))
            .on_hover_text(
                "Generate industry-standard labels: Wi-Fi QR cards, IT/Asset tags, TIA-606 cable flags & wraps, exact-pitch RJ45/DIN rail/terminal strips, ANSI safety warnings, parts bins, and serialized batches",
            )
            .clicked()
        {
            action = Some(ToolbarAction::OpenTemplates(None));
        }
        if !state.is_free_layout() && ui.button("Padding").clicked() {
            action = Some(ToolbarAction::Padding);
        }
        ui.add_space(4.0);
        let ready = state.printer_ready_for_output();
        let has_printable = crate::output_tools::preview_ready(state)
            || state.any_printable_track()
            || state.print_preview.csv_batch.is_some();
        let print_btn = if has_printable {
            egui::Button::new(
                egui::RichText::new("Print…")
                    .strong()
                    .color(egui::Color32::WHITE),
            )
            .fill(crate::theme::ACCENT)
        } else {
            egui::Button::new("Print…")
        };
        if ui
            .add_enabled(has_printable, print_btn)
            .on_hover_text(
                "Open Print Preview to choose copies, cut mode, margin, and confirm before printing (Ctrl+P)",
            )
            .on_disabled_hover_text("Add content to a label before printing.")
            .clicked()
        {
            action = Some(ToolbarAction::OpenPrintPreview);
        }
        let cal_label = if state.calibration_enabled {
            format!("Calibration ({:+.1}mm)", state.calibration.offset_mm)
        } else {
            "Calibration".to_string()
        };
        if ui
            .add(egui::Button::selectable(state.calibration_open, cal_label))
            .on_hover_text(
                "Open Position Calibration with a live visual schematic to align print offset with the cutter",
            )
            .clicked()
        {
            action = Some(ToolbarAction::ToggleCalibration);
        }
        if ui
            .add_enabled(
                ready && state.printer_target.is_usb(),
                egui::Button::new("Feed & Cut"),
            )
            .on_hover_text("Advance tape and trigger the cutter (USB printers only)")
            .clicked()
        {
            action = Some(ToolbarAction::Feed);
        }
        if state.operation_in_progress
            && state.printer_target.is_usb()
            && ui
                .button("Cancel")
                .on_hover_text("Cancel the in-progress USB print job")
                .clicked()
        {
            action = Some(ToolbarAction::Cancel);
        }
        ui.add_space(4.0);

        // Compact live printer status indicator pill + quick refresh for cartridge swaps.
        let (pill_dot, pill_text, pill_tip) = if state.printer_connected {
            let model = state
                .printer_model
                .as_deref()
                .unwrap_or("Connected")
                .split(':')
                .next()
                .unwrap_or("Connected")
                .trim();
            let w_str = if state.tape_width_mm == 4 {
                "3.5".to_string()
            } else {
                state.tape_width_mm.to_string()
            };
            let dpi_label = if state.is_high_res_180x360() {
                "180×360 DPI".to_string()
            } else {
                format!("{} DPI", state.target_dpi())
            };
            (
                crate::theme::SUCCESS,
                format!("   {model} · {w_str}mm · {dpi_label}"),
                "Printer connected — click to expand or collapse connection controls in the sidebar",
            )
        } else if state.connecting {
            (
                crate::theme::ACCENT,
                "   Connecting…".to_string(),
                "Querying printer status…",
            )
        } else {
            let status = state
                .printer_status
                .as_deref()
                .unwrap_or("Not connected");
            (
                crate::theme::WARNING,
                format!("   {status}"),
                "Click to open printer connection controls in the sidebar",
            )
        };
        let pill_resp = ui
            .add(
                egui::Button::new(egui::RichText::new(pill_text).small().color(pill_dot))
                    .fill(crate::theme::CARD_BG)
                    .stroke(egui::Stroke::new(1.0, crate::theme::BORDER)),
            )
            .on_hover_text(pill_tip);
        ui.painter().circle_filled(
            egui::pos2(pill_resp.rect.left() + 9.0, pill_resp.rect.center().y),
            3.5,
            pill_dot,
        );
        if pill_resp.clicked() {
            action = Some(ToolbarAction::TogglePrinterDrawer);
        }
        if state.printer_cmd_tx.is_some()
            && ui
                .add_enabled(!state.is_printer_busy(), egui::Button::new("↻"))
                .on_hover_text("Refresh printer status & detect tape cartridge swaps")
                .clicked()
        {
            action = Some(ToolbarAction::RefreshPrinter);
        }
        if ui
            .button("Info")
            .on_hover_text("About P-Touch Label Printer & keyboard shortcuts")
            .clicked()
        {
            action = Some(ToolbarAction::Info);
        }
    });
    action
}

pub struct NetworkForm {
    pub copies: String,
    pub half_cut: bool,
    pub chain: bool,
}

impl Default for NetworkForm {
    fn default() -> Self {
        Self {
            copies: "1".into(),
            half_cut: false,
            chain: false,
        }
    }
}

impl NetworkForm {
    pub fn job(&self) -> Option<NetworkJob> {
        let job = NetworkJob {
            copies: self.copies.trim().parse().ok()?,
            half_cut: self.half_cut,
            chain: self.chain,
        };
        job.validate().ok().map(|()| job)
    }
}

/// Gaps are full cuts, dashed lines are half cuts, a tail stays attached.
/// Keep the accompanying text visible for users who cannot see the diagram.
fn cut_preview(ui: &mut egui::Ui, job: Option<NetworkJob>) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), egui::Sense::hover());
    let Some(job) = job else { return };
    let ink = egui::Color32::from_gray(38);
    let paper = egui::Color32::from_gray(230);
    let count = job.copies.min(3);
    let width = 68.0;
    let gap = if job.half_cut || job.chain { 0.0 } else { 7.0 };
    let painter = ui.painter();
    for i in 0..count {
        let left = rect.left() + i as f32 * (width + gap);
        let label = egui::Rect::from_min_size(
            egui::pos2(left, rect.top()),
            egui::vec2(width, rect.height()),
        );
        painter.rect_filled(label, 0.0, paper);
        let text = if i == count - 1 {
            job.copies.to_string()
        } else if i == 1 && job.copies > 3 {
            "…".into()
        } else {
            (i + 1).to_string()
        };
        painter.text(
            label.center(),
            egui::Align2::CENTER_CENTER,
            text,
            egui::FontId::proportional(13.0),
            ink,
        );
        if job.half_cut && i > 0 {
            for offset in (2..24).step_by(5) {
                let top = egui::pos2(left, rect.top() + offset as f32);
                painter.line_segment([top, top + egui::vec2(0.0, 3.0)], (1.5, ink));
            }
        }
        if job.chain && i == count - 1 {
            let tail =
                egui::Rect::from_min_size(label.right_top(), egui::vec2(36.0, rect.height()));
            painter.rect_filled(tail, 0.0, paper);
            painter.arrow(
                tail.left_center() + egui::vec2(4.0, 0.0),
                egui::vec2(24.0, 0.0),
                (1.6, ink),
            );
        }
    }
}

/// A fresh form for every submission. Never carry a large count into the next job.
pub fn network_dialog(ctx: &egui::Context, state: &mut AppState) {
    let Some(mut form) = state.network_dialog.take() else {
        return;
    };
    let crate::state::PrinterTarget::Network(address) = &state.printer_target else {
        return;
    };
    if !state.printer_ready_for_output() || state.pending_file_action.is_some() {
        return;
    }
    let mut cancel = false;
    let mut send = None;
    let response = egui::Modal::new(egui::Id::new("network_print")).show(ctx, |ui| {
        ui.set_width(396.0);
        ui.spacing_mut().item_spacing.y = 7.0;
        ui.heading("Print over Wi-Fi");
        ui.label(format!(
            "{} · {}",
            state.printer_model.as_deref().unwrap_or("PT-P900W"),
            address.trim()
        ));
        ui.separator();
        ui.horizontal(|ui| {
            let label = ui.label("Copies");
            ui.add(egui::TextEdit::singleline(&mut form.copies).desired_width(54.0))
                .labelled_by(label.id);
            ui.label("1 to 100 identical labels");
        });
        ui.checkbox(
            &mut form.half_cut,
            "Half cut · keep the backing intact between copies",
        );
        ui.checkbox(&mut form.chain, "Chain printing · leave the strip attached");
        ui.separator();
        let job = form.job();
        cut_preview(ui, job);
        ui.label(match job {
            None => "Check the quantity to preview the cuts.",
            Some(job) if job.copies == 1 => "One label. Half cut only applies between copies.",
            Some(job) if job.half_cut => "Dashed lines show half cuts on a single backing.",
            Some(job) if job.chain => "One continuous strip without cuts between copies.",
            Some(_) => "Each label is cut off separately.",
        });
        ui.strong(if form.chain {
            "Finish with Feed & Cut on the printer."
        } else {
            "The printer will cut after the last label."
        });
        ui.separator();
        if job.is_none() {
            ui.colored_label(
                ui.visuals().error_fg_color,
                "Enter a whole number from 1 to 100.",
            );
        } else {
            ui.label("Use standard TZe tape. Try two copies before a long run.");
        }
        ui.horizontal(|ui| {
            cancel = ui
                .add_sized([82.0, 28.0], egui::Button::new("Cancel"))
                .clicked();
            let label = match job {
                Some(job) if job.copies == 1 => "Print 1 label".into(),
                Some(job) => format!("Print {} labels", job.copies),
                None => "Print".into(),
            };
            if ui
                .add_enabled(
                    job.is_some(),
                    egui::Button::new(label).min_size(egui::vec2(136.0, 28.0)),
                )
                .clicked()
            {
                send = job;
            }
        });
    });
    if cancel || response.should_close() {
        return;
    }
    if let Some(job) = send {
        submit(state, job);
    } else {
        state.network_dialog = Some(form);
    }
}

pub(crate) fn submit(state: &mut AppState, network_job: NetworkJob) {
    if !state.printer_ready_for_output() || state.needs_rerender {
        return;
    }
    if let Some(tx) = &state.printer_cmd_tx {
        let raster_lines = match crate::output_tools::prepare(state, true) {
            Ok(output) => raster::bitmap_to_raster_lines(&output, state.printer_max_px),
            Err(error) => {
                state.status_message = error.to_string();
                return;
            }
        };
        let cancellation = ptouch_core::CancellationToken::default();
        state.cancellation = Some(cancellation.clone());
        let usb = state.printer_target.is_usb();
        let options = ptouch_core::protocol::JobOptions {
            media_width: state.tape_width_mm,
            chain_print: usb && !state.auto_cut,
            precut: usb && state.auto_cut,
            quality: state.print_quality,
            ..Default::default()
        };
        if tx
            .send(PrinterCommand::Print {
                raster_lines,
                options,
                network_job,
                preview_status: state.preview_status.clone(),
                target: state.printer_target.clone(),
                cancellation,
            })
            .is_err()
        {
            state.cancellation = None;
            state.printer_connected = false;
            state.status_message = "Printer connection is unavailable. Restart the program.".into();
            return;
        }
        state.last_network_job = network_job;
        state.operation_in_progress = true;
        state.status_message = "Printing...".into();
    }
}

pub fn execute_action(state: &mut AppState, action: ToolbarAction) {
    match action {
        ToolbarAction::Info => state.info_open = true,
        ToolbarAction::Undo => state.history_step(false),
        ToolbarAction::Redo => state.history_step(true),
        ToolbarAction::Convert => match state.convert_to_free_layout() {
            Ok(()) => {
                state.status_message =
                    "Converted to free layout. Review text sizing and rotated images before saving."
                        .into()
            }
            Err(error) => state.status_message = format!("Conversion error: {error}"),
        },
        ToolbarAction::AddText => state.add_blank_text(),
        ToolbarAction::AddLine => state.add_line(),
        ToolbarAction::AddRectangle => {
            state.add_shape(ptouch_render::shape::ShapeKind::Rectangle, false);
        }
        ToolbarAction::AddEllipse => {
            state.add_shape(ptouch_render::shape::ShapeKind::Ellipse, false);
        }
        ToolbarAction::AddCircle => {
            state.add_shape(ptouch_render::shape::ShapeKind::Ellipse, true);
        }
        ToolbarAction::AddTriangle => {
            state.add_shape(ptouch_render::shape::ShapeKind::Triangle, false);
        }
        ToolbarAction::AddFrame(kind) => {
            state.add_frame(kind);
        }
        ToolbarAction::AddTable => {
            state.add_table();
        }
        ToolbarAction::AddBarcode(symbology) => {
            state.add_barcode(symbology);
        }
        ToolbarAction::OpenSymbols => {
            state.symbol_picker.open = !state.symbol_picker.open;
        }
        ToolbarAction::OpenTemplates(tab) => {
            if let Some(t) = tab {
                state.templates_dialog.tab = t;
                state.templates_dialog.open = true;
            } else {
                state.templates_dialog.open = !state.templates_dialog.open;
            }
        }
        ToolbarAction::AddSymbol(symbol) => {
            state.add_symbol(&symbol);
        }
        ToolbarAction::AddImage => {
            if let Some(path) = crate::widgets::image_file_dialog().pick_file() {
                match std::fs::read(&path) {
                    Ok(bytes) => {
                        if state.add_image_bytes(Some(path.clone()), bytes) {
                            info!("Loaded image: {}", path.display());
                        } else {
                            state.status_message = format!("Image load error: {}", path.display());
                        }
                    }
                    Err(error) => state.status_message = format!("Image read error: {error}"),
                }
            }
        }
        ToolbarAction::CutMark => state.add_cut_mark(),
        ToolbarAction::Padding => {
            state.elements.push(LabelElement::Padding { pixels: 20 });
            state.selected_element = Some(state.elements.len() - 1);
            state.mark_dirty();
        }
        ToolbarAction::ToggleCalibration => {
            state.calibration_open = !state.calibration_open;
        }
        ToolbarAction::RefreshPrinter => {
            if !state.is_printer_busy() && state.printer_cmd_tx.is_some() {
                state.request_printer_status();
                info!("Toolbar printer refresh requested");
            }
        }
        ToolbarAction::TogglePrinterDrawer => {
            state.connection_drawer_open = !state.connection_drawer_open;
        }
        #[cfg(unix)]
        ToolbarAction::ToggleMcp => state.mcp_enabled = !state.mcp_enabled,
        ToolbarAction::UndoImport => crate::ipc::undo_import(state),
        ToolbarAction::RestoreLabel => state.restore_removed_track(),
        ToolbarAction::OpenPrintPreview => {
            state.print_preview.open_current();
        }
        ToolbarAction::Print => {
            if state.printer_target.is_network() {
                if state.printer_ready_for_output() && !state.needs_rerender {
                    state
                        .network_dialog
                        .get_or_insert_with(NetworkForm::default);
                }
            } else {
                submit(state, NetworkJob::default());
            }
        }
        ToolbarAction::Feed => {
            if state.printer_ready_for_output()
                && state.printer_target.is_usb()
                && let Some(tx) = &state.printer_cmd_tx
            {
                let cancellation = ptouch_core::CancellationToken::default();
                state.cancellation = Some(cancellation.clone());
                let _ = tx.send(PrinterCommand::FeedAndCut {
                    media_width: state.tape_width_mm,
                    target: state.printer_target.clone(),
                    cancellation,
                });
                state.operation_in_progress = true;
                state.status_message = "Feeding & cutting...".into();
            }
        }
        ToolbarAction::Cancel => {
            if let Some(token) = &state.cancellation {
                token.cancel();
            }
            state.status_message = "Cancelling; sent data may still print".into();
        }
        ToolbarAction::Export => do_export_image(state),
        ToolbarAction::Save => {
            crate::file_workflow::save(state, crate::document_session::SaveKind::Save);
        }
        ToolbarAction::SaveAs => {
            crate::file_workflow::save(state, crate::document_session::SaveKind::SaveAs);
        }
        ToolbarAction::New => {
            crate::file_workflow::request(state, crate::file_workflow::FileAction::New)
        }
        ToolbarAction::Open => {
            crate::file_workflow::request(state, crate::file_workflow::FileAction::Open)
        }
        ToolbarAction::ImportLbx => {
            crate::file_workflow::request(state, crate::file_workflow::FileAction::ImportLbx)
        }
        ToolbarAction::OpenRecent(index) => {
            if let Some(path) = state.recent_files.paths().get(index).cloned() {
                crate::file_workflow::request(
                    state,
                    crate::file_workflow::FileAction::OpenPath(path),
                );
            }
        }
        ToolbarAction::ClearRecent => state.recent_files.clear(),
    }
}

pub(crate) fn apply_layout(state: &mut AppState, document: LabelDocument) -> Result<(), String> {
    // Reject before touching the current design: an unknown width must not
    // inherit the previous document's raster height or differ from CLI export.
    if ptouch_core::tape::find_tape(document.tape_width_mm, document.dpi).is_none() {
        return Err(format!(
            "Unknown saved tape width: {} mm",
            document.tape_width_mm
        ));
    }
    let old_preview_dpi = state.preview_render_dpi();
    state.document_version = document.version;
    state.design_dpi = document.dpi;
    if !state.printer_connected {
        state.preview_uses_printer = false;
    }
    state.apply_layout_tape(document.tape_width_mm);
    state.rescale_zoom_for_dpi(old_preview_dpi, state.preview_render_dpi());
    state.font_name = document.font_name;
    state.font_margin = document.font_margin;
    state.overall_flip_h = document.flip_h;
    state.overall_flip_v = document.flip_v;
    state.editor_generation = state.editor_generation.wrapping_add(1);
    state.elements = document.elements;
    state.file_view_generation = state.file_view_generation.wrapping_add(1);
    crate::output_tools::reset(state);
    state.select_canvas_target(None);
    state.selection.clear();
    state.selection_revision = state.selection_revision.wrapping_add(1);
    state.mark_dirty();
    Ok(())
}

/// Export the current label preview as an image file.
fn do_export_image(state: &mut AppState) {
    let bitmap = match crate::output_tools::prepare(state, false) {
        Ok(bitmap) => bitmap,
        Err(error) => {
            state.status_message = error;
            return;
        }
    };

    if let Some(path) = rfd::FileDialog::new()
        .add_filter("PNG", &["png"])
        .add_filter("JPEG", &["jpg", "jpeg"])
        .add_filter("BMP", &["bmp"])
        .add_filter("GIF", &["gif"])
        .add_filter("TIFF", &["tiff", "tif"])
        .add_filter("WebP", &["webp"])
        .set_file_name("label.png")
        .save_file()
    {
        let save_path: PathBuf = if path.extension().is_none() {
            path.with_extension("png")
        } else {
            path
        };
        match bitmap.save(&save_path) {
            Ok(()) => {
                crate::file_workflow::set_file_status(state, "Exported", &save_path);
                info!("Exported image: {}", save_path.display());
            }
            Err(e) => {
                state.status_message = format!("Save error: {}", e);
                error!("Image save error: {}", e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn info_is_ui_state_without_document_or_history_changes() {
        let mut state = crate::state::AppState::default();
        let document = state.document();
        let revision = state.edit_revision;
        super::execute_action(&mut state, super::ToolbarAction::Info);
        assert!(state.info_open);
        assert_eq!(state.document(), document);
        assert_eq!(state.edit_revision, revision);
        assert!(!state.history.can_undo());
        assert!(!state.history.can_redo());
        assert!(state.printer_cmd_tx.is_none());
    }

    use super::*;
    use crate::state::PrinterTarget;
    use ptouch_render::text::TextRenderer;

    #[test]
    fn usb_auto_cut_requests_precut_and_no_cut_chains_the_page() {
        for auto_cut in [true, false] {
            let (tx, rx) = std::sync::mpsc::channel();
            let mut bitmap = ptouch_render::bitmap::LabelBitmap::new(80, 76);
            bitmap.set_pixel(10, 3, true);
            let mut state = AppState {
                auto_cut,
                printer_connected: true,
                printer_max_px: 128,
                preview_bitmap: Some(bitmap),
                printer_cmd_tx: Some(tx),
                ..Default::default()
            };
            state.add_text();
            state.needs_rerender = false;
            execute_action(&mut state, ToolbarAction::Print);
            let PrinterCommand::Print { options, .. } = rx.try_recv().unwrap() else {
                panic!("expected print");
            };
            assert_eq!(options.precut, auto_cut);
            assert_eq!(options.chain_print, !auto_cut);
        }
    }

    #[test]
    fn print_calibration_matches_shared_output_without_editing_the_layout() {
        for offset in [None, Some(1.0), Some(-0.4), Some(-10.0)] {
            let (tx, rx) = std::sync::mpsc::channel();
            let mut bitmap = ptouch_render::bitmap::LabelBitmap::new(80, 32);
            bitmap.set_pixel(10, 3, true);
            let mut state = AppState {
                printer_connected: true,
                printer_max_px: 128,
                preview_bitmap: Some(bitmap.clone()),
                needs_rerender: false,
                calibration_enabled: offset.is_some(),
                printer_cmd_tx: Some(tx),
                ..Default::default()
            };
            state.add_text();
            state.needs_rerender = false;
            state.calibration.offset_mm = offset.unwrap_or(20.0);
            let before = state.document().to_toml_string().unwrap();
            execute_action(&mut state, ToolbarAction::Print);
            let expected =
                ptouch_render::calibration::apply_centering_calibration(&bitmap, 180, offset);
            if let Ok(expected) = expected {
                let PrinterCommand::Print { raster_lines, .. } = rx.try_recv().unwrap() else {
                    panic!("expected print");
                };
                assert_eq!(raster_lines, raster::bitmap_to_raster_lines(&expected, 128));
                assert!(state.operation_in_progress);
            } else {
                assert!(rx.try_recv().is_err());
                assert!(!state.operation_in_progress);
                assert!(state.status_message.contains("calibration"));
            }
            assert_eq!(state.document().to_toml_string().unwrap(), before);
        }
    }

    #[test]
    fn range_print_sends_cropped_then_calibrated_raster_and_rejects_invalid_ranges() {
        for dpi in [180, 360] {
            for mirrored in [false, true] {
                let (tx, rx) = std::sync::mpsc::channel();
                let mut bitmap = ptouch_render::bitmap::LabelBitmap::new(600, 32);
                bitmap.set_pixel(180, 3, true);
                bitmap.set_pixel(400, 9, true);
                let bitmap = bitmap.mirrored(mirrored, mirrored);
                let mut state = AppState {
                    design_dpi: dpi,
                    printer_dpi: dpi,
                    printer_connected: true,
                    printer_max_px: 128,
                    preview_bitmap: Some(bitmap.clone()),
                    needs_rerender: false,
                    calibration_enabled: true,
                    printer_cmd_tx: Some(tx),
                    ..Default::default()
                };
                state.output_range.enabled = true;
                state.output_range.start_mm = 10.0;
                state.output_range.end_mm = 30.0;
                state.calibration.offset_mm = 1.0;
                let before = state.document();
                let expected = crate::output_tools::prepare(&state, true)
                    .unwrap()
                    .into_owned();
                execute_action(&mut state, ToolbarAction::Print);
                let PrinterCommand::Print { raster_lines, .. } = rx.try_recv().unwrap() else {
                    panic!("expected cropped print");
                };
                assert_eq!(raster_lines, raster::bitmap_to_raster_lines(&expected, 128));
                assert_eq!(state.document(), before);
                state.operation_in_progress = false;
                state.output_range.end_mm = 1000.0;
                execute_action(&mut state, ToolbarAction::Print);
                assert!(rx.try_recv().is_err());
                assert!(!state.operation_in_progress);
                assert!(state.status_message.contains("label end"));
            }
        }
    }

    fn layout(tape_width_mm: u8) -> LabelDocument {
        let document = LabelDocument {
            version: ptouch_render::document::DOCUMENT_VERSION,
            tape_width_mm,
            dpi: 180,
            font_name: "DejaVuSans".into(),
            font_margin: 0,
            flip_h: false,
            flip_v: false,
            elements: vec![LabelElement::CutMark],
        };
        LabelDocument::from_toml_str(&document.to_toml_string().unwrap()).unwrap()
    }

    #[test]
    fn opening_unknown_tape_width_rejects_without_changing_the_current_design() {
        let mut state = AppState::default();
        state.add_text();
        state.needs_rerender = false;
        let before = state.document().to_toml_string().unwrap();
        let mut document = layout(15);
        document.dpi = 360;
        assert_eq!(
            apply_layout(&mut state, document).unwrap_err(),
            "Unknown saved tape width: 15 mm"
        );
        assert_eq!(state.document().to_toml_string().unwrap(), before);
        assert_eq!(state.tape_width_px, 76);
        assert_eq!(state.selected_element, Some(0));
        assert!(!state.needs_rerender);
    }

    #[test]
    fn opening_and_saving_legacy_layout_keeps_version_and_flow() {
        for version in [1, 2] {
            let mut document = layout(12);
            document.version = version;
            document.elements = vec![LabelElement::Padding { pixels: 20 }];
            let mut state = AppState::default();
            apply_layout(&mut state, document).unwrap();
            state.add_text();
            assert!(!state.is_free_layout());
            let saved = state.document();
            assert_eq!(saved.version, version);
            assert!(matches!(
                saved.elements[1],
                LabelElement::Text { text_box: None, .. }
            ));
            let reopened = LabelDocument::from_toml_str(&saved.to_toml_string().unwrap()).unwrap();
            assert_eq!(reopened.version, version);
        }
    }

    #[test]
    fn successful_open_resets_output_range_but_rejected_open_preserves_it() {
        let mut state = AppState::default();
        state.output_range.enabled = true;
        state.output_range.start_mm = 10.0;
        state.output_range.end_mm = 30.0;
        let before = state.output_range.clone();
        assert!(apply_layout(&mut state, layout(15)).is_err());
        assert_eq!(state.output_range, before);
        apply_layout(&mut state, layout(12)).unwrap();
        assert_eq!(state.output_range, Default::default());
        let encoded = state.document().to_toml_string().unwrap();
        assert!(!encoded.contains("output_range"));
    }

    #[test]
    fn explicit_conversion_is_saved_and_reopened_as_free_layout() {
        let mut document = layout(12);
        document.version = 1;
        document.elements = vec![LabelElement::Padding { pixels: 20 }, LabelElement::CutMark];
        let mut state = AppState::default();
        apply_layout(&mut state, document).unwrap();
        state.convert_to_free_layout().unwrap();
        let saved = state.document().to_toml_string().unwrap();
        let mut reopened = AppState::default();
        apply_layout(&mut reopened, LabelDocument::from_toml_str(&saved).unwrap()).unwrap();
        assert!(reopened.is_free_layout());
        assert!(
            reopened
                .elements
                .iter()
                .all(|element| element.as_object().is_some())
        );
        assert_eq!(reopened.elements.len(), 2);
    }

    #[test]
    fn opening_layout_keeps_bluetooth_tape_geometry() {
        for width in [12, 24] {
            let mut state = AppState {
                printer_target: PrinterTarget::Bluetooth {
                    name: "PT-P300BT".into(),
                    address: "AA:BB:CC:DD:EE:FF".into(),
                },
                printer_connected: true,
                printer_max_px: 128,
                tape_width_mm: 12,
                tape_width_px: 64,
                ..AppState::default()
            };
            apply_layout(&mut state, layout(width)).unwrap();
            assert_eq!((state.tape_width_mm, state.tape_width_px), (12, 64));
            let bitmap = ptouch_render::document::render_elements(
                &state.elements,
                state.tape_width_px,
                &state.font_name,
                state.font_margin,
                &mut TextRenderer::new(),
            )
            .unwrap()
            .unwrap();
            let lines = raster::bitmap_to_raster_lines(&bitmap, state.printer_max_px);
            assert!(
                lines
                    .iter()
                    .all(|line| line[..4].iter().chain(&line[12..]).all(|&byte| byte == 0))
            );
        }
    }

    #[test]
    fn opening_usb_layout_uses_saved_tape_width() {
        let mut state = AppState {
            tape_width_mm: 24,
            tape_width_px: 128,
            ..AppState::default()
        };
        apply_layout(&mut state, layout(12)).unwrap();
        assert_eq!((state.tape_width_mm, state.tape_width_px), (12, 76));
    }

    #[test]
    fn opening_offline_layout_restores_design_dpi_after_printer_disconnect() {
        let mut state = AppState {
            printer_dpi: 180,
            printer_max_px: 128,
            preview_uses_printer: true,
            ..AppState::default()
        };
        let mut document = layout(24);
        document.dpi = 360;
        apply_layout(&mut state, document).unwrap();
        assert_eq!(state.design_dpi, 360);
        assert_eq!(state.target_dpi(), 360);
        assert_eq!(state.tape_width_px, 320);
        assert_eq!(state.document().dpi, 360);
    }

    #[test]
    fn connected_printer_overrides_preview_dpi_without_changing_saved_design() {
        let mut state = AppState {
            printer_connected: true,
            printer_dpi: 180,
            printer_max_px: 128,
            ..AppState::default()
        };
        let mut document = layout(24);
        document.dpi = 360;
        apply_layout(&mut state, document).unwrap();
        assert_eq!(state.target_dpi(), 180);
        assert_eq!(state.tape_width_px, 128);
        let saved = state.document();
        assert_eq!(saved.dpi, 360);
        let reopened = LabelDocument::from_toml_str(&saved.to_toml_string().unwrap()).unwrap();
        let mut offline = AppState::default();
        apply_layout(&mut offline, reopened).unwrap();
        assert_eq!(offline.target_dpi(), 360);
        assert_eq!(offline.tape_width_px, 320);
    }

    #[test]
    fn opening_layout_offline_releases_previous_bluetooth_geometry() {
        let mut state = AppState {
            printer_target: PrinterTarget::Bluetooth {
                name: "PT-P300BT".into(),
                address: "AA:BB:CC:DD:EE:FF".into(),
            },
            printer_max_px: 128,
            preview_uses_printer: true,
            tape_width_px: 64,
            ..AppState::default()
        };
        let mut document = layout(24);
        document.dpi = 360;
        apply_layout(&mut state, document).unwrap();
        assert_eq!(state.target_dpi(), 360);
        assert_eq!((state.tape_width_mm, state.tape_width_px), (24, 320));
    }
}

#[test]
fn network_quantity_is_never_silently_clamped() {
    let mut form = NetworkForm::default();
    for invalid in ["", "0", "-1", "2.5", "101", "1000", "4294967296"] {
        form.copies = invalid.to_owned();
        assert!(form.job().is_none());
    }
}
