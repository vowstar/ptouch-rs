// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Front-facing Position Calibration dialog with a live visual offset preview
//! and a built-in 180° reversal Vernier scale calibration print tool.

use ptouch_render::vernier::{
    VERNIER_MAX_UNITS, VERNIER_MIN_UNITS, VERNIER_MM_PER_UNIT, VernierStrip, mm_to_vernier_units,
    vernier_units_to_mm,
};

use crate::state::AppState;

/// Actions emitted by the Position Calibration dialog for `PtouchApp` to execute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalibrationAction {
    PrintVernierStrip {
        strip: VernierStrip,
        verify_current: bool,
    },
}

/// Render the front-facing Position Calibration window when `state.calibration_open` is true.
pub fn show_calibration_dialog(
    ctx: &egui::Context,
    state: &mut AppState,
) -> Option<CalibrationAction> {
    if !state.calibration_open {
        return None;
    }

    let mut open = true;
    let mut action: Option<CalibrationAction> = None;
    let verify_id = egui::Id::new("cal_vernier_verify_mode");
    let mut verify_current = ctx.data_mut(|d| d.get_temp::<bool>(verify_id).unwrap_or(false));

    let frame = egui::Frame::window(&ctx.global_style())
        .fill(crate::theme::PANEL_BG)
        .stroke(egui::Stroke::new(1.0, crate::theme::BORDER_STRONG))
        .inner_margin(egui::Margin::same(14));

    egui::Window::new("Position Calibration")
        .open(&mut open)
        .frame(frame)
        .fade_in(false)
        .order(egui::Order::Foreground)
        .default_width(470.0)
        .resizable(false)
        .show(ctx, |ui| {
            ui.label(
                egui::RichText::new(
                    "Fine-tune horizontal print placement relative to the printer's cutter.",
                )
                .small()
                .color(crate::theme::TEXT_SECONDARY),
            );
            ui.add_space(8.0);

            // Live visual schematic preview of what `offset_mm` does on physical tape!
            draw_offset_schematic(ui, state);
            ui.add_space(10.0);

            ui.add_enabled_ui(!state.is_printer_busy(), |ui| {
                ui.checkbox(&mut state.calibration_enabled, "Enable position calibration")
                    .on_hover_text(
                        "Apply the horizontal offset below when printing or exporting a corrected image. Turn off to use the printer's default placement.",
                    );

                ui.add_space(6.0);

                // Unitless Vernier scale reading (-10 .. +10, 0.5-step) synced directly with mm.
                ui.horizontal(|ui| {
                    ui.label("Vernier reading:");
                    let mut vernier_val = mm_to_vernier_units(state.calibration.offset_mm);
                    let v_drag = ui
                        .add(
                            egui::DragValue::new(&mut vernier_val)
                                .range(VERNIER_MIN_UNITS..=VERNIER_MAX_UNITS)
                                .speed(0.1)
                                .fixed_decimals(1)
                                .custom_formatter(|v, _| {
                                    if v > 0.001 {
                                        format!("+{v:.1}")
                                    } else {
                                        format!("{v:.1}")
                                    }
                                }),
                        )
                        .on_hover_text(
                            "Enter the matching tick number (-10 to +10, half-steps allowed) from the printed Vernier calibration pair. Each unit equals 0.50 mm.",
                        );
                    if ui
                        .small_button("−0.5")
                        .on_hover_text("Decrease Vernier reading by 0.5 unit (−0.25 mm)")
                        .clicked()
                    {
                        vernier_val = (vernier_val - 0.5).clamp(VERNIER_MIN_UNITS, VERNIER_MAX_UNITS);
                        state.calibration.offset_mm = vernier_units_to_mm(vernier_val);
                        state.calibration_enabled = state.calibration.offset_mm.abs() > 0.001;
                    }
                    if ui
                        .small_button("+0.5")
                        .on_hover_text("Increase Vernier reading by 0.5 unit (+0.25 mm)")
                        .clicked()
                    {
                        vernier_val = (vernier_val + 0.5).clamp(VERNIER_MIN_UNITS, VERNIER_MAX_UNITS);
                        state.calibration.offset_mm = vernier_units_to_mm(vernier_val);
                        state.calibration_enabled = state.calibration.offset_mm.abs() > 0.001;
                    }
                    if v_drag.changed() {
                        state.calibration.offset_mm = vernier_units_to_mm(vernier_val);
                        if state.calibration.offset_mm.abs() > 0.001 {
                            state.calibration_enabled = true;
                        }
                    }
                    ui.label(
                        egui::RichText::new(format!(
                            "(1 unit = {:.2} mm)",
                            VERNIER_MM_PER_UNIT
                        ))
                        .small()
                        .color(crate::theme::TEXT_MUTED),
                    );
                });

                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("Horizontal offset:");
                    let drag = ui
                        .add(
                            crate::widgets::decimal_drag(&mut state.calibration.offset_mm)
                                .range(-100.0..=100.0)
                                .min_decimals(2)
                                .max_decimals(3)
                                .speed(0.1)
                                .suffix(" mm"),
                        )
                        .on_hover_text(
                            "Global centering offset applied to every label. Positive (+) adds leading blank space; negative (−) trims available leading blank and pads the trailing edge as needed so ink is never clipped.",
                        );
                    if drag.changed() && state.calibration.offset_mm.abs() > 0.001 {
                        state.calibration_enabled = true;
                    }
                    if ui
                        .button("0.0 mm")
                        .on_hover_text("Reset offset to zero")
                        .clicked()
                    {
                        state.calibration.offset_mm = 0.0;
                    }
                });

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);

                // --- Vernier Scale Calibration Print card ---
                egui::Frame::NONE
                    .fill(crate::theme::CARD_BG)
                    .stroke(egui::Stroke::new(1.0, crate::theme::BORDER))
                    .corner_radius(egui::CornerRadius::same(6))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.strong("Vernier Scale Calibration Print");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        egui::RichText::new("75 mm × 2 strips")
                                            .small()
                                            .color(crate::theme::TEXT_MUTED),
                                    );
                                },
                            );
                        });
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(
                                "1. Print Top Strip, then print Bottom Strip (both print as standalone labels with identical cuts).\n2. Rotate Bottom Strip 180°, place it directly under Top Strip, and align both < ALIGN LEFT cut edges flush.\n3. Read the tick number (−10 to +10) where top & bottom lines meet straight across, and enter it in Vernier reading above.",
                            )
                            .small()
                            .color(crate::theme::TEXT_SECONDARY),
                        );
                        ui.add_space(6.0);
                        draw_vernier_diagram(ui);
                        ui.add_space(6.0);
                        ui.checkbox(
                            &mut verify_current,
                            "Verify current calibration (aligned tick should read 0)",
                        )
                        .on_hover_text(
                            "Off (default): prints with 0.0 mm offset to measure the printer's raw margin error. On: prints with your current offset applied so you can confirm tick 0 lines up.",
                        );
                        ui.add_space(6.0);
                        let can_print = state.printer_ready_for_output();
                        let disabled_tip = if !state.printer_connected {
                            "Connect and refresh your printer first."
                        } else if state.is_printer_busy() {
                            "Wait for the current printer operation to finish."
                        } else {
                            "Printer is not ready."
                        };
                        ui.horizontal(|ui| {
                            let top_btn = egui::Button::new("1. Print Top Strip");
                            if ui
                                .add_enabled(can_print, top_btn)
                                .on_hover_text(
                                    "Print the Top Vernier strip (main scale along bottom edge, 75 mm).",
                                )
                                .on_disabled_hover_text(disabled_tip)
                                .clicked()
                            {
                                action = Some(CalibrationAction::PrintVernierStrip {
                                    strip: VernierStrip::TopNormal,
                                    verify_current,
                                });
                            }
                            let bot_btn = egui::Button::new("2. Print Bottom Strip (180°)");
                            if ui
                                .add_enabled(can_print, bot_btn)
                                .on_hover_text(
                                    "Print the Bottom Vernier strip (pre-rotated 180° so flipping it puts all text upright and mates the Vernier ticks along the seam).",
                                )
                                .on_disabled_hover_text(disabled_tip)
                                .clicked()
                            {
                                action = Some(CalibrationAction::PrintVernierStrip {
                                    strip: VernierStrip::BottomRotated180,
                                    verify_current,
                                });
                            }
                        });
                    });

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);

                ui.label(
                    egui::RichText::new("Calibration profiles")
                        .strong()
                        .small()
                        .color(crate::theme::TEXT_SECONDARY),
                );
                ui.add_space(4.0);

                ui.horizontal(|ui| {
                    ui.label("Saved:");
                    egui::ComboBox::from_id_salt("cal_dialog_profile")
                        .selected_text(if state.calibration.name.is_empty() {
                            "(none)"
                        } else {
                            state.calibration.name.as_str()
                        })
                        .width(240.0)
                        .show_ui(ui, |ui| {
                            if state.calibration_profiles.is_empty() {
                                ui.weak("No saved profiles yet");
                            }
                            for profile in state.calibration_profiles.values() {
                                if ui
                                    .selectable_label(
                                        state.calibration.name == profile.name,
                                        format!(
                                            "{} ({:+.1} / {:+.2} mm)",
                                            profile.name,
                                            mm_to_vernier_units(profile.offset_mm),
                                            profile.offset_mm
                                        ),
                                    )
                                    .clicked()
                                {
                                    state.calibration = profile.clone();
                                    state.calibration_enabled = true;
                                }
                            }
                        })
                        .response
                        .on_hover_text("Select a previously saved calibration profile");
                });

                ui.horizontal(|ui| {
                    ui.label("Name: ");
                    ui.add(
                        egui::TextEdit::singleline(&mut state.calibration.name)
                            .desired_width(240.0)
                            .hint_text("e.g. PT-E560BT 24mm"),
                    )
                    .on_hover_text("Give this offset a name (such as your printer model and cut mode)");
                });

                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .button("Save profile")
                        .on_hover_text(
                            "Store this offset under the profile name above in app settings so it persists across restarts.",
                        )
                        .clicked()
                    {
                        match state.calibration.validate() {
                            Ok(()) => {
                                state.calibration_profiles.insert(
                                    state.calibration.name.clone(),
                                    state.calibration.clone(),
                                );
                                state.status_message = "Calibration profile saved".into();
                            }
                            Err(e) => state.status_message = e.to_string(),
                        }
                    }
                    if ui
                        .button("Use default")
                        .on_hover_text("Disable custom calibration and use the printer's default alignment.")
                        .clicked()
                    {
                        state.calibration_enabled = false;
                    }
                    if ui
                        .button("Load file…")
                        .on_hover_text("Import a calibration profile (.toml) from disk.")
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
                                state.status_message = "Loaded calibration profile".into();
                            }
                            Err(e) => state.status_message = e,
                        }
                    }
                    if ui
                        .button("Export profile…")
                        .on_hover_text(
                            "Save this calibration profile as a .toml file for sharing or using with the ptouch CLI.",
                        )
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
                                            state.status_message =
                                                "Calibration profile exported".into()
                                        }
                                        Err(e) => state.status_message = e.to_string(),
                                    }
                                }
                            }
                            Err(e) => state.status_message = e.to_string(),
                        }
                    }
                    let ready = crate::output_tools::preview_ready(state);
                    if ui
                        .add_enabled(ready, egui::Button::new("Export corrected image…"))
                        .on_hover_text(
                            "Export a PNG/JPEG of the active label WITH this calibration shift applied (unlike File → Export Image, which exports the unshifted design).",
                        )
                        .on_disabled_hover_text("Add content to the active label first.")
                        .clicked()
                    {
                        crate::output_tools::export_corrected(state);
                    }
                });
            });
        });

    ctx.data_mut(|d| d.insert_temp(verify_id, verify_current));
    state.calibration_open = open;
    action
}

/// Miniature diagram showing how the Top strip (normal) and Bottom strip (rotated 180°)
/// mate edge-to-edge with left cut edges aligned flush.
fn draw_vernier_diagram(ui: &mut egui::Ui) {
    let w = ui.available_width().max(340.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 64.0), egui::Sense::hover());
    let painter = ui.painter();

    let pad_l = 16.0;
    let strip_l = rect.left() + pad_l;
    let strip_r = rect.right() - 12.0;
    let mid_y = rect.center().y;
    let strip_h = 24.0;
    let top_rect = egui::Rect::from_min_max(
        egui::pos2(strip_l, mid_y - strip_h),
        egui::pos2(strip_r, mid_y - 0.5),
    );
    let bot_rect = egui::Rect::from_min_max(
        egui::pos2(strip_l, mid_y + 0.5),
        egui::pos2(strip_r, mid_y + strip_h),
    );

    let paper = egui::Color32::from_rgb(0xf2, 0xf4, 0xf8);
    let ink = egui::Color32::from_rgb(0x1e, 0x24, 0x30);
    painter.rect_filled(top_rect, 2.0, paper);
    painter.rect_filled(bot_rect, 2.0, paper);

    // Flush left-edge alignment guide.
    painter.line_segment(
        [
            egui::pos2(strip_l, top_rect.top() - 4.0),
            egui::pos2(strip_l, bot_rect.bottom() + 4.0),
        ],
        egui::Stroke::new(2.0, crate::theme::ACCENT),
    );

    // Illustrate Vernier ticks meeting at +2.
    let cx = top_rect.center().x;
    let top_step = 13.0_f32;
    let bot_step = 10.8_f32;
    let demo_shift = 2.0 * (top_step - bot_step); // aligns at k = +2
    for k in -6..=6 {
        let tx = cx + k as f32 * top_step;
        let bx = cx + demo_shift + k as f32 * bot_step;
        let is_match = k == 2;
        let col = if is_match { crate::theme::SUCCESS } else { ink };
        let stroke_w = if is_match || k == 0 { 2.0 } else { 1.0 };
        if tx > strip_l + 6.0 && tx < strip_r - 6.0 {
            painter.line_segment(
                [
                    egui::pos2(tx, top_rect.bottom() - if k == 0 { 11.0 } else { 8.0 }),
                    egui::pos2(tx, top_rect.bottom()),
                ],
                egui::Stroke::new(stroke_w, col),
            );
        }
        if bx > strip_l + 6.0 && bx < strip_r - 6.0 {
            painter.line_segment(
                [
                    egui::pos2(bx, bot_rect.top()),
                    egui::pos2(bx, bot_rect.top() + if k == 0 { 11.0 } else { 8.0 }),
                ],
                egui::Stroke::new(stroke_w, col),
            );
        }
    }

    painter.text(
        egui::pos2(strip_l + 6.0, top_rect.top() + 7.0),
        egui::Align2::LEFT_CENTER,
        "◀ TOP (normal)",
        egui::FontId::proportional(9.5),
        ink,
    );
    painter.text(
        egui::pos2(strip_l + 6.0, bot_rect.bottom() - 7.0),
        egui::Align2::LEFT_CENTER,
        "◀ BOTTOM (rotated 180°)",
        egui::FontId::proportional(9.5),
        ink,
    );
    painter.text(
        egui::pos2(cx + 2.0 * top_step, top_rect.top() + 7.0),
        egui::Align2::CENTER_CENTER,
        "match",
        egui::FontId::proportional(9.5),
        crate::theme::SUCCESS,
    );
}

/// Visual tape schematic showing how `offset_mm` shifts the printed label relative
/// to the leading cut line.
fn draw_offset_schematic(ui: &mut egui::Ui, state: &AppState) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(380.0), 96.0),
        egui::Sense::hover(),
    );
    let painter = ui.painter();

    painter.rect(
        rect,
        egui::CornerRadius::same(6),
        crate::theme::CARD_BG,
        egui::Stroke::new(1.0, crate::theme::BORDER),
        egui::StrokeKind::Inside,
    );

    let effective_offset = if state.calibration_enabled {
        state.calibration.offset_mm
    } else {
        0.0
    };

    // Tape strip inside the preview card.
    let tape_rect = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 18.0, rect.top() + 26.0),
        egui::pos2(rect.right() - 18.0, rect.bottom() - 26.0),
    );
    painter.rect(
        tape_rect,
        egui::CornerRadius::same(3),
        egui::Color32::from_rgb(0xf2, 0xf4, 0xf8),
        egui::Stroke::new(1.0, crate::theme::BORDER_STRONG),
        egui::StrokeKind::Inside,
    );

    // Leading cut line on the left.
    let cut_x = tape_rect.left() + 28.0;
    painter.line_segment(
        [
            egui::pos2(cut_x, tape_rect.top() - 7.0),
            egui::pos2(cut_x, tape_rect.bottom() + 7.0),
        ],
        egui::Stroke::new(1.5, crate::theme::WARNING),
    );
    painter.text(
        egui::pos2(cut_x, rect.top() + 11.0),
        egui::Align2::CENTER_CENTER,
        "✂ Cut",
        egui::FontId::proportional(10.5),
        crate::theme::WARNING,
    );

    // Compute shifted label ink rectangle (clamp visual shift smoothly to ±45 px).
    let base_ink_x = cut_x + 36.0;
    let px_per_mm = 3.5_f32;
    let shift_px = (effective_offset as f32 * px_per_mm).clamp(-30.0, 72.0);
    let ink_left = (base_ink_x + shift_px).clamp(cut_x + 4.0, tape_rect.right() - 78.0);
    let ink_w = 110.0_f32.min(tape_rect.right() - ink_left - 12.0).max(52.0);
    let ink_rect = egui::Rect::from_min_max(
        egui::pos2(ink_left, tape_rect.top() + 7.0),
        egui::pos2(ink_left + ink_w, tape_rect.bottom() - 7.0),
    );

    // Ghost outline of original unshifted position so the shift is crystal clear.
    if effective_offset.abs() > 0.01 {
        let orig_rect = egui::Rect::from_min_max(
            egui::pos2(base_ink_x, tape_rect.top() + 7.0),
            egui::pos2(base_ink_x + ink_w, tape_rect.bottom() - 7.0),
        );
        painter.rect_stroke(
            orig_rect,
            egui::CornerRadius::same(2),
            egui::Stroke::new(1.0, egui::Color32::from_gray(170)),
            egui::StrokeKind::Inside,
        );
        // Highlight added/trimmed gap band.
        let (band_l, band_r, band_col) = if effective_offset > 0.0 {
            (
                base_ink_x,
                ink_left,
                egui::Color32::from_rgba_unmultiplied(0x4a, 0xc2, 0x77, 70),
            )
        } else {
            (
                ink_left,
                base_ink_x,
                egui::Color32::from_rgba_unmultiplied(0xe3, 0xa8, 0x3f, 75),
            )
        };
        if band_r > band_l + 1.0 {
            painter.rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(band_l, tape_rect.top() + 2.0),
                    egui::pos2(band_r, tape_rect.bottom() - 2.0),
                ),
                0.0,
                band_col,
            );
        }
    }

    // Active shifted ink box.
    painter.rect(
        ink_rect,
        egui::CornerRadius::same(2),
        if state.calibration_enabled {
            crate::theme::ACCENT
        } else {
            egui::Color32::from_rgb(0x4a, 0x52, 0x64)
        },
        egui::Stroke::NONE,
        egui::StrokeKind::Inside,
    );
    painter.text(
        ink_rect.center(),
        egui::Align2::CENTER_CENTER,
        "LABEL INK",
        egui::FontId::monospace(11.0),
        egui::Color32::WHITE,
    );

    // Explanatory status caption along the bottom of the schematic card.
    let (caption, caption_color) = if !state.calibration_enabled {
        (
            "Calibration disabled — printer uses default alignment".to_string(),
            crate::theme::TEXT_MUTED,
        )
    } else if effective_offset > 0.005 {
        (
            format!(
                "+{:.1} Vernier (+{effective_offset:.2} mm leading space added)",
                mm_to_vernier_units(effective_offset)
            ),
            crate::theme::SUCCESS,
        )
    } else if effective_offset < -0.005 {
        (
            format!(
                "{:.1} Vernier ({effective_offset:.2} mm global centering — trims left / pads right)",
                mm_to_vernier_units(effective_offset)
            ),
            crate::theme::SUCCESS,
        )
    } else {
        (
            "0.0 Vernier (0.00 mm) — no horizontal shift applied".to_string(),
            crate::theme::TEXT_SECONDARY,
        )
    };
    painter.text(
        egui::pos2(rect.center().x, rect.bottom() - 11.0),
        egui::Align2::CENTER_CENTER,
        caption,
        egui::FontId::proportional(11.0),
        caption_color,
    );
}
