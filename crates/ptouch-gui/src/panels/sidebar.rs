// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Left sidebar panel: printer info, tape selection, and element list.

use log::info;

use ptouch_core::protocol::PrintQuality;

use crate::state::{AppState, CanvasEditTarget, CanvasTarget, PrinterTarget};

/// Render the left sidebar.
pub fn show_sidebar(ui: &mut egui::Ui, state: &mut AppState) {
    let rows = if state.layers_view { 3.0 } else { 2.0 };
    let footer_height = rows * (ui.spacing().interact_size.y + ui.spacing().item_spacing.y) + 4.0;
    egui::Panel::bottom("element_actions")
        .exact_size(footer_height)
        .show(ui, |ui| {
            show_element_actions(ui, state);
        });
    let settings_height = (ui.available_height() * 0.65).clamp(180.0, 480.0);
    egui::CollapsingHeader::new("Printer and tape")
        .default_open(true)
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("printer_settings")
                .max_height(settings_height)
                .show(ui, |ui| {
                    show_printer_section(ui, state);
                    ui.separator();
                    show_tape_section(ui, state);
                    ui.separator();
                    show_print_options(ui, state);
                    ui.separator();
                    show_mirror_section(ui, state);
                });
        });
    ui.separator();
    show_elements_section(ui, state);
}

/// Printer connection section.
///
/// Once connected, collapses bulky connection pickers into a compact status
/// strip with quick Refresh and a `Switch…` toggle so sidebar space goes to
/// tape/DPI controls and the elements list.
fn show_printer_section(ui: &mut egui::Ui, state: &mut AppState) {
    if state.printer_connected
        && !state.connection_drawer_open
        && !state.printer_target.is_network()
    {
        ui.horizontal(|ui| {
            let (dot_rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
            ui.painter()
                .circle_filled(dot_rect.center(), 3.5, crate::theme::SUCCESS);
            let model = state
                .printer_model
                .as_deref()
                .unwrap_or("Connected")
                .to_string();
            ui.add(egui::Label::new(egui::RichText::new(&model).small().strong()).truncate())
                .on_hover_text(&model);
        });
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !state.is_printer_busy() && state.printer_cmd_tx.is_some(),
                    egui::Button::new("↻ Refresh").small(),
                )
                .on_hover_text("Re-query printer status to detect tape cartridge swaps")
                .clicked()
            {
                state.request_printer_status();
                info!("Manual printer refresh requested");
            }
            if ui
                .small_button("Switch…")
                .on_hover_text("Show full USB / Wi-Fi / Bluetooth printer connection picker")
                .clicked()
            {
                state.connection_drawer_open = true;
            }
        });
        if state.printer_needs_check {
            ui.colored_label(
                crate::theme::WARNING,
                "Check the printer before sending another label.",
            );
            if ui.button("Printer has stopped").clicked() {
                state.printer_needs_check = false;
                state.request_printer_status();
            }
        }
        return;
    }

    let heading = ui
        .horizontal(|ui| {
            let heading = ui.heading("Connection");
            if state.printer_connected && !state.printer_target.is_network() {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("Collapse")
                        .on_hover_text("Hide connection picker while printer stays connected")
                        .clicked()
                    {
                        state.connection_drawer_open = false;
                    }
                });
            }
            heading
        })
        .inner;
    ui.add_space(4.0);

    let old_target = state.printer_target.clone();
    ui.add_enabled_ui(!state.is_printer_busy(), |ui| {
        egui::ComboBox::from_id_salt("printer_connection")
            .width(ui.available_width())
            .truncate()
            .selected_text(state.printer_target.label())
            .show_ui(ui, |ui| {
                ui.selectable_value(
                    &mut state.printer_target,
                    crate::state::PrinterTarget::Usb,
                    "USB (automatic)",
                );
                let wifi = PrinterTarget::Network(
                    state.saved_ip.map(|ip| ip.to_string()).unwrap_or_default(),
                );
                if ui
                    .selectable_label(state.printer_target.is_network(), wifi.label())
                    .clicked()
                    && !state.printer_target.is_network()
                {
                    state.printer_target = wifi;
                }
                for target in state.usb_targets.iter().chain(&state.bluetooth_targets) {
                    ui.selectable_value(&mut state.printer_target, target.clone(), target.label());
                }
            })
            .response
            .labelled_by(heading.id)
            .on_hover_text(state.printer_target.label());
    });
    if state.printer_target != old_target {
        if state.printer_connected {
            let new_target = std::mem::replace(&mut state.printer_target, old_target.clone());
            state.remember_current_printer_profile();
            state.printer_target = new_target;
        }
        let old_preview_dpi = state.preview_render_dpi();
        if !state.printer_target.is_network() {
            state.last_connected_target = Some(state.printer_target.clone());
        }
        state.calibration_enabled = false;
        state.printer_connected = false;
        state.preview_status = None;
        state.printer_quality_modes = false;
        state.print_quality = PrintQuality::Standard;
        state.preview_uses_printer = false;
        state.update_tape_pixels();
        state.rescale_zoom_for_dpi(old_preview_dpi, state.preview_render_dpi());
        state.mark_all_tracks_dirty();
        state.print_preview.needs_refresh = true;
        state.printer_model = None;
        state.printer_device = None;
        state.printer_manual_tape = false;
        state.printer_media_error = None;
        #[cfg(target_os = "linux")]
        state.network_choices.clear();
        state.auto_cut = !state.printer_target.is_bluetooth();
        state.print_preview.cut_mode = ptouch_core::protocol::CutMode::FullCutEach;
        state.print_preview.network_chain = false;
        if state.printer_target.is_network() {
            state.printer_status = None;
            if let Some(tx) = &state.printer_cmd_tx {
                let _ = tx.send(crate::state::PrinterCommand::PausePolling);
            }
        } else {
            state.printer_status = Some("Connecting...".to_string());
            state.request_printer_status();
        }
    }

    if state.printer_target.is_network() {
        show_network(ui, state);
        return;
    }

    #[cfg(any(target_os = "linux", target_os = "macos", test))]
    if ui
        .add_enabled(
            !state.is_printer_busy() && state.printer_cmd_tx.is_some(),
            egui::Button::new("Find Bluetooth printers"),
        )
        .on_hover_text("Scan BlueZ / system Bluetooth for paired Brother P-Touch printers")
        .clicked()
    {
        state.request_bluetooth_discovery();
    }
    if state.bluetooth_discovering {
        ui.label("Finding Bluetooth printers...");
    }
    if let Some(message) = &state.bluetooth_discovery_error {
        ui.label(format!("Bluetooth: {message}"));
    }

    let model_text = state.printer_model.as_deref().unwrap_or("Not connected");
    ui.label(format!("Model: {}", model_text));

    let status_text = if state.connecting {
        "Connecting..."
    } else {
        state.printer_status.as_deref().unwrap_or("Scanning...")
    };
    ui.label(format!("Status: {}", status_text));
    if state.printer_needs_check {
        ui.label("Check the printer before sending another label.");
        if ui.button("Printer has stopped").clicked() {
            state.printer_needs_check = false;
            state.request_printer_status();
        }
    }

    ui.add_space(4.0);
    if ui
        .add_enabled(
            !state.is_printer_busy() && state.printer_cmd_tx.is_some(),
            egui::Button::new("Refresh"),
        )
        .on_hover_text("Re-query the selected printer to detect newly inserted tape cartridges")
        .clicked()
    {
        state.request_printer_status();
        info!("Manual printer refresh requested");
    }
}

fn show_network(ui: &mut egui::Ui, state: &mut AppState) {
    if state.printer_cmd_tx.is_none() {
        ui.label("Offline mode. Reopen the editor without --offline to connect.");
        return;
    }
    ui.small("Experimental · Trusted LAN only");
    let enabled = !state.is_printer_busy();
    let PrinterTarget::Network(address) = &mut state.printer_target else {
        return;
    };
    let label = ui.label("Printer IP address");
    let edit = ui
        .add_enabled(
            enabled,
            egui::TextEdit::singleline(address)
                .hint_text("e.g. 192.0.2.10")
                .char_limit(64)
                .desired_width(ui.available_width()),
        )
        .labelled_by(label.id);
    let changed = edit.changed();
    #[cfg(target_os = "linux")]
    let mut changed = changed;
    #[cfg(target_os = "linux")]
    if enabled && !state.network_choices.is_empty() {
        egui::ComboBox::from_id_salt("avahi_results")
            .selected_text("Choose printer IP")
            .show_ui(ui, |ui| {
                for ip in &state.network_choices {
                    if ui.selectable_label(false, ip.to_string()).clicked() {
                        *address = ip.to_string();
                        changed = true;
                    }
                }
            });
    }
    if changed {
        #[cfg(target_os = "linux")]
        state.network_choices.clear();
        state.printer_connected = false;
        state.printer_model = None;
        state.printer_status = None;
        state.preview_status = None;
        state.calibration_enabled = false;
    }
    if state.printer_needs_check {
        ui.label("Transfer interrupted. Count the printed labels before retrying.");
        if ui.button("I checked the printer").clicked() {
            state.printer_needs_check = false;
            state.request_printer_status();
        }
        return;
    }
    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let ip = address.trim().parse::<std::net::IpAddr>().ok();
    let empty = address.trim().is_empty();
    let check = ui.horizontal_wrapped(|ui| {
        let check = ui.add_enabled(enabled && !empty, egui::Button::new("Check printer"))
            .on_hover_text("Read the model and tape width without feeding or cutting tape.");
        #[cfg(target_os = "linux")]
        if ui.add_enabled(enabled, egui::Button::new("Find IP"))
            .on_hover_text("Find IPv4 printers with Avahi on this network. Check the model before printing.")
            .clicked()
            && let Some(tx) = &state.printer_cmd_tx
        {
            state.network_choices.clear();
            state.network_discovering = tx.send(crate::state::PrinterCommand::DiscoverNetwork).is_ok();
            state.printer_status = Some(if state.network_discovering { "Looking for printers…" } else { "Restart the editor to reconnect." }.into());
        }
        check.clicked()
    }).inner;
    if enabled && (enter || check) {
        #[cfg(target_os = "linux")]
        state.network_choices.clear();
        if ip.is_some() {
            state.request_printer_status();
        } else {
            state.printer_status = Some("Enter an IP address without a port or URL.".into());
        }
    }
    if enabled {
        if state.printer_connected && ip.is_some() && ip != state.saved_ip {
            let label = if state.saved_ip.is_some() {
                "Replace saved IP"
            } else {
                "Save IP"
            };
            if ui.button(label).on_hover_text("Remember this IP here and check the printer on startup when Wi-Fi is selected.").clicked() {
                state.saved_ip = ip;
            }
        } else if let Some(saved) = state.saved_ip
            && ui
                .button("Forget saved IP")
                .on_hover_text(format!(
                    "Stop remembering {saved} after closing the editor."
                ))
                .clicked()
        {
            state.saved_ip = None;
        }
    }
    if state.connecting {
        ui.label(if state.printer_model.is_some() {
            "Waiting for the printer…"
        } else {
            "Checking printer and tape…"
        });
    } else if state.operation_in_progress {
        ui.label("Sending print job…");
    } else if let Some(message) = &state.printer_status {
        ui.label(message);
    } else {
        ui.small("Check the model and tape without printing.");
    }
}

/// Tape width selection section.
fn show_tape_section(ui: &mut egui::Ui, state: &mut AppState) {
    ui.heading("Tape");
    ui.add_space(4.0);

    let tapes = state.available_tapes();
    let tape_label = |width: u8, pixels: u32| {
        let width = if width == 4 {
            "3.5".to_string()
        } else {
            width.to_string()
        };
        format!("{width} mm ({pixels} px)")
    };
    let current_label = if tapes
        .iter()
        .any(|tape| tape.width_mm == state.tape_width_mm)
    {
        tape_label(state.tape_width_mm, state.tape_width_px)
    } else {
        format!("{} mm (unsupported)", state.tape_width_mm)
    };
    if state.printer_manual_tape && state.printer_connected {
        ui.small("TZe tape (manual selection)");
    }

    ui.add_enabled_ui(
        state.printer_target.is_usb() || !state.printer_connected,
        |ui| {
            egui::ComboBox::from_label("Width")
                .selected_text(&current_label)
                .show_ui(ui, |ui| {
                    for t in tapes {
                        let label = tape_label(t.width_mm, u32::from(t.pixels));
                        if ui
                            .selectable_value(&mut state.tape_width_mm, t.width_mm, &label)
                            .clicked()
                        {
                            state.update_tape_pixels();
                            state.mark_all_tracks_dirty();
                            info!("Tape changed: {} mm", t.width_mm);
                        }
                    }
                });
        },
    );

    egui::ComboBox::from_label("Design DPI")
        .selected_text(state.design_dpi.to_string())
        .show_ui(ui, |ui| {
            let mut selected_dpi = state.design_dpi;
            for dpi in [180, 360] {
                if ui.selectable_value(&mut selected_dpi, dpi, dpi.to_string()).changed() {
                    state.set_design_dpi(selected_dpi);
                }
            }
        }).response.on_hover_text("Saved with the layout; used for offline preview and export. Connected printers use their own DPI.");
    let source = if state.printer_connected {
        "printer"
    } else if state.preview_uses_printer {
        "last printer"
    } else {
        "design"
    };
    let dpi_text = if state.is_high_res_180x360() {
        format!("Preview: 180×360 DPI High-Res ({source})")
    } else {
        format!("Preview: {} DPI ({source})", state.target_dpi())
    };
    ui.label(dpi_text);
    ui.small(format!("Printable height: {:.2} mm", state.printable_height_mm()))
        .on_hover_text("The printable area is narrower than the nominal tape. Layout Y coordinates start at its top edge.");
    if !state.printer_connected
        && state.preview_uses_printer
        && ui.button("Use design DPI").clicked()
    {
        let old_preview_dpi = state.preview_render_dpi();
        state.preview_uses_printer = false;
        state.update_tape_pixels();
        state.rescale_zoom_for_dpi(old_preview_dpi, state.preview_render_dpi());
        state.mark_all_tracks_dirty();
        state.print_preview.needs_refresh = true;
    }
}

/// Print options: auto-cut toggle and quality selection.
fn show_print_options(ui: &mut egui::Ui, state: &mut AppState) {
    ui.heading("Print Options");
    ui.add_space(4.0);
    if state.printer_target.is_network() {
        ui.label("Select Print… for copies, half cut and chain printing.");
    } else if state.printer_target.is_bluetooth() {
        let cut_name = match state.print_preview.cut_mode {
            ptouch_core::protocol::CutMode::FullCutEach => "Full cut each",
            ptouch_core::protocol::CutMode::HalfCutCoil => "Half-cut strip",
            ptouch_core::protocol::CutMode::ContinuousStrip => "Full cut at end",
            ptouch_core::protocol::CutMode::NoCut => "Not cut at all",
        };
        ui.horizontal(|ui| {
            ui.label(format!("Cut: {cut_name}"));
            if ui
                .small_button("Change…")
                .on_hover_text("Open Print Preview to choose copies, cut mode (full cut, half-cut, or not cut at all), and feed margins")
                .clicked()
            {
                state.print_preview.open_current();
            }
        });
    } else {
        ui.horizontal(|ui| {
            let label = if state.auto_cut { "Auto cut" } else { "No cut" };
            ui.label(label);
            if ui
                .add(crate::widgets::toggle(&mut state.auto_cut))
                .on_hover_text(
                    "Cut tape automatically after printing; further cut modes are in Print Preview",
                )
                .changed()
            {
                state.print_preview.cut_mode = if state.auto_cut {
                    ptouch_core::protocol::CutMode::FullCutEach
                } else {
                    ptouch_core::protocol::CutMode::NoCut
                };
                state.remember_current_printer_profile();
            }
        });
    }

    if state.can_use_quality_modes() {
        let is_180_head = state.target_dpi() == 180;
        let quality_label = |q: PrintQuality| match (is_180_head, q) {
            (true, PrintQuality::Standard) => "Standard (180×180 dpi)",
            (true, PrintQuality::HighRes) => "High-Res (180×360 dpi)",
            (true, PrintQuality::Draft) => "Standard (180×180 dpi)",
            (false, PrintQuality::Standard) => "Standard",
            (false, PrintQuality::HighRes) => "High resolution",
            (false, PrintQuality::Draft) => "Draft (high speed)",
        };
        let options: &[PrintQuality] = if is_180_head {
            &[PrintQuality::Standard, PrintQuality::HighRes]
        } else {
            &[
                PrintQuality::Standard,
                PrintQuality::HighRes,
                PrintQuality::Draft,
            ]
        };
        egui::ComboBox::from_label("Quality")
            .selected_text(quality_label(state.print_quality))
            .show_ui(ui, |ui| {
                for &q in options {
                    let old_preview_dpi = state.preview_render_dpi();
                    if ui
                        .selectable_value(&mut state.print_quality, q, quality_label(q))
                        .changed()
                    {
                        state.rescale_zoom_for_dpi(old_preview_dpi, state.preview_render_dpi());
                        state.mark_all_tracks_dirty();
                        state.print_preview.needs_refresh = true;
                        state.remember_current_printer_profile();
                    }
                }
            })
            .response
            .on_hover_text(if is_180_head {
                "PT-E560BT has a 128-dot (180 dpi) vertical head and supports 360 dpi along the tape length in High-Res mode (ESC i K bit 6)."
            } else {
                "Select printer feed resolution quality mode"
            });
    }
    show_calibration(ui, state);
}

fn show_calibration(ui: &mut egui::Ui, state: &mut AppState) {
    ui.collapsing("Position calibration", |ui| {
        if ui
            .button("Open visual calibration preview…")
            .on_hover_text(
                "Open the Position Calibration dialog with a live visual schematic showing how horizontal offset shifts ink relative to the cut line.",
            )
            .clicked()
        {
            state.calibration_open = true;
        }
        ui.add_enabled_ui(!state.is_printer_busy(), |ui| {
            ui.checkbox(&mut state.calibration_enabled, "Use custom correction")
                .on_hover_text(
                    "Apply the horizontal offset below when printing or exporting a corrected image.",
                );
            ui.small("Default keeps the printer's current behavior.");
            ui.horizontal(|ui| {
                ui.label("Offset:");
                ui.add(
                    crate::widgets::decimal_drag(&mut state.calibration.offset_mm)
                        .range(-100.0..=100.0)
                        .min_decimals(2)
                        .max_decimals(3)
                        .speed(0.1)
                        .suffix(" mm"),
                )
                .on_hover_text(
                    "Positive adds leading blank space before ink; negative trims leading blank space only.",
                );
            });
            ui.small("Positive adds leading space. Negative removes blank space only.");
            ui.label("Saved profile:");
            egui::ComboBox::from_id_salt("calibration_profile")
                .selected_text(&state.calibration.name)
                .show_ui(ui, |ui| {
                    for profile in state.calibration_profiles.values() {
                        if ui
                            .selectable_label(state.calibration.name == profile.name, &profile.name)
                            .clicked()
                        {
                            state.calibration = profile.clone();
                            state.calibration_enabled = true;
                        }
                    }
                })
                .response
                .on_hover_text("Load a saved calibration profile by printer and cut mode");
            ui.add(
                egui::TextEdit::singleline(&mut state.calibration.name)
                    .desired_width(ui.available_width())
                    .hint_text("Printer and cut mode"),
            )
            .on_hover_text("Profile name used when saving this calibration offset");
            ui.small("Save a separate profile for each printer and cut mode.");
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button("Save profile")
                    .on_hover_text("Save this offset under the profile name above in app settings")
                    .clicked()
                {
                    match state.calibration.validate() {
                        Ok(()) => {
                            state
                                .calibration_profiles
                                .insert(state.calibration.name.clone(), state.calibration.clone());
                            state.status_message = "Calibration profile saved".into();
                        }
                        Err(e) => state.status_message = e.to_string(),
                    }
                }
                if ui
                    .button("Default")
                    .on_hover_text("Disable custom calibration and use the printer's default alignment")
                    .clicked()
                {
                    state.calibration_enabled = false;
                }
                if ui
                    .button("Load file")
                    .on_hover_text("Import a .toml calibration profile from disk")
                    .clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("Calibration", &["toml"])
                        .pick_file()
                {
                    match std::fs::read_to_string(path)
                        .map_err(|e| e.to_string())
                        .and_then(|text| {
                            ptouch_render::calibration::PrintCalibration::from_toml(&text)
                                .map_err(|e| e.to_string())
                        }) {
                        Ok(profile) => {
                            state.calibration = profile;
                            state.calibration_enabled = true;
                        }
                        Err(e) => state.status_message = e,
                    }
                }
                if ui
                    .button("Export profile")
                    .on_hover_text("Save this calibration profile to a .toml file for sharing or CLI use")
                    .clicked()
                {
                    match state.calibration.to_toml() {
                        Ok(text) => {
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("Calibration", &["toml"])
                                .set_file_name("printer-calibration.toml")
                                .save_file()
                            {
                                match std::fs::write(path, text) {
                                    Ok(()) => {
                                        state.status_message = "Calibration profile exported".into()
                                    }
                                    Err(e) => state.status_message = e.to_string(),
                                }
                            }
                        }
                        Err(e) => state.status_message = e.to_string(),
                    }
                }
            });
            if ui
                .add_enabled(
                    crate::output_tools::preview_ready(state),
                    egui::Button::new("Export corrected image"),
                )
                .on_hover_text(
                    "Export a PNG/JPEG of this label WITH the calibration offset applied (unlike File → Export Image, which exports the unshifted design).",
                )
                .on_disabled_hover_text("Add content to the active label first.")
                .clicked()
            {
                crate::output_tools::export_corrected(state);
            }
        });
    });
}

/// Whole-label mirror section: flip the entire composed label.
///
/// This applies once after all elements are composed and is separate from the
/// per-element flip on the properties panel.
fn show_mirror_section(ui: &mut egui::Ui, state: &mut AppState) {
    ui.collapsing("Whole-Label Mirror", |ui| {
        ui.small("Flips the entire composed label (e.g., clear tape viewed through glass). To flip a single object, use Object Mirror on the right.");
        if ui
            .checkbox(&mut state.overall_flip_h, "Mirror whole label H (left-right)")
            .on_hover_text("Flip the entire final composed label horizontally")
            .changed()
        {
            state.mark_dirty();
            info!("Whole-label horizontal flip: {}", state.overall_flip_h);
        }
        if ui
            .checkbox(&mut state.overall_flip_v, "Mirror whole label V (top-bottom)")
            .on_hover_text("Flip the entire final composed label vertically")
            .changed()
        {
            state.mark_dirty();
            info!("Whole-label vertical flip: {}", state.overall_flip_v);
        }
    });
}

/// Element rows scroll independently of settings and actions.
fn show_elements_section(ui: &mut egui::Ui, state: &mut AppState) {
    ui.heading("Elements");
    ui.horizontal(|ui| {
        for (layers, label, tip) in [
            (false, "Layout order", "Show elements in document order"),
            (
                true,
                "Layers",
                "Show elements ordered by z-layer (front to back)",
            ),
        ] {
            if ui
                .selectable_value(&mut state.layers_view, layers, label)
                .on_hover_text(tip)
                .clicked()
            {
                crate::editor_navigation::set_focus(
                    ui.ctx(),
                    crate::editor_navigation::EditorFocus::Elements,
                );
            }
        }
    });
    let scroll = egui::ScrollArea::vertical()
        .id_salt((
            if state.layers_view {
                "layer_rows"
            } else {
                "element_rows"
            },
            state.file_view_generation,
        ))
        .max_height(ui.available_height().max(24.0))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if state.layers_view {
                super::scene_tools::show_layers(ui, state);
            } else {
                ui.small("Drag rows to change their order.");
                if state.elements.is_empty() {
                    ui.label("(no elements)");
                } else {
                    show_element_rows(ui, state);
                }
            }
        });
    if ui.input(|input| input.pointer.primary_pressed())
        && let Some(pointer) = ui.input(|input| input.pointer.interact_pos())
        && scroll.inner_rect.contains(pointer)
        && ui.ctx().layer_id_at(pointer) == Some(ui.layer_id())
    {
        crate::editor_navigation::set_focus(
            ui.ctx(),
            crate::editor_navigation::EditorFocus::Elements,
        );
    }
    crate::editor_navigation::scroll_drag_near_edge(ui, &scroll);
}

fn show_element_rows(ui: &mut egui::Ui, state: &mut AppState) {
    let mut action: Option<ElementAction> = None;
    let mut selection = None;
    let order = state.layout_order();
    crate::editor_navigation::list_keyboard(ui, state, &order);
    let selected_indices = state.selected_indices();
    for (row, idx) in order.iter().copied().enumerate() {
        let element = &state.elements[idx];
        let object_target = CanvasTarget {
            element: idx,
            edit: CanvasEditTarget::Content,
        };
        let slot_target = CanvasTarget {
            element: idx,
            edit: CanvasEditTarget::Slot,
        };
        let attached = element.as_object().is_some_and(|object| {
            object
                .scene
                .as_ref()
                .is_some_and(|scene| scene.anchor.is_some())
        });
        if !attached
            && let Some(object) = element.as_object()
            && object.sequence.is_some()
            && object.frame.position == ptouch_render::document::PositionMode::Absolute
        {
            let x = object.frame.x_mm;
            ui.horizontal_wrapped(|ui| {
                ui.small(format!("Sequence · X {x:.2} mm"))
                    .on_hover_text("Fixed sequence start. Up/Down stays in this sequence; dragging into another sequence moves the whole object.");
                if state.previous_sequence_end(idx).is_some()
                    && ui.small_button("Connect")
                        .on_hover_text("Connect to the previous sequence without moving anything. Then adjust Gap before for continuous spacing.")
                        .clicked()
                {
                    action = Some(ElementAction::Connect(idx));
                }
            });
        }
        let has_slot = !attached
            && matches!(
                element,
                crate::state::LabelElement::Object(_)
                    | crate::state::LabelElement::Text {
                        text_box: Some(_),
                        ..
                    }
            );
        let flow = element.as_object().is_some_and(|o| {
            o.frame.position == ptouch_render::document::PositionMode::Relative
                || o.layout
                    .as_ref()
                    .is_some_and(|p| p.placement == ptouch_render::object_layout::Placement::Flow)
        }) || !state.slot_followers(idx).is_empty();
        let label = format!(
            "{}. {} {}{}",
            row + 1,
            if flow { "↔" } else { "•" },
            element.display_name(),
            if element
                .as_object()
                .is_some_and(|o| o.scene.as_ref().is_some_and(|s| s.anchor.is_some()))
            {
                " ↗"
            } else {
                ""
            }
        );
        let response = ui
            .horizontal(|ui| {
                if attached {
                    ui.add_space(12.0);
                }
                let row_width = ui.available_width().max(20.0);

                ui.add_sized(
                    [row_width, ui.spacing().interact_size.y],
                    egui::Button::selectable(
                        selected_indices.contains(&idx),
                        (&label, egui::Atom::grow()),
                    )
                    .truncate()
                    .sense(egui::Sense::click_and_drag()),
                )
                .on_hover_text(format!(
                    "{label}\n{}",
                    if attached {
                        "Attached: moves with its host. Use Layers to change drawing order."
                    } else if flow {
                        "In sequence: reordering changes physical placement."
                    } else {
                        "Free position: reordering preserves X/Y coordinates."
                    }
                ))
            })
            .inner;
        crate::editor_navigation::reveal_selected_row(ui, &response, state, idx);
        if response.clicked() || response.drag_started() {
            let modifiers = ui.input(|input| input.modifiers);
            if !response.drag_started()
                || (!(modifiers.shift || modifiers.command || modifiers.ctrl)
                    && (selected_indices.len() <= 1 || !selected_indices.contains(&idx)))
            {
                state.select_list_item(idx, modifiers, &order);
                crate::editor_navigation::set_focus(
                    ui.ctx(),
                    crate::editor_navigation::EditorFocus::Elements,
                );
                crate::editor_navigation::request_canvas_reveal(ui.ctx(), idx);
            }
        }
        response.context_menu(|ui| {
            if ui.button("Duplicate").clicked() {
                action = Some(ElementAction::Duplicate(idx));
                ui.close();
            }
            if let Some(previous) = state.previous_layout_index(idx).filter(|_| !attached) {
                if state.can_swap_positions(idx, previous)
                    && ui
                        .button("Swap positions with previous")
                        .on_hover_text(
                            "Exchange X/Y coordinates; each object keeps its size and content",
                        )
                        .clicked()
                {
                    action = Some(ElementAction::SwapPositions(idx, previous));
                    ui.close();
                }
                if state.can_swap_content(idx, previous)
                    && ui
                        .button("Swap content with previous")
                        .on_hover_text(
                            "Exchange content and its transforms while keeping layout allocations",
                        )
                        .clicked()
                {
                    action = Some(ElementAction::SwapContent(idx, previous));
                    ui.close();
                }
            }
            if ui.button("Edit content").clicked() {
                selection = Some(object_target);
                ui.close();
            }
            if ui
                .add_enabled(has_slot, egui::Button::new("Adjust layout…"))
                .clicked()
            {
                selection = Some(slot_target);
                ui.close();
            }
        });
        if !attached
            && selected_indices.len() <= 1
            && !ui.input(|input| {
                input.modifiers.shift || input.modifiers.command || input.modifiers.ctrl
            })
        {
            response.dnd_set_drag_payload(ElementDrag(idx));
        }
        if let Some(source) = response.dnd_hover_payload::<ElementDrag>()
            && state.layout_host(idx) != Some(source.0)
        {
            let y = if source.0 < idx {
                response.rect.bottom()
            } else {
                response.rect.top()
            };
            let hint = match (
                state.flow_chain(source.0),
                state.layout_host(idx).and_then(|i| state.flow_chain(i)),
            ) {
                (Some(from), Some(to)) if from != to => "Move into fixed sequence · gap retained",
                (Some(_), _) => "Reorder sequence",
                _ => "List order · keep position",
            };
            let color = egui::Color32::from_rgb(235, 160, 60);
            let text =
                ui.painter()
                    .layout_no_wrap(hint.into(), egui::FontId::proportional(11.0), color);
            let position = egui::pos2(
                response.rect.right() - text.size().x - 2.0,
                y - text.size().y - 2.0,
            );
            ui.painter().rect_filled(
                egui::Rect::from_min_size(position, text.size() + egui::vec2(2.0, 2.0)),
                2.0,
                ui.visuals().panel_fill,
            );
            ui.painter().galley(position, text, color);
            ui.painter().line_segment(
                [
                    egui::pos2(response.rect.left(), y),
                    egui::pos2(response.rect.right(), y),
                ],
                egui::Stroke::new(2.0, egui::Color32::from_rgb(205, 115, 0)),
            );
        }
        if let Some(source) = response.dnd_release_payload::<ElementDrag>() {
            action = Some(ElementAction::MoveTo(source.0, idx));
        }
    }
    if let Some(target) = selection {
        state.set_selected_indices(&[target.element], Some(target.element));
        state.select_canvas_target(Some(target));
        crate::editor_navigation::set_focus(
            ui.ctx(),
            crate::editor_navigation::EditorFocus::Elements,
        );
        crate::editor_navigation::request_canvas_reveal(ui.ctx(), target.element);
    }

    if let Some(action) = action {
        apply_element_action(state, action);
    }
}

fn show_element_actions(ui: &mut egui::Ui, state: &mut AppState) {
    let mut action = None;
    let selected = state.selected_element;
    ui.horizontal(|ui| {
        if ui
            .add_enabled(selected.is_some(), egui::Button::new("Duplicate"))
            .on_hover_text("Duplicate the selected object (Ctrl+D)")
            .clicked()
            && let Some(index) = selected
        {
            action = Some(ElementAction::Duplicate(index));
        }
        if ui
            .add_enabled(selected.is_some(), egui::Button::new("Delete"))
            .on_hover_text("Delete selected objects and their attached objects.")
            .clicked()
            && let Some(index) = selected
        {
            action = Some(ElementAction::Delete(index));
        }
    });
    if state.layers_view {
        super::scene_tools::show_layer_actions(ui, state);
    } else {
        ui.horizontal(|ui| {
            for (label, forward) in [("Up", false), ("Down", true)] {
                let next = selected.and_then(|index| state.layout_neighbor(index, forward));
                if ui
                    .add_enabled(
                        next.is_some() && state.selected_indices().len() == 1,
                        egui::Button::new(label),
                    )
                    .on_hover_text("Change the order within this sequence")
                    .clicked()
                    && let (Some(index), Some(next)) = (selected, next)
                {
                    action = Some(ElementAction::MoveTo(index, next));
                }
            }
        });
    }
    if let Some(action) = action {
        apply_element_action(state, action);
    }
}

fn apply_element_action(state: &mut AppState, act: ElementAction) {
    match act {
        ElementAction::SwapPositions(index, previous) => {
            state.swap_positions(index, previous);
        }
        ElementAction::SwapContent(index, previous) => {
            state.swap_content(index, previous);
        }
        ElementAction::Connect(index) => {
            state.connect_sequence(index);
        }
        ElementAction::Duplicate(idx) => {
            if !state.selected_indices().contains(&idx) {
                state.set_selected_indices(&[idx], Some(idx));
            }
            state.copy_selection();
        }
        ElementAction::MoveTo(from, to) => move_element(state, from, to),
        ElementAction::Delete(idx) => {
            if !state.selected_indices().contains(&idx) {
                state.set_selected_indices(&[idx], Some(idx));
            }
            state.delete_selection();
        }
    }
}
#[derive(Clone, Copy)]
struct ElementDrag(usize);

fn move_element(state: &mut AppState, from: usize, to: usize) {
    state.reorder_object(from, to);
}

/// Deferred actions for element list manipulation.
enum ElementAction {
    SwapPositions(usize, usize),
    SwapContent(usize, usize),
    Connect(usize),
    Duplicate(usize),
    MoveTo(usize, usize),
    Delete(usize),
}

#[cfg(test)]
mod tests {
    use super::*;
    use ptouch_render::document::{LabelElement, LabelObject, PositionMode, TextBox};

    fn list_frame(
        context: &egui::Context,
        state: &mut AppState,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let mut output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(300.0, 500.0),
                )),
                events,
                ..Default::default()
            },
            |ui| show_elements_section(ui, state),
        );
        output.textures_delta.clear();
        output
    }

    fn pointer_event(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Default::default(),
        }
    }

    fn text_position(output: &egui::FullOutput, text: &str) -> egui::Pos2 {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(shape) if shape.galley.text().starts_with(text) => {
                    Some(shape.pos + shape.galley.rect.center().to_vec2())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing text: {text}"))
    }

    fn printer_frame(
        context: &egui::Context,
        state: &mut AppState,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let mut output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320.0, 500.0),
                )),
                events,
                ..Default::default()
            },
            |ui| show_printer_section(ui, state),
        );
        output.textures_delta.clear();
        output
    }

    fn click_printer(context: &egui::Context, state: &mut AppState, label: &str) {
        let output = printer_frame(context, state, vec![]);
        let pos = text_position(&output, label);
        printer_frame(
            context,
            state,
            vec![
                egui::Event::PointerMoved(pos),
                pointer_event(pos, egui::PointerButton::Primary, true),
            ],
        );
        printer_frame(
            context,
            state,
            vec![pointer_event(pos, egui::PointerButton::Primary, false)],
        );
    }

    #[test]
    fn network_address_requires_an_explicit_check_and_edits_invalidate_it() {
        use crate::state::PrinterCommand;
        let (tx, rx) = std::sync::mpsc::channel();
        let mut state = AppState {
            printer_cmd_tx: Some(tx),
            printer_connected: true,
            ..Default::default()
        };
        let context = egui::Context::default();
        click_printer(&context, &mut state, "Switch…");
        click_printer(&context, &mut state, "USB (automatic)");
        click_printer(&context, &mut state, "Wi-Fi (PT-P900W)");
        assert!(matches!(rx.try_recv(), Ok(PrinterCommand::PausePolling)));
        assert!(!state.printer_ready_for_output());
        click_printer(&context, &mut state, "e.g. 192.0.2.10");
        printer_frame(
            &context,
            &mut state,
            vec![egui::Event::Text("192.0.2.".into())],
        );
        click_printer(&context, &mut state, "Check printer");
        assert!(
            state
                .printer_status
                .as_ref()
                .unwrap()
                .contains("IP address")
        );
        assert!(rx.try_recv().is_err());
        click_printer(&context, &mut state, "192.0.2.");
        printer_frame(
            &context,
            &mut state,
            vec![
                egui::Event::Key {
                    key: egui::Key::End,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                },
                egui::Event::Text("10".into()),
            ],
        );
        assert!(rx.try_recv().is_err());
        click_printer(&context, &mut state, "Check printer");
        assert!(
            matches!(rx.try_recv(),Ok(PrinterCommand::Poll(PrinterTarget::Network(ip))) if ip=="192.0.2.10")
        );
        assert!(state.connecting);
        click_printer(&context, &mut state, "Check printer");
        assert!(rx.try_recv().is_err());
        state.connecting = false;
        state.printer_connected = true;
        click_printer(&context, &mut state, "192.0.2.10");
        printer_frame(&context, &mut state, vec![egui::Event::Text("1".into())]);
        assert!(!state.printer_connected);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn usb_refresh_and_bluetooth_discovery_are_explicit_separate_actions() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut state = AppState {
            printer_cmd_tx: Some(tx),
            ..AppState::default()
        };
        let before = state.document().to_toml_string().unwrap();
        let context = egui::Context::default();
        click_printer(&context, &mut state, "Refresh");
        assert!(matches!(
            rx.try_recv().unwrap(),
            crate::state::PrinterCommand::Poll(crate::state::PrinterTarget::Usb)
        ));
        assert!(rx.try_recv().is_err());
        click_printer(&context, &mut state, "Refresh");
        assert!(rx.try_recv().is_err());
        state.connecting = false;
        click_printer(&context, &mut state, "Find Bluetooth printers");
        assert!(matches!(
            rx.try_recv().unwrap(),
            crate::state::PrinterCommand::DiscoverBluetooth
        ));
        assert!(rx.try_recv().is_err());
        click_printer(&context, &mut state, "Refresh");
        assert!(rx.try_recv().is_err());
        assert_eq!(state.document().to_toml_string().unwrap(), before);
    }

    #[test]
    fn offline_bluetooth_controls_never_start_a_request() {
        let context = egui::Context::default();
        let mut state = AppState::default();
        for label in ["Refresh", "Find Bluetooth printers"] {
            click_printer(&context, &mut state, label);
            assert!(!state.is_printer_busy());
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn bluetooth_selection_polls_only_the_chosen_printer_and_resets_usb_options() {
        use crate::state::{PrinterCommand, PrinterTarget};
        let context = egui::Context::default();
        let target = PrinterTarget::Bluetooth {
            name: "PT-P710BT5678".into(),
            address: "AA:BB:CC:DD:EE:03".into(),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let mut state = AppState {
            printer_cmd_tx: Some(tx),
            printer_connected: true,
            printer_quality_modes: true,
            print_quality: PrintQuality::Draft,
            calibration_enabled: true,
            bluetooth_targets: vec![target.clone()],
            ..Default::default()
        };
        click_printer(&context, &mut state, "Switch…");
        assert!(state.connection_drawer_open);
        click_printer(&context, &mut state, "USB (automatic)");
        click_printer(&context, &mut state, "PT-P710BT");
        assert_eq!(state.printer_target, target);
        assert!(state.connecting && !state.printer_connected);
        assert!(!state.printer_quality_modes && !state.calibration_enabled);
        assert_eq!(state.print_quality, PrintQuality::Standard);
        assert!(matches!(rx.try_recv(), Ok(PrinterCommand::Poll(t)) if t == target));
        let frame = printer_frame(&context, &mut state, vec![]);
        text_position(&frame, "Status: Connecting");
        let mut options =
            context.run_ui(Default::default(), |ui| show_print_options(ui, &mut state));
        options.textures_delta.clear();
        text_position(&options, "Cut: ");
        click_printer(&context, &mut state, "Refresh");
        assert!(rx.try_recv().is_err());
        state.connecting = false;
        click_printer(&context, &mut state, "PT-P710BT");
        click_printer(&context, &mut state, "USB (automatic)");
        assert!(matches!(
            rx.try_recv(),
            Ok(PrinterCommand::Poll(PrinterTarget::Usb))
        ));
        assert!(state.auto_cut);
    }

    #[test]
    fn row_selects_one_object_and_layout_is_an_explicit_context_action() {
        let mut state = AppState {
            document_version: 3,
            elements: vec![LabelElement::Object(LabelObject::text(
                "PORT1",
                TextBox::default(),
            ))],
            needs_rerender: false,
            ..AppState::default()
        };
        let before = state.document().to_toml_string().unwrap();
        let context = egui::Context::default();
        let output = list_frame(&context, &mut state, vec![]);
        let row = text_position(&output, "1. ");
        list_frame(
            &context,
            &mut state,
            vec![
                egui::Event::PointerMoved(row),
                pointer_event(row, egui::PointerButton::Primary, true),
            ],
        );
        list_frame(
            &context,
            &mut state,
            vec![pointer_event(row, egui::PointerButton::Primary, false)],
        );
        assert_eq!(
            state.selected_canvas_target(),
            Some(CanvasTarget {
                element: 0,
                edit: CanvasEditTarget::Content,
            })
        );
        list_frame(
            &context,
            &mut state,
            vec![pointer_event(row, egui::PointerButton::Secondary, true)],
        );
        list_frame(
            &context,
            &mut state,
            vec![pointer_event(row, egui::PointerButton::Secondary, false)],
        );
        let menu = list_frame(&context, &mut state, vec![]);
        let slot = text_position(&menu, "Adjust layout…");
        list_frame(
            &context,
            &mut state,
            vec![
                egui::Event::PointerMoved(slot),
                pointer_event(slot, egui::PointerButton::Primary, true),
            ],
        );
        list_frame(
            &context,
            &mut state,
            vec![pointer_event(slot, egui::PointerButton::Primary, false)],
        );
        assert_eq!(
            state.selected_canvas_target().unwrap().edit,
            CanvasEditTarget::Slot
        );
        assert_eq!(state.document().to_toml_string().unwrap(), before);
        assert_eq!(state.document_version, 3);
        assert!(!state.needs_rerender);
    }

    #[test]
    fn reordering_keeps_chain_anchor_with_interleaved_free_objects() {
        let mut state = AppState {
            elements: vec![
                LabelElement::Object(LabelObject::text(
                    "A",
                    TextBox {
                        x_mm: 5.0,
                        ..TextBox::default()
                    },
                )),
                LabelElement::Object(LabelObject::text(
                    "B",
                    TextBox {
                        x_mm: 30.0,
                        ..TextBox::default()
                    },
                )),
                LabelElement::Object(LabelObject::text(
                    "C",
                    TextBox {
                        position: PositionMode::Relative,
                        gap_mm: 3.0,
                        ..TextBox::default()
                    },
                )),
            ],
            ..AppState::default()
        };
        assert_eq!(state.element_rect_mm(2).unwrap().0, 43.0);
        state.select_canvas_target(Some(CanvasTarget {
            element: 0,
            edit: CanvasEditTarget::Slot,
        }));
        move_element(&mut state, 0, 1);
        assert_eq!(state.element_rect_mm(0).unwrap().0, 30.0);
        assert_eq!(state.element_rect_mm(1).unwrap().0, 5.0);
        assert_eq!(state.element_rect_mm(2).unwrap().0, 43.0);
        assert_eq!(state.flow_chain(0), Some(vec![0, 2]));
        move_element(&mut state, 1, 0);
        move_element(&mut state, 2, 1);
        assert_eq!(state.selected_element, Some(1));
        assert_eq!(state.canvas_edit_target, CanvasEditTarget::Slot);
        assert_eq!(state.element_rect_mm(0).unwrap().0, 5.0);
        assert_eq!(state.element_rect_mm(1).unwrap().0, 30.0);
        assert_eq!(state.element_rect_mm(2).unwrap().0, 43.0);
        assert!(
            matches!(&state.elements[1].as_object().unwrap().content, ptouch_render::document::ObjectContent::Text { content, .. } if content == "C")
        );
    }
}
