// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Main application struct and eframe::App implementation.

use std::sync::mpsc;

use log::{error, info};

use ptouch_render::text::TextRenderer;

use crate::panels;
use crate::print_preview::PrintPreviewAction;
use crate::printer_worker;
use crate::state::{AppState, PrinterCommand, PrinterEvent, PrinterResponse};

/// The main P-Touch GUI application.
pub struct PtouchApp {
    /// Application state shared across all panels.
    pub state: AppState,
    /// Text renderer instance for generating label bitmaps.
    renderer: TextRenderer,
    /// Receiver for responses from the printer worker thread.
    resp_rx: mpsc::Receiver<PrinterEvent>,
    /// Live local Unix-socket IPC bridge for `ptouch-mcp` / external AI agents.
    ipc_bridge: Option<crate::ipc::IpcBridge>,
    smoke_frames: Option<u8>,
    shot_capture: Option<(std::path::PathBuf, u8)>,
}

impl PtouchApp {
    #[cfg(test)]
    pub(crate) fn from_parts(state: AppState, resp_rx: mpsc::Receiver<PrinterEvent>) -> Self {
        Self {
            state,
            renderer: TextRenderer::new(),
            resp_rx,
            ipc_bridge: None,
            smoke_frames: None,
            shot_capture: None,
        }
    }

    /// Create a new application instance.
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        smoke_test: bool,
        offline: bool,
        network: Option<std::net::IpAddr>,
        initial_layout: Option<std::path::PathBuf>,
        mcp: bool,
    ) -> Self {
        crate::graphics::notify_wayland_startup(cc);
        crate::theme::apply(&cc.egui_ctx);
        setup_fallback_fonts(&cc.egui_ctx);

        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (resp_tx, resp_rx) = mpsc::channel();

        let enable_printer = !smoke_test && !offline;
        if enable_printer {
            let ctx = cc.egui_ctx.clone();
            std::thread::Builder::new()
                .name("printer-worker".to_string())
                .spawn(move || {
                    printer_worker::printer_worker(cmd_rx, resp_tx, ctx);
                })
                .expect("failed to spawn printer worker thread");
        }

        let saved_ip: Option<std::net::IpAddr> = cc
            .storage
            .and_then(|storage| eframe::get_value(storage, "wifi_address"))
            .flatten();
        let session_prefs = crate::session_prefs::SessionPrefs::load(cc.storage);

        let shot_capture = std::env::var_os("PTOUCH_GUI_SHOT")
            .filter(|v| !v.is_empty())
            .map(|v| (std::path::PathBuf::from(v), 0u8));
        let mut app = Self {
            state: AppState {
                saved_ip,
                mcp_enabled: mcp && !smoke_test,
                recent_files: crate::recent_files::RecentFiles::load(cc.storage),
                calibration_profiles: cc
                    .storage
                    .and_then(|storage| eframe::get_value(storage, "calibration_profiles"))
                    .unwrap_or_default(),
                available_fonts: ptouch_render::font::list_fonts(),
                font_library: cc
                    .storage
                    .and_then(|storage| eframe::get_value(storage, "font_library"))
                    .unwrap_or_default(),
                printer_cmd_tx: enable_printer.then_some(cmd_tx),
                printer_status: (!enable_printer).then(|| "Offline mode".to_string()),
                ..AppState::default()
            },
            renderer: TextRenderer::new(),
            resp_rx,
            ipc_bridge: None,
            smoke_frames: smoke_test.then_some(0),
            shot_capture,
        };
        let auto_poll = session_prefs.apply_to(&mut app.state, enable_printer, network);
        if auto_poll {
            app.state.request_printer_status();
        }
        if let Some(path) = initial_layout
            && let Err(error) = crate::file_workflow::open_path(&mut app.state, &path)
        {
            app.state.status_message = format!("Cannot open {}: {error}", path.display());
        }
        if std::env::var_os("PTOUCH_GUI_HIGH_RES").is_some()
            && app.state.can_use_quality_modes()
            && app.state.target_dpi() == 180
        {
            app.state.print_quality = ptouch_core::protocol::PrintQuality::HighRes;
            app.state.mark_all_tracks_dirty();
            app.state.print_preview.needs_refresh = true;
        }
        if std::env::var_os("PTOUCH_GUI_OPEN_PRINT_PREVIEW").is_some() {
            app.state.print_preview.open = true;
            app.state.print_preview.needs_refresh = true;
        }
        if std::env::var_os("PTOUCH_GUI_OPEN_CALIBRATION").is_some() {
            app.state.calibration_open = true;
        }
        if let Some(val) = std::env::var_os("PTOUCH_GUI_OPEN_SYMBOLS") {
            app.state.symbol_picker.open = true;
            if val.to_string_lossy().eq_ignore_ascii_case("arrows") {
                app.state.symbol_picker.category = crate::symbols::SymbolCategory::Arrows;
            }
        }
        if std::env::var_os("PTOUCH_GUI_OPEN_FONTS").is_some() {
            app.state.font_library.open_manager(
                crate::font_preview::FontPickerTarget::LabelDefault,
                Some(app.state.font_name.as_str()),
            );
        }
        if std::env::var_os("PTOUCH_GUI_OPEN_INFO").is_some() {
            app.state.info_open = true;
        }
        if std::env::var_os("PTOUCH_GUI_SELECT_FIRST").is_some() && !app.state.elements.is_empty() {
            app.state
                .select_canvas_target(Some(crate::state::CanvasTarget {
                    element: 0,
                    edit: crate::state::CanvasEditTarget::Content,
                }));
        }
        if let Ok(raw) = std::env::var("PTOUCH_GUI_MCP_OPTIONS")
            && let Ok(options) = serde_json::from_str(&raw)
        {
            crate::ipc::apply_options(&mut app.state, options);
        }
        app
    }

    /// Re-render the preview bitmap from the current element list.
    pub fn update_preview(&mut self, ctx: &egui::Context) {
        self.state.needs_rerender = false;

        let mut resolved = self.state.document();
        if let Err(error) = resolved
            .decode_image_caches()
            .and_then(|_| ptouch_render::object_layout::resolve(&mut resolved, &mut self.renderer))
            .and_then(|_| ptouch_render::scene::resolve(&mut resolved))
        {
            self.state.status_message = format!("Render error: {error}");
        } else {
            self.state.elements = resolved.elements;
        }

        if self.state.elements.is_empty() && self.state.manual_width_mm.is_none() {
            self.state.preview_bitmap = None;
            self.state.preview_texture = None;
            self.state.preview_bounds.clear();
            self.state.preview_content_bounds.clear();
            self.state.preview_diagnostics.clear();
            self.state.sync_active_track_out();
            return;
        }

        let (margin_l, margin_r) = self.state.effective_margins_mm();
        let tape_px = self.state.active_tape_width_px();
        let high_res = self.state.is_high_res_180x360();
        let (render_dpi, render_px) = if high_res {
            (360u16, tape_px.saturating_mul(2))
        } else {
            (self.state.target_dpi(), tape_px)
        };
        let result = match ptouch_render::document::render_document_with_margins(
            &self.state.document(),
            render_px,
            render_dpi,
            &mut self.renderer,
            self.state.manual_width_mm,
            margin_l,
            margin_r,
        ) {
            Ok(result) => {
                if self.state.status_message.starts_with("Render error:") {
                    self.state.status_message = "Preview updated".to_string();
                }
                self.state.preview_bounds = result.bounds;
                self.state.preview_content_bounds = result.content_bounds;
                self.state.preview_diagnostics = result.diagnostics;
                result.bitmap.map(|bm| {
                    if high_res {
                        bm.downsample_vertical_2x(tape_px)
                    } else {
                        bm
                    }
                })
            }
            Err(e) => {
                error!("Render failed: {}", e);
                self.state.status_message = format!("Render error: {}", e);
                self.state.preview_bounds.clear();
                self.state.preview_content_bounds.clear();
                self.state.preview_diagnostics = vec![e.to_string()];
                None
            }
        };

        if let Some(ref bitmap) = result {
            let rgba = bitmap.to_rgba_image_stretched_y(if high_res { 2 } else { 1 });
            let max_side = ctx.input(|i| i.max_texture_side);

            let rgba = if rgba.width() as usize > max_side || rgba.height() as usize > max_side {
                let scale = max_side as f32 / rgba.width().max(rgba.height()) as f32;
                let new_w = (rgba.width() as f32 * scale).floor() as u32;
                let new_h = (rgba.height() as f32 * scale).floor() as u32;
                image::imageops::resize(
                    &rgba,
                    new_w.max(1),
                    new_h.max(1),
                    image::imageops::FilterType::Nearest,
                )
            } else {
                rgba
            };

            let size = [rgba.width() as usize, rgba.height() as usize];
            let pixels = rgba.into_raw();
            let color_image = egui::ColorImage::from_rgba_unmultiplied(size, &pixels);

            let texture =
                ctx.load_texture("label_preview", color_image, egui::TextureOptions::NEAREST);
            self.state.preview_texture = Some(texture);
        } else {
            self.state.preview_texture = None;
        }

        self.state.preview_bitmap = result;
        self.state.sync_active_track_out();
        info!("Preview updated");
    }

    /// Render any inactive label tracks whose preview cache is dirty.
    pub fn update_inactive_tracks(&mut self, ctx: &egui::Context) {
        self.state.ensure_tracks_nonempty();
        let active = self.state.active_track;
        let high_res = self.state.is_high_res_180x360();
        let render_dpi = if high_res {
            360u16
        } else {
            self.state.target_dpi()
        };
        let max_side = ctx.input(|i| i.max_texture_side);
        let count = self.state.tracks.len();
        for idx in 0..count {
            if idx == active || !self.state.tracks[idx].needs_rerender {
                continue;
            }
            self.state.tracks[idx].needs_rerender = false;
            let manual_w = self.state.tracks[idx].manual_width_mm;
            let (margin_l, margin_r) = self.state.tracks[idx].effective_margins_mm();
            let track_px = self.state.track_tape_width_px(idx);
            let render_px = if high_res {
                track_px.saturating_mul(2)
            } else {
                track_px
            };
            if self.state.tracks[idx].elements.is_empty() && manual_w.is_none() {
                self.state.tracks[idx].preview_bitmap = None;
                self.state.tracks[idx].preview_texture = None;
                self.state.tracks[idx].preview_bounds.clear();
                self.state.tracks[idx].preview_content_bounds.clear();
                self.state.tracks[idx].preview_diagnostics.clear();
                continue;
            }
            let mut doc = self.state.track_document(idx);
            let _ = doc
                .decode_image_caches()
                .and_then(|_| ptouch_render::object_layout::resolve(&mut doc, &mut self.renderer))
                .and_then(|_| ptouch_render::scene::resolve(&mut doc));
            self.state.tracks[idx].elements = doc.elements.clone();
            match ptouch_render::document::render_document_with_margins(
                &doc,
                render_px,
                render_dpi,
                &mut self.renderer,
                manual_w,
                margin_l,
                margin_r,
            ) {
                Ok(rendered) => {
                    self.state.tracks[idx].preview_bounds = rendered.bounds;
                    self.state.tracks[idx].preview_content_bounds = rendered.content_bounds;
                    self.state.tracks[idx].preview_diagnostics = rendered.diagnostics;
                    let final_bm = rendered.bitmap.map(|bm| {
                        if high_res {
                            bm.downsample_vertical_2x(track_px)
                        } else {
                            bm
                        }
                    });
                    if let Some(ref bitmap) = final_bm {
                        let rgba = bitmap.to_rgba_image_stretched_y(if high_res { 2 } else { 1 });
                        let rgba = if rgba.width() as usize > max_side
                            || rgba.height() as usize > max_side
                        {
                            let scale = max_side as f32 / rgba.width().max(rgba.height()) as f32;
                            let new_w = (rgba.width() as f32 * scale).floor() as u32;
                            let new_h = (rgba.height() as f32 * scale).floor() as u32;
                            image::imageops::resize(
                                &rgba,
                                new_w.max(1),
                                new_h.max(1),
                                image::imageops::FilterType::Nearest,
                            )
                        } else {
                            rgba
                        };
                        let size = [rgba.width() as usize, rgba.height() as usize];
                        let color_image =
                            egui::ColorImage::from_rgba_unmultiplied(size, &rgba.into_raw());
                        let tex_name = format!("label_track_preview_{}", self.state.tracks[idx].id);
                        self.state.tracks[idx].preview_texture = Some(ctx.load_texture(
                            tex_name,
                            color_image,
                            egui::TextureOptions::NEAREST,
                        ));
                    } else {
                        self.state.tracks[idx].preview_texture = None;
                    }
                    self.state.tracks[idx].preview_bitmap = final_bm;
                }
                Err(e) => {
                    self.state.tracks[idx].preview_bitmap = None;
                    self.state.tracks[idx].preview_texture = None;
                    self.state.tracks[idx].preview_diagnostics = vec![e.to_string()];
                }
            }
        }
    }

    fn drain_printer_responses(&mut self) {
        // Drain all pending responses from the printer worker
        while let Ok(event) = self.resp_rx.try_recv() {
            if event
                .target
                .as_ref()
                .is_some_and(|target| target != &self.state.printer_target)
            {
                continue;
            }
            match event.response {
                #[cfg(target_os = "linux")]
                PrinterResponse::NetworkDevices(result) => {
                    self.state.network_discovering = false;
                    match result {
                        Ok(choices) => {
                            self.state.network_choices = choices;
                            self.state.printer_status =
                                Some("Choose an address, then check the printer.".into());
                        }
                        Err(message) => self.state.printer_status = Some(message),
                    }
                }
                PrinterResponse::UsbDevices(devices) => {
                    self.state.usb_targets = devices;
                }
                PrinterResponse::UsbConnected {
                    info,
                    status,
                    error,
                } => {
                    self.state.apply_usb_connection(info, status, error);
                }
                #[cfg(any(target_os = "linux", target_os = "macos", test))]
                PrinterResponse::BluetoothDevices(devices) => {
                    #[cfg(target_os = "linux")]
                    if !self.state.printer_target.is_bluetooth() && !self.state.printer_connected {
                        self.state.status_message = if devices.is_empty() {
                            "No supported Bluetooth printers found. Pair a printer in Bluetooth settings.".into()
                        } else {
                            "Select a paired printer under Connection.".into()
                        };
                    }
                    self.state.bluetooth_targets = devices;
                    self.state.bluetooth_discovering = false;
                    self.state.bluetooth_discovery_error = None;
                }
                #[cfg(any(target_os = "linux", target_os = "macos", test))]
                PrinterResponse::BluetoothDiscoveryError(message) => {
                    self.state.bluetooth_discovering = false;
                    self.state.bluetooth_discovery_error = Some(message);
                }
                PrinterResponse::Connected {
                    model_name,
                    media_width,
                    media_type,
                    max_px,
                    dpi,
                    quality_modes,
                    tape_width_px,
                    preview_status,
                } => {
                    self.apply_connected_printer(
                        model_name,
                        media_width,
                        media_type,
                        max_px,
                        dpi,
                        quality_modes,
                        tape_width_px,
                        preview_status,
                        false,
                    );
                }
                #[cfg(target_os = "linux")]
                PrinterResponse::TapeChanged {
                    model_name,
                    media_width,
                    media_type,
                    max_px,
                    dpi,
                    quality_modes,
                    tape_width_px,
                    preview_status,
                } => {
                    self.apply_connected_printer(
                        model_name,
                        media_width,
                        media_type,
                        max_px,
                        dpi,
                        quality_modes,
                        tape_width_px,
                        preview_status,
                        true,
                    );
                }
                PrinterResponse::ConnectionError(message) => {
                    self.state.preview_status = None;
                    self.state.printer_status = Some(message);
                    self.state.printer_model = None;
                    self.state.printer_connected = false;
                    self.state.connecting = false;
                    // Keep printer_max_px, printer_dpi, and quality state:
                    // the canvas must not resize on a transient disconnect,
                    // and printing is gated on printer_connected anyway.
                }
                PrinterResponse::PrintDone => {
                    self.state.printer_needs_check = false;
                    self.state.operation_in_progress = false;
                    self.state.cancellation = None;
                    self.state.status_message = "Print complete".to_string();
                }
                PrinterResponse::FeedAndCutDone => {
                    self.state.printer_needs_check = false;
                    self.state.operation_in_progress = false;
                    self.state.cancellation = None;
                    self.state.status_message = "Feed & cut done".to_string();
                }
                PrinterResponse::Error(msg) => {
                    self.state.operation_in_progress = false;
                    self.state.cancellation = None;
                    if self.state.printer_target.is_network() {
                        self.state.printer_connected = false;
                        self.state.preview_status = None;
                        self.state.printer_status = Some(msg.clone());
                    } else if self.state.preview_status.take().is_some() {
                        self.state.printer_connected = false;
                        self.state.printer_status = Some("Refresh before printing again.".into());
                    }
                    self.state.status_message = msg;
                }
                PrinterResponse::SubmissionUnconfirmed
                    if self.state.printer_target.is_network() =>
                {
                    self.state.operation_in_progress = false;
                    self.state.cancellation = None;
                    self.state.printer_connected = false;
                    self.state.preview_status = None;
                    // The worker follows a successful write with a read-only
                    // readiness check. Keep Print disabled until that reply.
                    self.state.connecting = true;
                    let job = self.state.last_network_job;
                    let sent = if job.copies == 1 {
                        "Label sent".into()
                    } else {
                        format!("{} labels sent", job.copies)
                    };
                    let next = if job.chain {
                        "Final cut deferred. Finish with Feed & Cut on the printer."
                    } else {
                        "Check the result before sending another job."
                    };
                    self.state.status_message = format!("{sent}. {next}");
                    self.state.printer_status = None;
                }
                PrinterResponse::SubmissionUnconfirmed => {
                    self.state.operation_in_progress = false;
                    self.state.cancellation = None;
                    self.state.printer_needs_check = true;
                    self.state.printer_status = Some("Completion unconfirmed".into());
                    self.state.status_message =
                        "Label sent. Completion unconfirmed. Check the printer.".into();
                }
                PrinterResponse::PrintNeedsCheck(message) => {
                    self.state.operation_in_progress = false;
                    self.state.cancellation = None;
                    self.state.printer_needs_check = true;
                    self.state.printer_status = Some("Check printer".into());
                    self.state.status_message = message;
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_connected_printer(
        &mut self,
        model_name: String,
        media_width: u8,
        media_type: String,
        max_px: u16,
        dpi: u16,
        quality_modes: bool,
        tape_width_px: u16,
        preview_status: Option<ptouch_core::PrinterStatus>,
        from_tape_swap_during_print: bool,
    ) {
        if from_tape_swap_during_print {
            self.state.operation_in_progress = false;
            self.state.cancellation = None;
            self.state.printer_needs_check = false;
        }
        let initial_blank = self.state.tracks.len() == 1
            && self.state.elements.is_empty()
            && self.state.document_session.current_path().is_none()
            && !self
                .state
                .document_session
                .is_modified(&self.state.document());
        let had_content = self.state.any_printable_track();
        let old_dpi = self.state.target_dpi();
        let old_preview_dpi = self.state.preview_render_dpi();
        let old_width_mm = self.state.tape_width_mm;
        let old_printable_h_mm = self.state.printable_height_mm();
        let old_px = self.state.tape_width_px;

        let was_connected = self.state.printer_connected;
        self.state.printer_connected = true;
        if !self.state.printer_target.is_network() || self.state.saved_ip.is_some() {
            self.state.last_connected_target = Some(self.state.printer_target.clone());
        }
        self.state.preview_status = preview_status;
        self.state.printer_device = None;
        self.state.printer_manual_tape = false;
        self.state.printer_media_error = None;
        self.state.preview_uses_printer = true;
        self.state.connecting = false;
        self.state.printer_max_px = max_px;
        self.state.printer_dpi = dpi;
        let quality_modes = quality_modes
            && !(dpi == 180
                && self.state.printer_target.is_bluetooth()
                && self
                    .state
                    .preview_status
                    .as_ref()
                    .is_some_and(|s| !s.supports_e560bt_high_res()));
        self.state.printer_quality_modes = quality_modes;
        // A stale non-standard quality from a previous printer
        // would make every print fail with the selector hidden.
        if !quality_modes {
            self.state.print_quality = ptouch_core::protocol::PrintQuality::Standard;
        }
        let fmt_width = |w: u8| {
            if w == 4 {
                "3.5".to_string()
            } else {
                w.to_string()
            }
        };
        let width = fmt_width(media_width);
        self.state.printer_model = Some(format!("{model_name}: {width} mm {media_type}"));
        if !was_connected && !from_tape_swap_during_print {
            self.state.restore_printer_profile(quality_modes);
        }
        self.state.remember_current_printer_profile();
        self.state.printer_status = Some(if self.state.printer_target.is_network() {
            format!("{model_name} ready · {width} mm {media_type}")
        } else {
            "Connected".to_string()
        });
        if media_width > 0 {
            self.state.tape_width_mm = media_width;
        }
        // Narrow tape can use only part of a full raster line.
        self.state.tape_width_px = u32::from(tape_width_px);
        let new_preview_dpi = self.state.preview_render_dpi();
        self.state
            .rescale_zoom_for_dpi(old_preview_dpi, new_preview_dpi);

        let size_changed =
            had_content && old_width_mm > 0 && media_width > 0 && old_width_mm != media_width;
        if size_changed {
            let new_printable_h_mm = self.state.printable_height_mm();
            self.state
                .rescale_all_tracks_for_tape_height(old_printable_h_mm, new_printable_h_mm);
            let old_w = fmt_width(old_width_mm);
            let notice = format!(
                "Tape cartridge changed ({old_w} mm → {width} mm). Label was rescaled to fit the new tape height — layout and print quality may differ from the original."
            );
            self.state.tape_change_notice = Some(notice);
            self.state.status_message = format!(
                "Tape changed ({old_w} mm → {width} mm) — rescaled to fit; review before printing"
            );
        } else if from_tape_swap_during_print {
            let notice = format!(
                "Tape cartridge updated ({width} mm {media_type}). Printer refreshed automatically — click Print again to confirm."
            );
            self.state.tape_change_notice = Some(notice);
            self.state.status_message =
                format!("Tape updated ({width} mm {media_type}) — refreshed automatically");
        }

        if self.state.tape_width_px != old_px
            || self.state.target_dpi() != old_dpi
            || self.state.tape_width_mm != old_width_mm
            || new_preview_dpi != old_preview_dpi
        {
            self.state.mark_all_tracks_dirty();
            self.state.print_preview.needs_refresh = true;
        }
        if initial_blank {
            self.state.document_session.reset(&self.state.document());
        }
    }

    /// Keep the preview and worker on exactly the same packed pixels.
    pub(crate) fn refresh_print_preview_items(&mut self) {
        self.state.sync_active_track_out();
        let source = crate::print_preview::PreviewSource::from_state(&self.state);
        self.state.print_preview.editor_items.clear();
        let result = self.build_print_preview();
        let preview = &mut self.state.print_preview;
        preview.needs_refresh = false;
        preview.source = Some(source);
        preview.error = result.err();
        if preview.error.is_some() {
            preview.editor_items.clear();
        }
    }

    fn build_print_preview(&mut self) -> Result<(), String> {
        let active = self.state.active_track;
        if self
            .state
            .print_preview
            .csv_batch
            .as_ref()
            .is_some_and(|csv| csv.track_id != self.state.tracks[active].id)
        {
            self.state.print_preview.csv_batch = None;
            self.state.status_message =
                "Switched labels. Load CSV to use it with this label.".into();
        }
        let csv_rows = self
            .state
            .print_preview
            .csv_batch
            .as_ref()
            .map(|csv| csv.rows.len());
        let indices = (0..self.state.tracks.len())
            .filter(|&i| {
                let t = &self.state.tracks[i];
                use crate::print_preview::PrintScope;
                let preview = &self.state.print_preview;
                let included = match preview.scope {
                    _ if csv_rows.is_some() => i == active,
                    PrintScope::Current => i == active,
                    PrintScope::All => true,
                    PrintScope::Generated => preview
                        .generated
                        .as_ref()
                        .is_some_and(|ids| ids.contains(&t.id)),
                };
                included
                    && !self.state.is_track_absorbed_by_prev(i)
                    && (!t.elements.is_empty() || t.manual_width_mm.is_some())
            })
            .collect::<Vec<_>>();
        let dpi = self.state.preview_render_dpi();
        let stretch = if self.state.is_high_res_180x360() {
            2
        } else {
            1
        };
        for &i in &indices {
            let t = &self.state.tracks[i];
            let joined = t.joined_with_next && i + 1 < self.state.tracks.len();
            let margins = t.effective_margins_mm();
            let width = t.manual_width_mm;
            let name = t.name.clone();
            let base = self.state.track_document(i);
            for row in 0..csv_rows.unwrap_or(1) {
                let mut doc = base.clone();
                let title = if let Some(csv) = &self.state.print_preview.csv_batch {
                    let (summary, values) = &csv.rows[row];
                    if let Some(missing) = doc
                        .placeholders()
                        .into_iter()
                        .find(|p| !values.contains_key(p))
                    {
                        return Err(format!("CSV is missing column {missing}"));
                    }
                    doc.apply_values(values);
                    format!("Row {} · {summary}", row + 1)
                } else {
                    name.clone()
                };
                let strips = self
                    .render_doc_strips_for_print(
                        &doc,
                        indices.len() == 1 && i == active,
                        width,
                        margins,
                        joined,
                    )
                    .map_err(|e| format!("{title}: {e}"))?;
                for (part, bitmap) in strips.into_iter().enumerate() {
                    let label = match (joined, part) {
                        (true, 0) => format!("{title} (Top Half — trim bottom edge)"),
                        (true, _) => format!("{title} (Bottom Half — trim top edge)"),
                        _ => title.clone(),
                    };
                    let items = &mut self.state.print_preview.editor_items;
                    items.push(crate::print_preview::PreviewJobItem::new(
                        items.len() + 1,
                        label,
                        bitmap,
                        dpi,
                        stretch,
                    ));
                }
            }
        }
        Ok(())
    }

    fn render_doc_strips_for_print(
        &mut self,
        doc: &ptouch_render::document::LabelDocument,
        apply_range: bool,
        manual_width_mm: Option<f64>,
        margins_mm: (f64, f64),
        joined: bool,
    ) -> Result<Vec<ptouch_render::bitmap::LabelBitmap>, String> {
        let base_dpi = self.state.target_dpi();
        let single_px = self.state.tape_width_px;
        let render_px = if joined {
            single_px.saturating_mul(2)
        } else {
            single_px
        };
        let high_res_180x360 = self.state.is_high_res_180x360();
        let (render_dpi, render_h_px) = if high_res_180x360 {
            (360u16, render_px.saturating_mul(2))
        } else {
            (base_dpi, render_px)
        };
        let rendered = ptouch_render::document::render_document_with_margins(
            doc,
            render_h_px,
            render_dpi,
            &mut self.renderer,
            manual_width_mm,
            margins_mm.0,
            margins_mm.1,
        )
        .map_err(|e| e.to_string())?;
        let raw_bitmap = rendered
            .bitmap
            .ok_or_else(|| "The label has no printable pixels.".to_string())?;
        let bitmap = if high_res_180x360 {
            raw_bitmap.downsample_vertical_2x(render_px)
        } else {
            raw_bitmap
        };
        let feed_dpi = if high_res_180x360 { 360 } else { base_dpi };
        let strips = if joined {
            let (top, bot) = split_double_height_bitmap(&bitmap, single_px);
            vec![top, bot]
        } else {
            vec![bitmap]
        };
        let mut out = Vec::with_capacity(strips.len());
        for strip in strips {
            let cropped = if apply_range && !joined {
                let range = self.state.output_range.range().map_err(|e| e.to_string())?;
                ptouch_render::output_range::apply_output_range(&strip, feed_dpi, range)
                    .map_err(|e| e.to_string())?
            } else {
                std::borrow::Cow::Borrowed(&strip)
            };
            let calibrated = if self.state.calibration_enabled {
                ptouch_render::calibration::apply_centering_calibration(
                    &cropped,
                    feed_dpi,
                    Some(self.state.calibration.offset_mm),
                )
                .map_err(|e| e.to_string())?
            } else {
                cropped.into_owned()
            };
            out.push(calibrated);
        }
        Ok(out)
    }

    /// Submit either all previewed items (× `copies`) or a single item (× 1)
    /// to the printer worker with the selected `CutMode` and `MarginPreset`.
    pub(crate) fn submit_print_preview_job(&mut self, single_index: Option<usize>) {
        if !self.state.printer_ready_for_output() {
            return;
        }
        let Some(tx) = self.state.printer_cmd_tx.clone() else {
            return;
        };

        let copies = if single_index.is_some() {
            1usize
        } else {
            usize::from(self.state.print_preview.copies.max(1))
        };
        use ptouch_core::protocol::CutMode;
        let preview = &self.state.print_preview;
        if preview.needs_refresh
            || preview.source.as_ref()
                != Some(&crate::print_preview::PreviewSource::from_state(
                    &self.state,
                ))
        {
            self.state.status_message =
                "Preview changed. Review the labels before printing.".into();
            self.state.print_preview.needs_refresh = true;
            return;
        }
        let cut_mode = if self.state.printer_target.is_usb() && !self.state.auto_cut {
            CutMode::NoCut
        } else {
            preview.cut_mode
        };
        let margin_dots = preview.margin.dots();
        let is_csv = preview.csv_batch.is_some();
        let mut pages = Vec::new();
        for (idx, item) in preview.active_items().iter().enumerate() {
            if single_index.is_some_and(|index| index != idx) {
                continue;
            }
            let page = crate::state::PrintPage {
                bitmap: item.bitmap.clone(),
                max_px: self.state.printer_max_px,
            };
            pages.extend(std::iter::repeat_n(page, copies));
        }
        if pages.is_empty() {
            self.state.status_message = "No printable labels selected.".into();
            return;
        }
        let total = pages.len();
        let network = self.state.printer_target.is_network();
        let keep_backing = network && cut_mode == CutMode::HalfCutCoil && preview.network_chain;
        self.state.tape_change_notice = None;
        let cancellation = ptouch_core::CancellationToken::default();
        self.state.cancellation = Some(cancellation.clone());
        let bluetooth = self.state.printer_target.is_bluetooth();
        let options = ptouch_core::protocol::JobOptions {
            media_width: self.state.tape_width_mm,
            chain_print: keep_backing || (!bluetooth && cut_mode == CutMode::NoCut),
            precut: !bluetooth
                && matches!(
                    cut_mode,
                    ptouch_core::protocol::CutMode::FullCutEach
                        | ptouch_core::protocol::CutMode::HalfCutCoil
                ),
            half_cut: cut_mode == ptouch_core::protocol::CutMode::HalfCutCoil,
            special_tape: cut_mode == ptouch_core::protocol::CutMode::NoCut,
            cut_mode,
            trailing_margin_dots: Some(margin_dots),
            quality: self.state.print_quality,
        };

        let network_job = ptouch_core::network::NetworkJob {
            copies: (copies as u32).clamp(1, 100),
            half_cut: cut_mode == ptouch_core::protocol::CutMode::HalfCutCoil,
            chain: keep_backing || cut_mode == CutMode::NoCut,
        };
        if network {
            self.state.last_network_job = network_job;
        }
        let send_result = if total == 1 || (network && total == copies) {
            tx.send(PrinterCommand::Print {
                raster_lines: pages[0].lines(),
                options,
                network_job,
                preview_status: self.state.preview_status.clone(),
                target: self.state.printer_target.clone(),
                cancellation,
            })
        } else {
            tx.send(PrinterCommand::PrintBatch {
                raster_rows: pages,
                options,
                preview_status: self.state.preview_status.clone(),
                target: self.state.printer_target.clone(),
                cancellation,
            })
        };

        if send_result.is_err() {
            self.state.cancellation = None;
            self.state.printer_connected = false;
            self.state.status_message =
                "Printer connection is unavailable. Restart the program.".into();
            return;
        }

        self.state.operation_in_progress = true;
        self.state.status_message = if total == 1 {
            "Printing 1 label…".into()
        } else if is_csv {
            format!("Printing batch ({total} labels)…")
        } else {
            format!("Printing {total} labels…")
        };
    }

    /// Render and submit one standalone Vernier scale calibration strip.
    pub(crate) fn submit_vernier_calibration_print(
        &mut self,
        strip: ptouch_render::vernier::VernierStrip,
        verify_current: bool,
    ) {
        if !self.state.printer_ready_for_output() {
            return;
        }
        let Some(tx) = self.state.printer_cmd_tx.clone() else {
            return;
        };
        let non_lam_hires = self.state.is_high_res_180x360()
            && self
                .state
                .preview_status
                .as_ref()
                .is_some_and(|s| !s.supports_e560bt_high_res());
        let quality = if non_lam_hires {
            ptouch_core::protocol::PrintQuality::Standard
        } else {
            self.state.print_quality
        };
        let head_dpi = self.state.target_dpi();
        let feed_dpi = if self.state.is_high_res_180x360() && !non_lam_hires {
            360
        } else {
            head_dpi
        };
        let height_px = self.state.tape_width_px.max(24);
        let raw_bmp =
            ptouch_render::vernier::render_vernier_strip(strip, height_px, head_dpi, feed_dpi);
        let final_bmp = if verify_current && self.state.calibration_enabled {
            match ptouch_render::calibration::apply_centering_calibration(
                &raw_bmp,
                feed_dpi,
                Some(self.state.calibration.offset_mm),
            ) {
                Ok(bmp) => bmp,
                Err(err) => {
                    self.state.status_message = format!("Calibration error: {err}");
                    return;
                }
            }
        } else {
            raw_bmp
        };

        let raster_lines =
            ptouch_render::raster::bitmap_to_raster_lines(&final_bmp, self.state.printer_max_px);
        let margin_dots = self.state.print_preview.margin.dots();
        let cancellation = ptouch_core::CancellationToken::default();
        self.state.cancellation = Some(cancellation.clone());
        self.state.tape_change_notice = None;
        let bluetooth = self.state.printer_target.is_bluetooth();
        let options = ptouch_core::protocol::JobOptions {
            media_width: self.state.tape_width_mm,
            chain_print: false,
            precut: !bluetooth,
            half_cut: false,
            special_tape: false,
            cut_mode: ptouch_core::protocol::CutMode::FullCutEach,
            trailing_margin_dots: Some(margin_dots),
            quality,
        };
        let network_job = ptouch_core::network::NetworkJob {
            copies: 1,
            half_cut: false,
            chain: false,
        };
        if tx
            .send(PrinterCommand::Print {
                raster_lines,
                options,
                network_job,
                preview_status: self.state.preview_status.clone(),
                target: self.state.printer_target.clone(),
                cancellation,
            })
            .is_err()
        {
            self.state.cancellation = None;
            self.state.printer_connected = false;
            self.state.status_message =
                "Printer connection is unavailable. Restart the program.".into();
            return;
        }
        self.state.operation_in_progress = true;
        self.state.status_message = format!("Printing {}…", strip.display_name());
    }

    fn drain_ipc_requests(&mut self, ctx: &egui::Context) {
        if self.state.mcp_enabled && self.ipc_bridge.is_none() {
            self.ipc_bridge = crate::ipc::IpcBridge::start(ctx.clone());
            self.state.mcp_enabled = self.ipc_bridge.is_some();
            if !self.state.status_message.starts_with("Cannot open ") {
                self.state.status_message = if self.state.mcp_enabled {
                    "Local MCP access enabled for this window".into()
                } else {
                    "Cannot connect MCP. Check whether another window has MCP enabled.".into()
                };
            }
        } else if !self.state.mcp_enabled && self.ipc_bridge.take().is_some() {
            self.state.status_message = "Local MCP access disabled".into();
        }
        let pending: Vec<crate::ipc::PendingIpc> = match &self.ipc_bridge {
            Some(bridge) => bridge.rx.try_iter().collect(),
            None => return,
        };
        if pending.is_empty() {
            return;
        }
        for item in pending {
            if std::time::Instant::now() >= item.expires {
                continue;
            }
            let response = crate::ipc::handle_request(&mut self.state, item.request);
            let _ = item.reply_tx.send(response);
        }
        if self.state.needs_rerender {
            self.update_preview(ctx);
        }
        if let Some(ref mut bridge) = self.ipc_bridge {
            bridge.publish_status_now(&mut self.state);
        }
        ctx.request_repaint();
    }

    fn handle_print_preview(&mut self, ctx: &egui::Context) {
        if !self.state.print_preview.open {
            return;
        }
        if self.state.print_preview.needs_refresh
            || self.state.print_preview.source.as_ref()
                != Some(&crate::print_preview::PreviewSource::from_state(
                    &self.state,
                ))
        {
            self.refresh_print_preview_items();
        }
        let actions = crate::print_preview::show_print_preview(ctx, &mut self.state);
        for action in actions {
            match action {
                PrintPreviewAction::ConfirmPrintAll => {
                    self.submit_print_preview_job(None);
                }
                PrintPreviewAction::PrintSingleItem(idx) => {
                    self.submit_print_preview_job(Some(idx));
                }
                PrintPreviewAction::LoadCsv(path) => {
                    match crate::print_preview::load_csv_batch(
                        &self.state.document(),
                        &path,
                        self.state.tracks[self.state.active_track].id,
                    ) {
                        Ok(batch) => {
                            let count = batch.rows.len();
                            self.state.print_preview.csv_batch = Some(batch);
                            self.state.print_preview.needs_refresh = true;
                            self.state.print_preview.page = 0;
                            self.state.status_message = format!(
                                "Loaded {} ({count} rows)",
                                path.file_name()
                                    .unwrap_or(path.as_os_str())
                                    .to_string_lossy()
                            );
                        }
                        Err(err) => {
                            self.state.status_message = format!("CSV error: {err}");
                        }
                    }
                }
                PrintPreviewAction::ClearCsv => {
                    self.state.print_preview.csv_batch = None;
                    self.state.print_preview.needs_refresh = true;
                    self.state.status_message = "Cleared CSV batch".into();
                }
            }
        }
        if !self.state.print_preview.open {
            let preview = &mut self.state.print_preview;
            preview.editor_items.clear();
            preview.csv_batch = None;
            preview.needs_refresh = true;
        }
    }

    fn handle_screenshot_capture(&mut self, ctx: &egui::Context) {
        let Some((path, frames)) = &mut self.shot_capture else {
            return;
        };
        let mut captured = false;
        ctx.input(|i| {
            for event in &i.events {
                if let egui::Event::Screenshot { image, .. } = event {
                    let rgba: Vec<u8> = image
                        .pixels
                        .iter()
                        .flat_map(|c| [c.r(), c.g(), c.b(), c.a()])
                        .collect();
                    if let Some(buf) = image::RgbaImage::from_raw(
                        image.width() as u32,
                        image.height() as u32,
                        rgba,
                    ) {
                        let _ = buf.save(path.as_path());
                    }
                    captured = true;
                }
            }
        });
        if captured {
            self.shot_capture = None;
            self.state.close_approved = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        *frames += 1;
        if *frames == 4 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
        }
        ctx.request_repaint();
    }
}

impl PtouchApp {
    fn show_editor(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        crate::window_state::recover_startup(&ctx);
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("document_history"), true));
        if !self.state.history.initialized() {
            let doc = self.state.document();
            self.state.history.observe(
                doc,
                self.state.selected_element,
                false,
                false,
                ctx.input(|i| i.time),
            );
        }
        self.state
            .history
            .set_selection(self.state.selected_element);
        if ctx.input(|input| input.viewport().close_requested()) && !self.state.close_approved {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.state.network_dialog = None;
            panels::repeat_tools::close(&ctx);
            crate::file_workflow::request(&mut self.state, crate::file_workflow::FileAction::Close);
            commit_focus(&ctx);
        }
        let selection = self.state.selected_indices();
        self.state.history.set_selection_set(&selection);
        let revision = self.state.edit_revision;
        let rich_id = egui::Id::new((
            "inline_editor",
            self.state.editor_generation,
            self.state.selected_element,
        ));
        let mut replayed = false;
        let rich_focused = ctx.memory(|m| m.has_focus(rich_id));
        let file_action = if self.state.network_dialog.is_none()
            && self.state.pending_file_action.is_none()
            && self.state.file_open_error.is_none()
            && !crate::rich_text_editor::is_composing(&ctx, rich_id)
        {
            file_shortcut(&ctx)
        } else {
            None
        };
        if self.state.pending_file_action.is_none()
            && self.state.file_open_error.is_none()
            && self.state.network_dialog.is_none()
            && !panels::repeat_tools::is_open(&ctx)
            && (!ctx.text_edit_focused() || rich_focused)
            && !crate::rich_text_editor::is_composing(&ctx, rich_id)
            && !ctx.input(|i| i.pointer.primary_down())
        {
            for (shortcut, redo) in [
                (
                    egui::KeyboardShortcut::new(
                        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                        egui::Key::Z,
                    ),
                    true,
                ),
                (
                    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Z),
                    false,
                ),
                (
                    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Y),
                    true,
                ),
            ] {
                if ctx.input_mut(|i| i.consume_shortcut(&shortcut)) {
                    if !rich_focused
                        || !crate::rich_text_editor::pending_history(
                            &ctx,
                            rich_id,
                            redo,
                            self.state.history.last_edit_at(),
                        )
                    {
                        let prior = egui::text_edit::TextEditState::load(&ctx, rich_id);
                        self.state.history_step(redo);
                        if rich_focused {
                            let next_id = egui::Id::new((
                                "inline_editor",
                                self.state.editor_generation,
                                self.state.selected_element,
                            ));
                            if let Some(mut prior) = prior {
                                prior.clear_undoer();
                                prior.store(&ctx, next_id);
                            }
                            ctx.memory_mut(|m| m.request_focus(next_id));
                        }
                    }
                    replayed = true;
                    break;
                }
            }
        }
        self.drain_printer_responses();
        self.drain_ipc_requests(&ctx);

        // Top toolbar
        let toolbar_action = egui::Panel::top("toolbar")
            .show(ui, |ui| panels::toolbar::show_toolbar(ui, &self.state))
            .inner;
        let toolbar_action = file_action.or(toolbar_action);
        if toolbar_action.as_ref().is_some_and(|action| {
            matches!(
                action,
                panels::toolbar::ToolbarAction::Save
                    | panels::toolbar::ToolbarAction::SaveAs
                    | panels::toolbar::ToolbarAction::New
                    | panels::toolbar::ToolbarAction::Open
            )
        }) {
            commit_focus(&ctx);
        }

        // Bottom status bar
        egui::Panel::bottom("status_bar").show(ui, |ui| {
            panels::status_bar::show_status_bar(ui, &mut self.state);
        });

        if self.state.needs_rerender {
            self.update_preview(&ctx);
        }

        // Right properties panel
        egui::Panel::right("properties")
            .default_size(250.0)
            .resizable(true)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    panels::properties::show_properties(ui, &mut self.state);
                });
            });

        if self.state.network_dialog.is_none() {
            duplicate_shortcut(&ctx, &mut self.state);
            clipboard_shortcuts(&ctx, &mut self.state);
            crate::selection_canvas::shortcuts(&ctx, &mut self.state);
        }

        // Commit the old selection's numeric input before selecting/reordering
        // another element. The panels keep their usual visual positions.
        egui::Panel::left("sidebar")
            .default_size(200.0)
            .resizable(true)
            .show(ui, |ui| {
                panels::sidebar::show_sidebar(ui, &mut self.state);
            });

        if self.state.needs_rerender {
            self.update_preview(&ctx);
        }
        if let Some(action) = toolbar_action {
            let history_action = matches!(
                action,
                panels::toolbar::ToolbarAction::Undo | panels::toolbar::ToolbarAction::Redo
            );
            if history_action && self.state.edit_revision != revision {
                let doc = self.state.document();
                self.state.history.observe(
                    doc,
                    self.state.selected_element,
                    false,
                    false,
                    ctx.input(|i| i.time),
                );
            }
            replayed |= matches!(
                action,
                panels::toolbar::ToolbarAction::Undo | panels::toolbar::ToolbarAction::Redo
            );
            let pending = history_action
                && rich_focused
                && crate::rich_text_editor::pending_history(
                    &ctx,
                    rich_id,
                    matches!(action, panels::toolbar::ToolbarAction::Redo),
                    self.state.history.last_edit_at(),
                );
            if !pending {
                panels::toolbar::execute_action(&mut self.state, action);
            }
        }

        // Numeric edits and pointer gestures can arrive in the same frame.
        if self.state.needs_rerender {
            self.update_preview(&ctx);
        }
        self.update_inactive_tracks(&ctx);

        // Central canvas
        egui::CentralPanel::default().show(ui, |ui| {
            panels::canvas::show_canvas(ui, &mut self.state);
        });

        crate::file_workflow::show_pending(&ctx, &mut self.state);

        // Re-render preview if dirty
        if self.state.needs_rerender {
            self.update_preview(&ctx);
        }
        self.update_inactive_tracks(&ctx);

        crate::file_workflow::finish_open(&mut self.state);
        panels::repeat_tools::show(&ctx, &mut self.state);
        panels::toolbar::network_dialog(&ctx, &mut self.state);
        if self.state.needs_rerender {
            self.update_preview(&ctx);
        }

        if !replayed
            && (self.state.edit_revision != revision || self.state.history.active_gesture())
        {
            let doc = self.state.document();
            let (down, typing, time) = ctx.input(|i| {
                (
                    i.pointer.primary_down(),
                    i.events.iter().any(|e| {
                        matches!(
                            e,
                            egui::Event::Text(_) | egui::Event::Ime(egui::ImeEvent::Commit(_))
                        )
                    }),
                    i.time,
                )
            });
            self.state
                .history
                .observe(doc, self.state.selected_element, down, typing, time);
        }

        // Exit only after multiple frames exercised the actual window renderer.
        if let Some(frames) = &mut self.smoke_frames {
            *frames += 1;
            if *frames >= 3 {
                println!("PTOUCH_GUI_SMOKE_OK");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                self.smoke_frames = None;
            }
            ctx.request_repaint();
        }

        panels::info::show(&ctx, &mut self.state.info_open);
        if let Some(crate::calibration_dialog::CalibrationAction::PrintVernierStrip {
            strip,
            verify_current,
        }) = crate::calibration_dialog::show_calibration_dialog(&ctx, &mut self.state)
        {
            self.submit_vernier_calibration_print(strip, verify_current);
        }
        crate::symbols::show_symbol_picker(&ctx, &mut self.state);
        crate::templates_dialog::show_templates_dialog(&ctx, &mut self.state);
        crate::font_preview::show_font_manager(&ctx, &mut self.state);
        self.handle_print_preview(&ctx);
        self.handle_screenshot_capture(&ctx);
        let selection = self.state.selected_indices();
        self.state.history.set_selection_set(&selection);
        panels::coordinates::show(&ctx, &mut self.state);
        crate::file_workflow::update_title(&ctx, &self.state);
        if let Some(ref mut bridge) = self.ipc_bridge {
            bridge.publish_status_if_changed(&mut self.state);
        }

        // Periodic repaint so we pick up worker responses even when idle
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
    }
}

impl eframe::App for PtouchApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.state.recent_files.save(storage);
        if self.state.printer_cmd_tx.is_some() {
            eframe::set_value(storage, "wifi_address", &self.state.saved_ip);
            eframe::set_value(
                storage,
                "wifi_selected",
                &self.state.printer_target.is_network(),
            );
        }
        let previous = crate::session_prefs::SessionPrefs::load(Some(&*storage));
        crate::session_prefs::SessionPrefs::capture(&self.state, Some(&previous)).save(storage);
        eframe::set_value(
            storage,
            "calibration_profiles",
            &self.state.calibration_profiles,
        );
        eframe::set_value(storage, "font_library", &self.state.font_library);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show_editor(ui);
    }
}

/// Slice a double-height rendered bitmap (`height >= 2 * single_px`) horizontally
/// into Top Half (`0..single_px`) and Bottom Half (`single_px..2*single_px`) strips.
pub(crate) fn split_double_height_bitmap(
    full: &ptouch_render::bitmap::LabelBitmap,
    single_px: u32,
) -> (
    ptouch_render::bitmap::LabelBitmap,
    ptouch_render::bitmap::LabelBitmap,
) {
    let w = full.width().max(1);
    let h = single_px.max(1);
    let mut top = ptouch_render::bitmap::LabelBitmap::new(w, h);
    let mut bot = ptouch_render::bitmap::LabelBitmap::new(w, h);
    for y in 0..h {
        if y < full.height() {
            for x in 0..w {
                if full.get_pixel(x, y) {
                    top.set_pixel(x, y, true);
                }
            }
        }
        let by = y + h;
        if by < full.height() {
            for x in 0..w {
                if full.get_pixel(x, by) {
                    bot.set_pixel(x, y, true);
                }
            }
        }
    }
    (top, bot)
}

fn commit_focus(ctx: &egui::Context) {
    ctx.memory_mut(|memory| {
        if let Some(focused) = memory.focused() {
            memory.surrender_focus(focused);
        }
    });
}

fn file_shortcut(ctx: &egui::Context) -> Option<panels::toolbar::ToolbarAction> {
    if ctx.input(|input| input.pointer.any_down())
        || egui::Popup::is_any_open(ctx)
        || panels::repeat_tools::is_open(ctx)
    {
        return None;
    }
    for (modifiers, key, action) in [
        (
            egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
            egui::Key::S,
            panels::toolbar::ToolbarAction::SaveAs,
        ),
        (
            egui::Modifiers::COMMAND,
            egui::Key::S,
            panels::toolbar::ToolbarAction::Save,
        ),
        (
            egui::Modifiers::COMMAND,
            egui::Key::O,
            panels::toolbar::ToolbarAction::Open,
        ),
        (
            egui::Modifiers::COMMAND,
            egui::Key::N,
            panels::toolbar::ToolbarAction::New,
        ),
        (
            egui::Modifiers::COMMAND,
            egui::Key::P,
            panels::toolbar::ToolbarAction::OpenPrintPreview,
        ),
    ] {
        if ctx
            .input_mut(|input| input.consume_shortcut(&egui::KeyboardShortcut::new(modifiers, key)))
        {
            return Some(action);
        }
    }
    None
}

fn duplicate_shortcut(ctx: &egui::Context, state: &mut AppState) {
    if state.pending_file_action.is_none()
        && !ctx.text_edit_focused()
        && !egui::Popup::is_any_open(ctx)
        && !panels::repeat_tools::is_open(ctx)
        && !ctx.input(|input| input.pointer.any_down())
        && ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::D))
    {
        state.duplicate_selected();
    }
}

fn clipboard_shortcuts(ctx: &egui::Context, state: &mut AppState) {
    if state.pending_file_action.is_some()
        || ctx.text_edit_focused()
        || egui::Popup::is_any_open(ctx)
        || panels::repeat_tools::is_open(ctx)
        || ctx.input(|input| input.pointer.any_down())
    {
        return;
    }
    let copied = ctx.input_mut(|input| {
        input.consume_key(egui::Modifiers::COMMAND, egui::Key::C)
            || input.events.iter().any(|e| matches!(e, egui::Event::Copy))
    });
    if copied {
        state.copy_selected_to_clipboard();
        return;
    }
    let pasted = ctx.input_mut(|input| {
        input.consume_key(egui::Modifiers::COMMAND, egui::Key::V)
            || input
                .events
                .iter()
                .any(|e| matches!(e, egui::Event::Paste(_)))
    });
    if pasted {
        if let Some(png_bytes) = try_read_clipboard_image_png() {
            state.paste_image_bytes_at_pointer(png_bytes);
        } else if !state.clipboard_elements.is_empty() {
            state.paste_from_clipboard_at_pointer();
        }
    }
}

/// On Linux, attempt to read a PNG image directly from the Wayland/X11 system
/// clipboard so `Ctrl+V` pastes screenshots or copied images onto the active label.
fn try_read_clipboard_image_png() -> Option<Vec<u8>> {
    #[cfg(target_os = "linux")]
    {
        for (prog, args) in [
            ("wl-paste", &["--no-newline", "--type", "image/png"][..]),
            (
                "xclip",
                &["-selection", "clipboard", "-t", "image/png", "-o"][..],
            ),
        ] {
            if let Ok(out) = std::process::Command::new(prog)
                .args(args)
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .output()
                && out.status.success()
                && out.stdout.starts_with(b"\x89PNG\r\n\x1a\n")
            {
                return Some(out.stdout);
            }
        }
    }
    None
}

/// Register fallback fonts for CJK text and emoji rendering.
fn setup_fallback_fonts(ctx: &egui::Context) {
    use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};

    let lowest_both = vec![
        InsertFontFamily {
            family: egui::FontFamily::Proportional,
            priority: FontPriority::Lowest,
        },
        InsertFontFamily {
            family: egui::FontFamily::Monospace,
            priority: FontPriority::Lowest,
        },
    ];

    // System Unicode & symbol fallback fonts (arrows, math, Greek, super/sub,
    // technical symbols, currency, dingbats) so the Symbols picker and text
    // inputs never show tofu boxes.
    let symbol_groups: &[(&str, &[&str])] = &[
        (
            "sys_dejavu_sans",
            &[
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
                "/usr/share/fonts/TTF/DejaVuSans.ttf",
                "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
                r"C:\Windows\Fonts\seguisym.ttf",
            ],
        ),
        (
            "sys_noto_symbols",
            &[
                "/usr/share/fonts/truetype/noto/NotoSansSymbols-Regular.ttf",
                "/usr/share/fonts/noto/NotoSansSymbols-Regular.ttf",
                "/System/Library/Fonts/Apple Symbols.ttf",
            ],
        ),
        (
            "sys_noto_symbols2",
            &[
                "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf",
                "/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf",
            ],
        ),
        (
            "sys_noto_math",
            &[
                "/usr/share/fonts/truetype/noto/NotoSansMath-Regular.ttf",
                "/usr/share/fonts/noto/NotoSansMath-Regular.ttf",
            ],
        ),
        (
            "sys_unicode_ext",
            &[
                "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
                "/usr/share/fonts/truetype/adwaita/AdwaitaSans-Regular.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            ],
        ),
    ];
    for (name, candidates) in symbol_groups {
        for path in *candidates {
            if let Ok(bytes) = std::fs::read(path) {
                ctx.add_font(FontInsert {
                    name: (*name).into(),
                    data: egui::FontData::from_owned(bytes),
                    families: lowest_both.clone(),
                });
                break;
            }
        }
    }

    // CJK fallback (DroidSansFallback, Apache-2.0)
    ctx.add_font(FontInsert {
        name: "cjk_fallback".into(),
        data: egui::FontData::from_static(include_bytes!("../assets/fonts/DroidSansFallback.ttf")),
        families: lowest_both.clone(),
    });

    // Emoji fallback (NotoEmoji, OFL-1.1)
    ctx.add_font(FontInsert {
        name: "emoji_fallback".into(),
        data: egui::FontData::from_static(include_bytes!("../assets/fonts/NotoEmoji.ttf")),
        families: lowest_both,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::PrinterTarget;

    #[test]
    fn e550w_manual_geometry_survives_width_changes_and_layout_restore() {
        let (mut app, tx) = app(AppState::default());
        tx.send(PrinterEvent {
            target: Some(PrinterTarget::Usb),
            response: PrinterResponse::UsbConnected {
                info: ptouch_core::device::find_device(0x04f9, 0x2060)
                    .unwrap()
                    .clone(),
                status: None,
                error: None,
            },
        })
        .unwrap();
        app.drain_printer_responses();
        assert_eq!(app.state.printer_model.as_deref(), Some("PT-E550W"));
        assert!(app.state.printer_connected && app.state.printer_manual_tape);
        assert!(app.state.printer_ready_for_output());
        assert_eq!(app.state.tape_width_px, 70);
        app.state.add_text();
        let saved = app.state.document();
        app.state.tape_width_mm = 9;
        app.state.update_tape_pixels();
        assert_eq!(app.state.tape_width_px, 50);
        app.state.restore_document(saved);
        assert_eq!(app.state.tape_width_px, 70);
        app.state.tape_width_mm = 36;
        app.state.update_tape_pixels();
        assert!(!app.state.printer_ready_for_output());
        assert_eq!(app.state.available_tapes().len(), 6);
        tx.send(usb_status()).unwrap();
        app.drain_printer_responses();
        app.state.tape_width_mm = 12;
        app.state.update_tape_pixels();
        assert_eq!(app.state.tape_width_px, 76);
        assert!(!app.state.printer_manual_tape);
    }

    #[test]
    fn e550w_unconfirmed_print_blocks_print_feed_refresh_and_target_switching() {
        let (command_tx, command_rx) = mpsc::channel();
        let (mut app, tx) = app(AppState {
            printer_cmd_tx: Some(command_tx),
            ..Default::default()
        });
        tx.send(PrinterEvent {
            target: Some(PrinterTarget::Usb),
            response: PrinterResponse::UsbConnected {
                info: ptouch_core::device::find_device(0x04f9, 0x2060)
                    .unwrap()
                    .clone(),
                status: None,
                error: None,
            },
        })
        .unwrap();
        app.drain_printer_responses();
        for response in [
            PrinterResponse::SubmissionUnconfirmed,
            PrinterResponse::PrintNeedsCheck("Cancelled; sent data may still print".into()),
        ] {
            tx.send(PrinterEvent {
                target: Some(PrinterTarget::Usb),
                response,
            })
            .unwrap();
            app.drain_printer_responses();
            assert!(app.state.printer_needs_check && app.state.is_printer_busy());
            assert!(!app.state.printer_ready_for_output());
            app.state.request_printer_status();
            assert!(command_rx.try_recv().is_err());
            assert!(!app.state.operation_in_progress);
            app.state.printer_needs_check = false;
            app.state.request_printer_status();
            assert!(matches!(
                command_rx.try_recv().unwrap(),
                crate::state::PrinterCommand::Poll(_)
            ));
            tx.send(PrinterEvent {
                target: Some(PrinterTarget::Usb),
                response: PrinterResponse::UsbConnected {
                    info: ptouch_core::device::find_device(0x04f9, 0x2060)
                        .unwrap()
                        .clone(),
                    status: None,
                    error: None,
                },
            })
            .unwrap();
            app.drain_printer_responses();
        }
    }

    #[test]
    fn e550w_status_error_keeps_connection_but_blocks_printing() {
        let (mut app, tx) = app(AppState::default());
        tx.send(PrinterEvent {
            target: Some(PrinterTarget::Usb),
            response: PrinterResponse::UsbConnected {
                info: ptouch_core::device::find_device(0x04f9, 0x2060)
                    .unwrap()
                    .clone(),
                status: None,
                error: Some("Invalid status header".into()),
            },
        })
        .unwrap();
        app.drain_printer_responses();
        assert!(app.state.printer_connected);
        assert!(!app.state.is_printer_busy());
        assert!(!app.state.printer_ready_for_output());
        assert_eq!(
            app.state.printer_status.as_deref(),
            Some("Invalid status header")
        );
    }

    fn app(state: AppState) -> (PtouchApp, mpsc::Sender<PrinterEvent>) {
        let (tx, rx) = mpsc::channel();
        (
            PtouchApp {
                state,
                renderer: TextRenderer::new(),
                resp_rx: rx,
                ipc_bridge: None,
                smoke_frames: None,
                shot_capture: None,
            },
            tx,
        )
    }

    #[test]
    fn generated_canvas_events_survive_reorders_resizes_and_history() {
        use ptouch_render::document::LabelDocument;
        let doc =
            LabelDocument::from_toml_str(include_str!("../../../examples/shapes-overlays.ptl"))
                .unwrap();
        let (mut app, _sender) = app(AppState {
            elements: doc.elements,
            document_version: doc.version,
            font_name: doc.font_name,
            ..Default::default()
        });
        let context = egui::Context::default();
        let mut seed = 0x6252576879_u64;
        for step in 0..240 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let (w, h) = if step % 3 == 0 {
                (800.0, 500.0)
            } else {
                (1400.0, 900.0)
            };
            let pos = egui::pos2(
                225.0 + (seed % 250) as f32,
                110.0 + ((seed >> 16) % 280) as f32,
            );
            let mut events = vec![egui::Event::PointerMoved(pos)];
            if step % 4 == 0 || step % 4 == 2 {
                events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: step % 4 == 0,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            if step % 17 == 0 {
                app.state.layers_view = !app.state.layers_view;
            }
            if step % 53 == 7 && !app.state.elements.is_empty() {
                app.state
                    .duplicate_element((seed as usize) % app.state.elements.len());
            }
            if step % 41 == 11 && !app.state.elements.is_empty() {
                app.state
                    .delete_element((seed as usize) % app.state.elements.len());
            }
            if app.state.elements.is_empty() {
                app.state.add_text();
            }
            if step % 19 == 0 {
                app.state.history_step(step % 38 == 0);
            }
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(w, h),
                    )),
                    time: Some(step as f64 / 30.0),
                    events,
                    ..Default::default()
                },
                |ui| app.show_editor(ui),
            );
            output.textures_delta.clear();
            assert!(
                app.state
                    .selected_element
                    .is_none_or(|i| i < app.state.elements.len())
            );
            let saved = app.state.document().to_toml_string().unwrap();
            let reopened = LabelDocument::from_toml_str(&saved).unwrap();
            assert_eq!(reopened, app.state.document());
            assert!(ptouch_render::scene::world_frames(&app.state.elements).is_ok());
        }
    }

    fn usb_status() -> PrinterEvent {
        PrinterEvent {
            target: Some(PrinterTarget::Usb),
            response: PrinterResponse::Connected {
                model_name: "PT-P700".into(),
                media_width: 24,
                media_type: "Laminated tape".into(),
                max_px: 128,
                dpi: 180,
                quality_modes: false,
                tape_width_px: 128,
                preview_status: None,
            },
        }
    }

    #[test]
    fn duplicate_shortcut_respects_text_editing_focus() {
        for editing in [false, true] {
            let ctx = egui::Context::default();
            let mut state = AppState::default();
            state.add_text();
            let mut text = "PORT".to_string();
            for step in 0..3 {
                let events = if step == 2 {
                    vec![egui::Event::Key {
                        key: egui::Key::D,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers {
                            ctrl: true,
                            command: true,
                            ..Default::default()
                        },
                    }]
                } else {
                    vec![]
                };
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        if editing {
                            ui.text_edit_singleline(&mut text).request_focus();
                        } else {
                            ui.button("Selected object").request_focus();
                        }
                        duplicate_shortcut(&ctx, &mut state);
                    },
                );
                output.textures_delta.clear();
            }
            assert_eq!(state.elements.len(), if editing { 1 } else { 2 });
        }
    }

    #[test]
    fn pending_numeric_edits_do_not_leak_through_toolbar_or_list_selection() {
        use ptouch_render::document::{LabelElement, LabelObject, TextBox};
        for add in [false, true] {
            let mut state = AppState {
                selected_element: Some(0),
                canvas_edit_target: crate::state::CanvasEditTarget::Slot,
                ..Default::default()
            };
            state.elements.push(LabelElement::Object(LabelObject::text(
                "PORT",
                TextBox {
                    width_mm: 14.5,
                    ..Default::default()
                },
            )));
            state.elements.push(LabelElement::Object(LabelObject::text(
                "NEXT",
                TextBox {
                    x_mm: 30.0,
                    width_mm: 20.0,
                    ..Default::default()
                },
            )));
            let (mut app, _tx) = app(state);
            let ctx = egui::Context::default();
            let mut frame = |events| {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1280.0, 680.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| app.show_editor(ui),
                );
                output.textures_delta.clear();
                output
            };
            let center = |output: &egui::FullOutput, text: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|s| {
                        if let egui::Shape::Text(t) = &s.shape
                            && t.galley.job.text == text
                        {
                            Some(t.pos + t.galley.size() / 2.0)
                        } else {
                            None
                        }
                    })
                    .unwrap_or_else(|| {
                        panic!(
                            "missing text: {text}; visible: {:?}",
                            output
                                .shapes
                                .iter()
                                .filter_map(|s| if let egui::Shape::Text(t) = &s.shape {
                                    Some(&t.galley.job.text)
                                } else {
                                    None
                                })
                                .collect::<Vec<_>>()
                        )
                    })
            };
            let click = |pos| {
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            };
            frame(vec![]);
            let output = frame(vec![]);
            let input = center(&output, "14.5");
            let action = if add {
                center(&output, "Add Text")
            } else {
                output
                    .shapes
                    .iter()
                    .filter_map(|s| {
                        if let egui::Shape::Text(t) = &s.shape
                            && t.galley.job.text.starts_with("2. ")
                        {
                            Some(t.pos + t.galley.size() / 2.0)
                        } else {
                            None
                        }
                    })
                    .next()
                    .unwrap()
            };
            frame(click(input));
            frame(vec![]);
            frame(vec![egui::Event::Text("14,6".into())]);
            frame(click(action));
            frame(vec![]);
            assert_eq!(
                app.state.elements[0].as_object().unwrap().frame.width_mm,
                14.6
            );
            assert_eq!(app.state.elements.len(), if add { 3 } else { 2 });
            assert_eq!(app.state.selected_element, Some(if add { 2 } else { 1 }));
            assert_eq!(
                app.state.elements[1].as_object().unwrap().frame.width_mm,
                20.0
            );
        }
    }

    #[test]
    fn network_batch_requires_confirmation_and_follows_the_checked_address() {
        use crate::panels::toolbar::{ToolbarAction, execute_action};
        use crate::state::PrinterCommand;
        let (commands, rx) = mpsc::channel();
        let target = PrinterTarget::Network("192.0.2.10".into());
        let (mut editor, events) = app(AppState {
            printer_target: target.clone(),
            connecting: true,
            printer_cmd_tx: Some(commands),
            ..Default::default()
        });
        let mut bytes = [0; 32];
        bytes[..6].copy_from_slice(b"\x80\x20B0o0");
        bytes[10..12].copy_from_slice(&[12, 1]);
        let status = ptouch_core::PrinterStatus::from_bytes(&bytes).unwrap();
        let connected = |target| PrinterEvent {
            target: Some(target),
            response: PrinterResponse::Connected {
                model_name: "PT-P900W".into(),
                media_width: 12,
                media_type: "Laminated tape".into(),
                max_px: 560,
                dpi: 360,
                quality_modes: false,
                tape_width_px: 150,
                preview_status: Some(status.clone()),
            },
        };
        events
            .send(connected(PrinterTarget::Network("192.0.2.11".into())))
            .unwrap();
        editor.drain_printer_responses();
        assert!(!editor.state.printer_connected);
        events.send(connected(target.clone())).unwrap();
        editor.drain_printer_responses();
        let s = &mut editor.state;
        s.apply_layout_tape(24);
        assert_eq!(
            (s.target_dpi(), s.tape_width_mm, s.tape_width_px),
            (360, 12, 150)
        );
        assert!(s.printer_ready_for_output());
        let mut bitmap = ptouch_render::bitmap::LabelBitmap::new(100, 150);
        bitmap.set_pixel(1, 0, true);
        s.preview_bitmap = Some(bitmap);
        s.needs_rerender = false;
        execute_action(s, ToolbarAction::Feed);
        assert!(rx.try_recv().is_err());
        execute_action(s, ToolbarAction::Print);
        execute_action(s, ToolbarAction::Print);
        assert!(rx.try_recv().is_err());
        let mut form = s.network_dialog.take().unwrap();
        assert_eq!(form.job().unwrap(), Default::default());
        form.copies = "100".into();
        form.half_cut = true;
        form.chain = true;
        crate::panels::toolbar::submit(s, form.job().unwrap());
        crate::panels::toolbar::submit(s, form.job().unwrap());
        let PrinterCommand::Print {
            network_job,
            target: chosen,
            raster_lines,
            preview_status,
            options,
            ..
        } = rx.try_recv().unwrap()
        else {
            panic!("expected network label")
        };
        assert_eq!(chosen, target);
        assert_eq!(network_job, form.job().unwrap());
        assert_eq!(preview_status.as_ref(), Some(&status));
        assert!(!options.precut && !options.chain_print);
        assert_eq!(raster_lines.len(), 100);
        assert!(raster_lines.iter().all(|l| l.len() == 70));
        assert!(rx.try_recv().is_err());
        events
            .send(PrinterEvent {
                target: Some(target.clone()),
                response: PrinterResponse::SubmissionUnconfirmed,
            })
            .unwrap();
        editor.drain_printer_responses();
        assert!(editor.state.status_message.contains("100 labels sent"));
        assert!(editor.state.status_message.contains("Feed & Cut"));
        assert!(!editor.state.printer_ready_for_output());
        assert!(editor.state.connecting);
        editor.state.request_printer_status();
        assert!(rx.try_recv().is_err());
        events.send(connected(target)).unwrap();
        editor.drain_printer_responses();
        assert!(editor.state.printer_ready_for_output());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn late_usb_poll_does_not_connect_selected_bluetooth_printer() {
        let (mut app, tx) = app(AppState {
            printer_target: PrinterTarget::Bluetooth {
                name: "PT-P300BT".into(),
                address: "AA:BB:CC:DD:EE:FF".into(),
            },
            connecting: true,
            ..AppState::default()
        });
        tx.send(usb_status()).unwrap();
        app.drain_printer_responses();
        assert!(!app.state.printer_connected);
        assert!(app.state.connecting);
        assert!(app.state.printer_model.is_none());
        tx.send(PrinterEvent {
            target: Some(PrinterTarget::Usb),
            response: PrinterResponse::ConnectionError("Device not found".into()),
        })
        .unwrap();
        app.drain_printer_responses();
        assert!(app.state.connecting);

        tx.send(PrinterEvent {
            target: Some(app.state.printer_target.clone()),
            response: PrinterResponse::Connected {
                model_name: "PT-P300BT".into(),
                media_width: 12,
                media_type: "Laminated tape".into(),
                max_px: 128,
                dpi: 180,
                quality_modes: false,
                tape_width_px: 64,
                preview_status: None,
            },
        })
        .unwrap();
        app.drain_printer_responses();
        assert!(app.state.printer_connected);
        assert!(!app.state.is_printer_busy());
        assert_eq!(app.state.tape_width_px, 64);
    }

    #[test]
    fn bluetooth_discovery_failure_preserves_usb_connection_and_document() {
        let (mut app, tx) = app(AppState {
            printer_connected: true,
            printer_model: Some("PT-E720BT".into()),
            bluetooth_discovering: true,
            elements: vec![ptouch_render::document::LabelElement::Object(
                ptouch_render::document::LabelObject::text("PORT 1", Default::default()),
            )],
            ..AppState::default()
        });
        let document = app.state.document().to_toml_string().unwrap();
        tx.send(PrinterEvent {
            target: None,
            response: PrinterResponse::BluetoothDiscoveryError(
                "Bluetooth did not respond in time.".into(),
            ),
        })
        .unwrap();
        app.drain_printer_responses();
        assert!(app.state.printer_connected);
        assert_eq!(app.state.printer_model.as_deref(), Some("PT-E720BT"));
        assert!(!app.state.is_printer_busy());
        assert!(app.state.bluetooth_discovery_error.is_some());
        assert_eq!(app.state.document().to_toml_string().unwrap(), document);
        tx.send(PrinterEvent {
            target: None,
            response: PrinterResponse::BluetoothDevices(Vec::new()),
        })
        .unwrap();
        app.drain_printer_responses();
        assert!(app.state.bluetooth_discovery_error.is_none());
        assert!(app.state.printer_connected);
    }

    #[test]
    fn a_closed_worker_channel_does_not_leave_refresh_busy() {
        let (command_tx, command_rx) = mpsc::channel();
        drop(command_rx);
        let mut state = AppState {
            printer_connected: true,
            printer_cmd_tx: Some(command_tx),
            ..AppState::default()
        };
        state.request_printer_status();
        assert!(!state.is_printer_busy());
        assert!(!state.printer_connected);
        assert!(state.printer_status.as_deref().unwrap().contains("Restart"));
        state.request_bluetooth_discovery();
        assert!(!state.is_printer_busy());
        assert!(state.bluetooth_discovery_error.is_some());
    }

    #[test]
    fn status_reply_does_not_finish_pending_print() {
        let (mut app, tx) = app(AppState {
            printer_connected: true,
            operation_in_progress: true,
            ..AppState::default()
        });
        tx.send(usb_status()).unwrap();
        app.drain_printer_responses();
        assert!(app.state.operation_in_progress);
        assert!(
            app.state
                .printer_model
                .as_ref()
                .unwrap()
                .starts_with("PT-P700")
        );
        tx.send(PrinterEvent {
            target: Some(PrinterTarget::Usb),
            response: PrinterResponse::ConnectionError("Device not found".into()),
        })
        .unwrap();
        app.drain_printer_responses();
        assert!(!app.state.printer_connected);
        assert_eq!(
            app.state.printer_status.as_deref(),
            Some("Device not found")
        );
        assert!(app.state.operation_in_progress);
        tx.send(PrinterEvent {
            target: Some(PrinterTarget::Usb),
            response: PrinterResponse::PrintDone,
        })
        .unwrap();
        app.drain_printer_responses();
        assert!(!app.state.operation_in_progress);
    }

    #[test]
    fn usb_selection_ignores_another_devices_poll_and_keeps_error_detail() {
        let target =
            PrinterTarget::UsbAt(ptouch_core::transport::UsbLocation { bus: 1, address: 5 });
        let (mut app, tx) = app(AppState {
            printer_target: target.clone(),
            ..AppState::default()
        });
        tx.send(usb_status()).unwrap();
        app.drain_printer_responses();
        assert!(!app.state.printer_connected);
        tx.send(PrinterEvent {
            target: Some(target),
            response: PrinterResponse::ConnectionError("USB open: Access denied".into()),
        })
        .unwrap();
        app.drain_printer_responses();
        assert_eq!(
            app.state.printer_status.as_deref(),
            Some("USB open: Access denied")
        );
    }

    #[test]
    fn changing_target_dpi_rerenders_even_when_printable_pixels_match() {
        let (mut app, tx) = app(AppState {
            design_dpi: 360,
            tape_width_px: 128,
            needs_rerender: false,
            ..AppState::default()
        });
        tx.send(usb_status()).unwrap();
        app.drain_printer_responses();
        assert_eq!(app.state.target_dpi(), 180);
        assert_eq!(app.state.design_dpi, 360);
        assert!(app.state.needs_rerender);
        app.state.needs_rerender = false;
        tx.send(PrinterEvent {
            target: Some(PrinterTarget::Usb),
            response: PrinterResponse::ConnectionError("Disconnected".into()),
        })
        .unwrap();
        app.drain_printer_responses();
        assert_eq!(app.state.target_dpi(), 180);
        assert!(!app.state.needs_rerender);
        assert!(app.state.preview_uses_printer);
    }

    #[test]
    fn preview_matches_shared_render_and_preserves_original_bitmap_after_downsampling() {
        use ptouch_render::document::{LabelElement, TextBox, render_document};
        use ptouch_render::text::TextAlign;
        let (mut app, _tx) = app(AppState {
            overall_flip_h: true,
            elements: vec![LabelElement::Text {
                content: "Port 1".into(),
                font_size: None,
                align: TextAlign::Center,
                rotation: 0.0,
                flip_h: false,
                flip_v: false,
                text_box: Some(TextBox {
                    x_mm: 5.0,
                    width_mm: 300.0,
                    height_mm: 8.0,
                    ..TextBox::default()
                }),
            }],
            ..AppState::default()
        });
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput {
            max_texture_side: Some(1024),
            ..Default::default()
        });
        app.update_preview(&ctx);
        let mut output = ctx.end_pass();
        output.textures_delta.clear();
        let expected = render_document(
            &app.state.document(),
            app.state.tape_width_px,
            app.state.target_dpi(),
            &mut TextRenderer::new(),
        )
        .unwrap();
        let bitmap = app.state.preview_bitmap.as_ref().unwrap();
        assert_eq!(
            bitmap.to_rgba_image(),
            expected.bitmap.unwrap().to_rgba_image()
        );
        assert!(bitmap.width() > 1024);
        assert_eq!(app.state.preview_texture.as_ref().unwrap().size()[0], 1024);
        let bound = &app.state.preview_bounds[0];
        assert_eq!(
            (bound.x, bound.width),
            (expected.bounds[0].x, expected.bounds[0].width)
        );
        assert!(bound.width > 1024);
    }

    #[test]
    fn reordered_auto_fit_object_uses_fresh_geometry_before_first_keyboard_edit() {
        use eframe::App;
        use ptouch_render::document::{LabelElement, LabelObject, TextBox};

        let first_slot = TextBox {
            x_mm: 5.0,
            y_mm: 1.0,
            width_mm: 6.0,
            height_mm: 4.0,
            ..TextBox::default()
        };
        let (mut app, _tx) = app(AppState {
            document_version: 3,
            selected_element: Some(0),
            elements: vec![
                LabelElement::Object(LabelObject::text("A", first_slot.clone())),
                LabelElement::Object(LabelObject::text(
                    "BBBBBBBBBBBB",
                    TextBox {
                        x_mm: 20.0,
                        width_mm: 18.0,
                        ..first_slot.clone()
                    },
                )),
            ],
            ..AppState::default()
        });
        let context = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        let mut run_frame = |app: &mut PtouchApp, events| {
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1400.0, 1000.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| app.ui(ui, &mut frame),
            );
            output.textures_delta.clear();
        };
        run_frame(&mut app, vec![]);
        let expected = app.state.resolved_content_box(0).unwrap();
        let stale_index_geometry = app.state.resolved_content_box(1).unwrap();
        assert!((expected.width_mm - stale_index_geometry.width_mm).abs() > 1.0);
        assert_eq!(app.state.document_version, 3);

        // This is the model mutation made by a sidebar reorder. The cached
        // preview still describes the previous order when this UI frame begins.
        app.state.elements.swap(0, 1);
        app.state.selected_element = Some(1);
        app.state.mark_dirty();
        run_frame(
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::ArrowRight,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        let edited = app.state.elements[1].as_object().unwrap();
        let pinned = edited.content_box.as_ref().unwrap();
        assert_eq!(
            (pinned.width_mm, pinned.height_mm),
            (expected.width_mm, expected.height_mm)
        );
        assert!((pinned.offset_x_mm - expected.offset_x_mm - 0.1).abs() < 1e-6);
        assert_eq!(pinned.offset_y_mm, expected.offset_y_mm);
        assert_eq!(edited.frame, first_slot);
        assert!(
            app.state.elements[0]
                .as_object()
                .unwrap()
                .content_box
                .is_none()
        );
        assert_eq!(app.state.document_version, 4);
    }

    #[test]
    fn adding_text_does_not_grow_right_properties_panel_across_frames() {
        use eframe::App;

        let mut state = AppState {
            available_fonts: vec!["DejaVu Sans".into(), "Liberation Mono".into()],
            ..Default::default()
        };
        state.add_text();
        let (mut app, _tx) = app(state);
        let context = egui::Context::default();
        crate::theme::apply(&context);
        let mut frame = eframe::Frame::_new_kittest();
        let mut panel_widths = Vec::new();
        for _ in 0..30 {
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1280.0, 800.0),
                    )),
                    ..Default::default()
                },
                |ui| app.ui(ui, &mut frame),
            );
            output.textures_delta.clear();
            let panel_w = context
                .memory(|m| m.area_rect(egui::Id::new("properties")))
                .map(|r| r.width())
                .unwrap_or(0.0);
            panel_widths.push(panel_w);
        }
        let w_early = panel_widths[3];
        let w_late = *panel_widths.last().unwrap();
        assert!(
            w_late < 400.0,
            "right properties panel grew unexpectedly wide: {panel_widths:?}"
        );
        assert!(
            (w_late - w_early).abs() < 1.0,
            "right properties panel drifted across frames ({w_early} -> {w_late}): {panel_widths:?}"
        );
    }
}

#[cfg(test)]
#[path = "editor_workflow_tests.rs"]
mod editor_workflow_tests;

#[cfg(all(test, target_os = "linux"))]
#[path = "bluetooth_tests.rs"]
mod bluetooth_tests;
