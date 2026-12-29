// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Central canvas panel for label preview display.

use ptouch_render::document::{ContentBox, ElementBounds, PositionMode, TextBox};

use crate::state::{AppState, CanvasEditTarget, CanvasTarget};

const PADDING: f32 = 24.0;
const RULER_HEIGHT: f32 = 30.0;
const RULER_WIDTH: f32 = 52.0;
const ROTATE_RADIUS: f32 = 6.0;
const HANDLE_MARGIN: f32 = 24.0;
const TRACK_HEADER_H: f32 = 28.0;
const TRACK_GAP_Y: f32 = 18.0;
const TRACK_CARD_PAD: f32 = 10.0;
const WIDTH_HANDLE_W: f32 = 12.0;
const WIDTH_CALLOUT_W: f32 = 114.0;
const ADD_BTN_H: f32 = 42.0;

#[derive(Clone, Copy)]
struct WidthHandleDrag {
    track_idx: usize,
    start_x: f32,
    start_mm: f64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MarginHandleSide {
    Left,
    Right,
}

#[derive(Clone, Copy)]
struct MarginHandleDrag {
    side: MarginHandleSide,
    start_x: f32,
    start_mm: f64,
}

#[derive(Clone)]
struct WidthInlineEdit {
    track_idx: usize,
    text: String,
    focus_requested: bool,
}

#[derive(Clone)]
struct TrackGeometry {
    idx: usize,
    name: String,
    element_count: usize,
    is_active: bool,
    is_manual: bool,
    joined: bool,
    width_mm: f32,
    card_rect: egui::Rect,
    header_rect: egui::Rect,
    tape_rect: egui::Rect,
    label_rect: egui::Rect,
    handle_rect: egui::Rect,
    pill_rect: egui::Rect,
    texture_id: Option<egui::TextureId>,
}

fn quantize_mm(value: f64, step: Option<f64>) -> f64 {
    match step {
        Some(s) if s > 0.0 && s.is_finite() => {
            let inv = 1.0 / s;
            if (inv - inv.round()).abs() < 1e-9 {
                let n = inv.round();
                (value * n).round() / n
            } else {
                ((value / s).round() * s * 1_000_000.0).round() / 1_000_000.0
            }
        }
        _ => value,
    }
}

#[derive(Clone)]
struct RotationDrag {
    last_pointer: egui::Pos2,
    accumulated: f32,
    initial: f32,
    reverse: bool,
}

#[derive(Clone)]
struct ContentDrag {
    original: ContentBox,
    corners: [egui::Pos2; 4],
}

#[derive(Clone)]
struct CanvasDrag {
    before: Option<ptouch_render::document::LabelDocument>,
    reorder: Option<ReorderDrag>,
    gap: bool,
    scroll_offset: egui::Vec2,
    element: usize,
    start: egui::Pos2,
    frame: TextBox,
    left_mm: f64,
    pixels_per_mm: f64,
    resize: bool,
    pointer_moved: bool,
    flip_h: bool,
    flip_v: bool,
    rotation: Option<RotationDrag>,
    content: Option<ContentDrag>,
    font_size: Option<f32>,
    font_styles: Vec<ptouch_render::styled_text::StyleSpan>,
}

#[derive(Clone)]
struct ReorderDrag {
    members: Vec<usize>,
    centers_mm: Vec<f64>,
    current: usize,
}

/// Render and edit at the original raster scale, independent of GPU downsampling.
pub fn show_canvas(ui: &mut egui::Ui, state: &mut AppState) {
    state.ensure_tracks_nonempty();
    state.select_canvas_target(state.selected_canvas_target());
    let drag_id = ui.id().with("object_drag");
    let width_drag_id = ui.id().with("label_width_drag");
    let margin_drag_id = ui.id().with("margin_handle_drag");
    let width_edit_id = ui.id().with("label_width_inline_edit");
    let snap_id = ui.id().with("snap_mm");
    let press_id = ui.id().with("canvas_press");
    let menu_id = ui.id().with("canvas_menu_target");
    let menu_pos_id = ui.id().with("canvas_menu_position");
    let menu_width_track_id = ui.id().with("canvas_menu_width_track");
    let previous_hover = state.canvas_hover_target;
    let previous_drag = state.canvas_drag_target;
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        let active = ui
            .ctx()
            .data_mut(|data| data.get_temp::<CanvasDrag>(drag_id));
        if let Some(active) = active
            && let Some(before) = active.before
        {
            state.restore_document(before);
            state.select_canvas_target(Some(CanvasTarget {
                element: active.element,
                edit: state.canvas_edit_target,
            }));
        }
        ui.ctx().data_mut(|data| {
            data.remove::<CanvasDrag>(drag_id);
            data.remove::<WidthHandleDrag>(width_drag_id);
            data.remove::<MarginHandleDrag>(margin_drag_id);
            data.remove::<WidthInlineEdit>(width_edit_id);
            data.remove::<CanvasPress>(press_id);
        });
        state.canvas_drag_target = None;
    }
    state.canvas_hover_target = None;
    let active_gesture = crate::selection_canvas::active(ui.ctx())
        || state.canvas_drag_target.is_some()
        || ui.ctx().data_mut(|data| {
            data.get_temp::<CanvasPress>(press_id).is_some()
                || data.get_temp::<WidthHandleDrag>(width_drag_id).is_some()
                || data.get_temp::<MarginHandleDrag>(margin_drag_id).is_some()
        });
    // Sync snap toggle with ctx temp storage so existing tests toggling snap_id keep working.
    if let Some(stored) = ui.ctx().data_mut(|data| data.get_temp::<bool>(snap_id)) {
        state.snap_enabled = stored;
    }
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!active_gesture, egui::Button::new("Fit"))
            .on_hover_text("Fit the active label cleanly inside the canvas viewport")
            .clicked()
        {
            state.zoom_fit = true;
        }
        if ui
            .add_enabled(!active_gesture, egui::Button::new("1:1"))
            .on_hover_text("Reset zoom to 100% (1 screen pixel per thermal dot)")
            .clicked()
        {
            state.zoom = 1.0;
            state.zoom_fit = false;
        }
        if ui
            .add_enabled(!active_gesture, egui::Button::new("+"))
            .on_hover_text("Zoom in (or Ctrl + Mouse Wheel)")
            .clicked()
        {
            state.zoom = (state.zoom * 1.25).min(20.0);
            state.zoom_fit = false;
        }
        if ui
            .add_enabled(!active_gesture, egui::Button::new("−"))
            .on_hover_text("Zoom out (or Ctrl + Mouse Wheel)")
            .clicked()
        {
            state.zoom = (state.zoom / 1.25).max(0.001);
            state.zoom_fit = false;
        }
        ui.label(
            egui::RichText::new(format!("{:.0}%", state.zoom * 100.0))
                .color(crate::theme::TEXT_SECONDARY),
        );
        ui.add_space(8.0);
        let active_name = state
            .tracks
            .get(state.active_track)
            .map(|t| t.name.as_str())
            .unwrap_or("Label 1");
        ui.label(
            egui::RichText::new(format!(
                "{} label{} · Active: {}",
                state.tracks.len(),
                if state.tracks.len() == 1 { "" } else { "s" },
                active_name
            ))
            .small()
            .color(crate::theme::ACCENT_HOVER),
        );
    });
    ui.horizontal_wrapped(|ui| {
        ui.add_enabled_ui(!active_gesture, |ui| {
            ui.checkbox(&mut state.snap_enabled, "Snap")
                .on_hover_text("Snap dragged objects and label widths to the grid increment");
            let inc_label = format!("{:.2} mm", state.snap_increment_mm)
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_string();
            let inc_label = if inc_label.ends_with(" mm") {
                inc_label
            } else {
                format!("{inc_label} mm")
            };
            egui::ComboBox::from_id_salt("canvas_snap_increment")
                .selected_text(inc_label)
                .width(72.0)
                .show_ui(ui, |ui| {
                    for preset in [0.1_f64, 0.25, 0.5, 1.0, 2.0, 5.0] {
                        let label = if preset == 0.25 {
                            "0.25 mm".to_string()
                        } else if preset.fract() == 0.0 {
                            format!("{:.0} mm", preset)
                        } else {
                            format!("{:.1} mm", preset)
                        };
                        if ui
                            .selectable_value(&mut state.snap_increment_mm, preset, label)
                            .clicked()
                        {
                            state.snap_enabled = true;
                        }
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label("Custom:");
                        if ui
                            .add(
                                egui::DragValue::new(&mut state.snap_increment_mm)
                                    .range(0.05..=25.0)
                                    .speed(0.05)
                                    .suffix(" mm"),
                            )
                            .changed()
                        {
                            state.snap_enabled = true;
                        }
                    });
                })
                .response
                .on_hover_text("Choose the snap grid increment (in millimeters)");
            ui.toggle_value(&mut state.positions_open, "Positions")
                .on_hover_text("Open the exact coordinates inspector table");
        });
    });
    ui.horizontal_wrapped(|ui| {
        ui.add_enabled_ui(!active_gesture, |ui| {
            // Inkscape-style X / Y millimeter position controls for the selected object.
            if state.selected_indices().len() <= 1
                && let Some(sel) = state.selected_element
                && let Some(obj) = state.elements.get(sel).and_then(|e| e.as_object())
            {
                let attached = obj.scene.as_ref().is_some_and(|s| s.anchor.is_some());
                let free = obj
                    .layout
                    .as_ref()
                    .is_some_and(|p| p.placement == ptouch_render::object_layout::Placement::Free);
                if !attached {
                    let mut x_val = obj.frame.x_mm;
                    let mut y_val = obj.frame.y_mm;
                    let old_x = x_val;
                    let old_y = y_val;
                    ui.label(egui::RichText::new("X:").small().strong());
                    let x_resp = ui
                        .add(
                            crate::widgets::decimal_drag(&mut x_val)
                                .range(0.0..=10_000.0)
                                .speed(0.1)
                                .suffix(" mm"),
                        )
                        .on_hover_text(
                            "Selected object X position in mm from left edge of printable area",
                        );
                    ui.label(egui::RichText::new("Y:").small().strong());
                    let y_resp = ui
                        .add(
                            crate::widgets::decimal_drag(&mut y_val)
                                .range(0.0..=10_000.0)
                                .speed(0.1)
                                .suffix(" mm"),
                        )
                        .on_hover_text(
                            "Selected object Y position in mm from top edge of printable area",
                        );
                    if (x_resp.changed() || y_resp.changed())
                        && let Some(before) = state.elements[sel].as_object().cloned()
                    {
                        let mut candidate = before.clone();
                        if free {
                            let resolved = state.resolved_content_box(sel).unwrap_or(ContentBox {
                                width_mm: candidate.frame.width_mm,
                                height_mm: candidate.frame.height_mm,
                                offset_x_mm: 0.0,
                                offset_y_mm: 0.0,
                            });
                            let c = candidate.content_box.get_or_insert(resolved);
                            let sx = if candidate.flip_h { -1.0 } else { 1.0 };
                            let sy = if candidate.flip_v { -1.0 } else { 1.0 };
                            c.offset_x_mm += (x_val - old_x) * sx;
                            c.offset_y_mm += (y_val - old_y) * sy;
                            if let Ok(clamped) = state.constrain_transform(sel, &before, &mut candidate) {
                                state.transform_feedback(clamped, true);
                                let _ = state.apply_object_edit(sel, candidate);
                            }
                        } else {
                            candidate.frame.x_mm = x_val;
                            candidate.frame.y_mm = y_val.min(
                                (state.printable_height_mm() - candidate.frame.height_mm).max(0.0),
                            );
                            let _ = state.apply_object_edit(sel, candidate);
                        }
                    }
                    ui.separator();
                }
            }

            // Custom Left / Right Margins toggle + Equal L/R toggle in top bar.
            if ui
                .toggle_value(&mut state.custom_margins, "Custom margins")
                .on_hover_text(
                    "Enable draggable left & right margin slider handles on the active label and enforce safe margins",
                )
                .changed()
            {
                if state.custom_margins && state.equal_margins {
                    state.margin_right_mm = state.margin_left_mm;
                }
                if state.custom_margins {
                    state.enforce_custom_margins();
                }
                state.mark_dirty();
                state.print_preview.needs_refresh = true;
            }
            if state.custom_margins {
                if ui
                    .toggle_value(&mut state.equal_margins, "Equal L/R")
                    .on_hover_text("Keep left and right margins synchronized to the same distance")
                    .changed()
                {
                    if state.equal_margins {
                        state.margin_right_mm = state.margin_left_mm;
                    }
                    state.enforce_custom_margins();
                    state.mark_dirty();
                    state.print_preview.needs_refresh = true;
                }
                ui.label(egui::RichText::new("L:").small());
                if ui
                    .add(
                        crate::widgets::decimal_drag(&mut state.margin_left_mm)
                            .range(0.0..=100.0)
                            .speed(0.2)
                            .suffix(" mm"),
                    )
                    .on_hover_text(
                        "Left margin width in millimeters (or drag the left margin handle on the label)",
                    )
                    .changed()
                {
                    if state.equal_margins {
                        state.margin_right_mm = state.margin_left_mm;
                    }
                    state.enforce_custom_margins();
                    state.mark_dirty();
                    state.print_preview.needs_refresh = true;
                }
                if !state.equal_margins {
                    ui.label(egui::RichText::new("R:").small());
                    if ui
                        .add(
                            crate::widgets::decimal_drag(&mut state.margin_right_mm)
                                .range(0.0..=100.0)
                                .speed(0.2)
                                .suffix(" mm"),
                        )
                        .on_hover_text(
                            "Right margin width in millimeters (or drag the right margin handle on the label)",
                        )
                        .changed()
                    {
                        state.enforce_custom_margins();
                        state.mark_dirty();
                        state.print_preview.needs_refresh = true;
                    }
                }
            }
        });
    });
    let snap = state.snap_enabled;
    let snap_step = state
        .snap_enabled
        .then_some(state.snap_increment_mm.clamp(0.05, 50.0));
    ui.ctx().data_mut(|data| data.insert_temp(snap_id, snap));
    ui.small(format!("{} mm tape · {:.2} mm printable · edge placement schematic",
        if state.tape_width_mm == 4 { 3.5 } else { f64::from(state.tape_width_mm) },
        state.printable_height_mm()))
        .on_hover_text("Y measures the full tape. Dark bands cannot be printed. Exact top/bottom head offsets are not known; properties use the printable area's origin.");
    let can_edit = state.is_free_layout();
    let can_drag = can_edit
        && !state.overall_flip_h
        && state.pending_file_action.is_none()
        && state.selected_indices().len() <= 1;
    if let Some(notice) = state.tape_change_notice.clone() {
        let mut dismiss = false;
        egui::Frame::NONE
            .fill(egui::Color32::from_rgba_unmultiplied(245, 158, 11, 28))
            .stroke(egui::Stroke::new(1.0, crate::theme::WARNING))
            .corner_radius(egui::CornerRadius::same(4))
            .inner_margin(egui::Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(notice)
                            .small()
                            .color(crate::theme::WARNING),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button("Dismiss")
                            .on_hover_text("Dismiss tape change notice")
                            .clicked()
                        {
                            dismiss = true;
                        }
                    });
                });
            });
        if dismiss {
            state.tape_change_notice = None;
        }
    }
    if let Some(diagnostic) = state.preview_diagnostics.first() {
        let message = if state.preview_diagnostics.len() > 1 {
            format!(
                "{diagnostic} (+{} more)",
                state.preview_diagnostics.len() - 1
            )
        } else {
            diagnostic.clone()
        };
        ui.colored_label(ui.visuals().warn_fg_color, message)
            .on_hover_text(state.preview_diagnostics.join("\n"));
    } else {
        // Reserve the diagnostic row so clipping feedback cannot move the
        // document origin under a held pointer.
        ui.label(" ");
    }
    ui.separator();

    let canvas_size = ui.available_size();
    let dpi = state.preview_render_dpi();
    let ppm = f32::from(dpi) / 25.4;
    let physical_mm = if state.tape_width_mm == 4 {
        3.5
    } else {
        f32::from(state.tape_width_mm)
    };
    let stretch_y = if state.is_high_res_180x360() { 2 } else { 1 };
    let single_printable_h = (state.tape_width_px.saturating_mul(stretch_y) as f32).max(1.0);
    let single_physical_h = (physical_mm * ppm).max(single_printable_h);
    let active_is_joined = state
        .tracks
        .get(state.active_track)
        .is_some_and(|t| t.joined_with_next && state.active_track + 1 < state.tracks.len());
    let printable_h = if active_is_joined {
        single_printable_h * 2.0
    } else {
        state
            .preview_bitmap
            .as_ref()
            .map_or(single_printable_h, |b| {
                b.height().saturating_mul(stretch_y) as f32
            })
            .max(1.0)
    };
    let physical_height = if active_is_joined {
        single_physical_h * 2.0
    } else {
        single_physical_h.max(printable_h)
    };

    let active_width_px = state
        .preview_bitmap
        .as_ref()
        .map(|b| b.width() as f32)
        .unwrap_or_else(|| {
            state
                .manual_width_mm
                .map_or(crate::tracks::EMPTY_LABEL_DISPLAY_MM, |w| w as f32)
                * ppm
        })
        .max(1.0);
    let active_original_size = egui::vec2(active_width_px, physical_height);

    // Selecting an item can widen the properties panel before drag detection.
    // Keep the press geometry stable until release, including that first frame.
    if state.zoom_fit
        && !crate::selection_canvas::active(ui.ctx())
        && !ui.ctx().data_mut(|data| {
            data.get_temp::<CanvasPress>(press_id).is_some()
                || data.get_temp::<WidthHandleDrag>(width_drag_id).is_some()
        })
    {
        state.zoom = fit_zoom(active_original_size, canvas_size);
    }

    let (canvas_rect, _) = ui.allocate_exact_size(canvas_size, egui::Sense::hover());
    ui.painter()
        .rect_filled(canvas_rect, 0.0, crate::theme::CANVAS_BG);
    let viewport_rect = egui::Rect::from_min_max(
        canvas_rect.min + egui::vec2(RULER_WIDTH, RULER_HEIGHT),
        canvas_rect.max,
    );
    let mut canvas_ui = ui.new_child(
        egui::UiBuilder::new()
            .id(ui.id().with("canvas_scroll"))
            .max_rect(viewport_rect),
    );
    let scroll_id = canvas_ui.make_persistent_id(("label_canvas", state.file_view_generation));
    let previous_offset = egui::scroll_area::State::load(ui.ctx(), scroll_id)
        .unwrap_or_default()
        .offset;
    let mut requested_offset = None;
    let zoom_delta = ui.input(|input| input.zoom_delta());
    let pointer = ui.input(|input| input.pointer.hover_pos());
    let inside = pointer.is_some_and(|pointer| {
        viewport_rect.contains(pointer) && ui.ctx().layer_id_at(pointer) == Some(ui.layer_id())
    });
    let accept_zoom = crate::canvas_zoom::accepts_input(
        ui.ctx(),
        ui.id().with("zoom_guard"),
        active_gesture
            || ui.input(|input| input.pointer.any_down() || input.pointer.primary_pressed()),
        inside,
    );
    // Compute per-track pixel sizes before laying out the vertical Audacity stack.
    let track_count = state.tracks.len();
    let visible_tracks: Vec<usize> = (0..track_count)
        .filter(|&idx| !state.is_track_absorbed_by_prev(idx))
        .collect();
    let track_display_sizes: Vec<(usize, f32, f32, bool)> = visible_tracks
        .iter()
        .map(|&idx| {
            let joined = state.tracks[idx].joined_with_next && idx + 1 < track_count;
            let w_px = if idx == state.active_track {
                active_width_px
            } else {
                state.tracks[idx]
                    .preview_bitmap
                    .as_ref()
                    .map(|b| b.width() as f32)
                    .unwrap_or_else(|| state.tracks[idx].display_width_mm(dpi) * ppm)
                    .max(1.0)
            };
            let h_px = if joined {
                single_physical_h * 2.0
            } else {
                single_physical_h
            };
            (idx, w_px * state.zoom, h_px * state.zoom, joined)
        })
        .collect();
    let mut active_y_offset = PADDING + TRACK_HEADER_H + 6.0;
    let mut total_stack_h = PADDING;
    for &(idx, _, h_disp, _) in &track_display_sizes {
        if idx == state.active_track {
            active_y_offset = total_stack_h + TRACK_HEADER_H + 6.0;
        }
        total_stack_h += TRACK_HEADER_H + 6.0 + h_disp + TRACK_CARD_PAD + 4.0 + TRACK_GAP_Y;
    }
    total_stack_h += ADD_BTN_H + PADDING * 2.0;

    if accept_zoom
        && zoom_delta.is_finite()
        && zoom_delta > 0.0
        && zoom_delta != 1.0
        && let Some(pointer) = pointer
    {
        let old_zoom = state.zoom;
        let new_zoom = (old_zoom * zoom_delta).clamp(0.001, 20.0);
        requested_offset = Some(crate::canvas_zoom::anchored_offset(
            previous_offset,
            pointer - viewport_rect.min - egui::vec2(PADDING, active_y_offset),
            old_zoom,
            new_zoom,
        ));
        state.zoom = new_zoom;
        state.zoom_fit = false;
        ui.ctx().request_repaint();
    }

    if !active_gesture
        && let Some(index) = crate::editor_navigation::take_canvas_reveal(ui.ctx())
        && let Some(bound) = state
            .preview_bounds
            .iter()
            .find(|bound| bound.element_index == index)
    {
        let margin = (physical_height - printable_h) * state.zoom / 2.0;
        let selected = egui::Rect::from_min_size(
            egui::pos2(
                PADDING + bound.x as f32 * state.zoom,
                active_y_offset + margin + bound.y as f32 * state.zoom,
            ),
            egui::vec2(bound.width as f32, bound.height as f32) * state.zoom,
        );
        if requested_offset.is_none() {
            requested_offset =
                crate::canvas_zoom::reveal_offset(previous_offset, viewport_rect.size(), selected);
        }
    }

    let max_display_w = track_display_sizes
        .iter()
        .map(|(_, w, _, _)| *w)
        .fold(280.0_f32, f32::max);
    let viewport_size = canvas_size - egui::vec2(RULER_WIDTH, RULER_HEIGHT);
    let content_w =
        (max_display_w + PADDING * 2.0 + HANDLE_MARGIN + WIDTH_HANDLE_W + WIDTH_CALLOUT_W)
            .max(viewport_size.x - 12.0);
    let content_size = egui::vec2(content_w, total_stack_h.max(viewport_size.y - 12.0));

    let mut ruler_label = None;
    let mut pending_activate: Option<usize> = None;
    let mut pending_duplicate: Option<usize> = None;
    let mut pending_auto_width: Option<usize> = None;
    let mut pending_delete_prompt: Option<usize> = None;
    let mut pending_toggle_join: Option<usize> = None;
    let mut pending_add_track = false;
    let mut pending_cross_track_drop: Option<(usize, usize, usize, f64, f64)> = None;

    let scroll = crate::canvas_zoom::scroll_area(requested_offset)
        .id_salt(("label_canvas", state.file_view_generation))
        .auto_shrink([false, false])
        .scroll_source(egui::scroll_area::ScrollSource {
            drag: egui::scroll_area::DragScroll::Never,
            ..Default::default()
        })
        .show(&mut canvas_ui, |ui| {
            let (rect, response) =
                ui.allocate_exact_size(content_size, egui::Sense::click_and_drag());
            let painter = ui.painter().clone();
            let painter = &painter;
            painter.rect_filled(rect, 0.0, crate::theme::CANVAS_BG);

            // Build geometry for every visible track in the Audacity-style vertical stack.
            let mut track_geoms: Vec<TrackGeometry> = Vec::with_capacity(track_display_sizes.len());
            let mut y_cursor = rect.min.y + PADDING;
            for &(idx, w_disp, h_disp, joined) in &track_display_sizes {
                let track_printable_h = if joined {
                    single_printable_h * 2.0
                } else {
                    single_printable_h
                };
                let track_physical_h = if joined {
                    single_physical_h * 2.0
                } else {
                    single_physical_h
                };
                let margin = (track_physical_h - track_printable_h) * state.zoom / 2.0;
                let is_active = idx == state.active_track;
                let (name, element_count, is_manual, width_mm, texture_id) = if is_active {
                    let w_mm = state
                        .manual_width_mm
                        .map(|w| w as f32)
                        .or_else(|| state.preview_bitmap.as_ref().map(|b| b.width() as f32 / ppm))
                        .unwrap_or(crate::tracks::EMPTY_LABEL_DISPLAY_MM);
                    let display_name = if joined && idx + 1 < track_count {
                        format!(
                            "{} + {} (2× Height)",
                            state.tracks[idx].name,
                            state.tracks[idx + 1].name
                        )
                    } else {
                        state.tracks[idx].name.clone()
                    };
                    (
                        display_name,
                        state.elements.len(),
                        state.manual_width_mm.is_some(),
                        w_mm,
                        state.preview_texture.as_ref().map(|t| t.id()),
                    )
                } else {
                    let t = &state.tracks[idx];
                    let display_name = if joined && idx + 1 < track_count {
                        format!("{} + {} (2× Height)", t.name, state.tracks[idx + 1].name)
                    } else {
                        t.name.clone()
                    };
                    (
                        display_name,
                        t.elements.len(),
                        t.manual_width_mm.is_some(),
                        t.display_width_mm(dpi),
                        t.preview_texture.as_ref().map(|tex| tex.id()),
                    )
                };

                let tape_rect = egui::Rect::from_min_size(
                    egui::pos2(rect.min.x + PADDING, y_cursor + TRACK_HEADER_H + 6.0),
                    egui::vec2(w_disp, h_disp),
                );
                let label_rect = egui::Rect::from_min_size(
                    tape_rect.min + egui::vec2(0.0, margin),
                    egui::vec2(w_disp, track_printable_h * state.zoom),
                );
                let handle_rect = egui::Rect::from_min_size(
                    egui::pos2(label_rect.right() + 5.0, tape_rect.top()),
                    egui::vec2(WIDTH_HANDLE_W, tape_rect.height()),
                );
                let callout_rect = egui::Rect::from_min_size(
                    egui::pos2(handle_rect.right() + 6.0, tape_rect.top()),
                    egui::vec2(WIDTH_CALLOUT_W, tape_rect.height()),
                );
                let pill_rect = egui::Rect::from_center_size(
                    egui::pos2(callout_rect.left() + 50.0, label_rect.center().y),
                    egui::vec2(96.0, 34.0),
                );
                let header_w = (callout_rect.right() - (rect.min.x + PADDING)).max(390.0);
                let header_rect = egui::Rect::from_min_size(
                    egui::pos2(rect.min.x + PADDING, y_cursor),
                    egui::vec2(header_w, TRACK_HEADER_H),
                );
                let card_rect = egui::Rect::from_min_max(
                    egui::pos2(rect.min.x + PADDING - TRACK_CARD_PAD, y_cursor - 4.0),
                    egui::pos2(
                        header_rect.right().max(callout_rect.right()) + TRACK_CARD_PAD,
                        tape_rect.bottom() + TRACK_CARD_PAD,
                    ),
                );
                track_geoms.push(TrackGeometry {
                    idx,
                    name,
                    element_count,
                    is_active,
                    is_manual,
                    joined,
                    width_mm,
                    card_rect,
                    header_rect,
                    tape_rect,
                    label_rect,
                    handle_rect,
                    pill_rect,
                    texture_id,
                });
                y_cursor = card_rect.bottom() + TRACK_GAP_Y;
            }

            // Record hovered canvas pointer position in mm for Ctrl+V paste-at-cursor.
            if let Some(pos) = ui.input(|i| i.pointer.hover_pos()) {
                if let Some(tg) = track_geoms.iter().find(|tg| tg.label_rect.contains(pos)) {
                    let px_per_mm = f64::from(ppm) * f64::from(state.zoom);
                    if px_per_mm > 0.001 {
                        let margin_l = if tg.is_active {
                            state.effective_margins_mm().0
                        } else {
                            state.tracks[tg.idx].effective_margins_mm().0
                        };
                        let x_mm = (f64::from(pos.x - tg.label_rect.left()) / px_per_mm - margin_l)
                            .max(0.0);
                        let y_mm = (f64::from(pos.y - tg.label_rect.top()) / px_per_mm).max(0.0);
                        state.last_canvas_pointer_mm = Some((tg.idx, x_mm, y_mm));
                    }
                } else {
                    state.last_canvas_pointer_mm = None;
                }
            }

            // Detect cross-track hover if an object move drag is currently active.
            let live_drag = ui
                .ctx()
                .data_mut(|data| data.get_temp::<CanvasDrag>(drag_id));
            let is_cross_track_eligible = live_drag.as_ref().is_some_and(|d| {
                d.pointer_moved
                    && !d.resize
                    && d.rotation.is_none()
                    && !d.gap
                    && d.reorder.is_none()
            });
            let hover_pointer = ui.input(|i| i.pointer.interact_pos().or(i.pointer.hover_pos()));
            let cross_drop_target: Option<usize> = if is_cross_track_eligible {
                hover_pointer.and_then(|pos| {
                    track_geoms
                        .iter()
                        .find(|tg| !tg.is_active && tg.card_rect.contains(pos))
                        .map(|tg| tg.idx)
                })
            } else {
                None
            };

            // Paint every track card, tape strip, right-edge width handle, and measurement callout.
            let active_width_drag = ui
                .ctx()
                .data_mut(|data| data.get_temp::<WidthHandleDrag>(width_drag_id));
            for tg in &track_geoms {
                let is_drop_target = cross_drop_target == Some(tg.idx);
                let (card_fill, card_stroke) = if is_drop_target {
                    (
                        egui::Color32::from_rgb(0x23, 0x33, 0x2b),
                        egui::Stroke::new(2.0, crate::theme::SUCCESS),
                    )
                } else if tg.is_active {
                    (
                        crate::theme::CARD_BG,
                        egui::Stroke::new(2.0, crate::theme::ACCENT),
                    )
                } else {
                    (
                        crate::theme::PANEL_BG,
                        egui::Stroke::new(1.0, crate::theme::BORDER),
                    )
                };
                painter.rect(
                    tg.card_rect,
                    egui::CornerRadius::same(7),
                    card_fill,
                    card_stroke,
                    egui::StrokeKind::Inside,
                );

                // Tape background + printable white label surface.
                painter.rect_filled(tg.tape_rect, 0.0, crate::theme::TAPE_MARGIN_BG);
                let paper_fill = if tg.is_active {
                    egui::Color32::WHITE
                } else {
                    egui::Color32::from_rgb(245, 246, 249)
                };
                painter.rect_filled(tg.label_rect, 0.0, paper_fill);
                if let Some(tex_id) = tg.texture_id {
                    painter.image(
                        tex_id,
                        tg.label_rect,
                        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE,
                    );
                } else if !(tg.is_active && tg.element_count > 0) {
                    let hint = if tg.label_rect.width() < 190.0 {
                        "Empty label"
                    } else if tg.is_active {
                        "Empty label — add objects or drag right edge"
                    } else {
                        "Click to activate or drop objects here"
                    };
                    painter.with_clip_rect(tg.label_rect).text(
                        tg.label_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        hint,
                        egui::FontId::proportional(11.5),
                        egui::Color32::from_gray(130),
                    );
                }
                if tg.joined {
                    // Show the physical unprintable edge-margin overlap zone (±(tape - printable)/2,
                    // ~3.0 mm on 24 mm tape) that overlaps over adjacent ink on clear tape or must
                    // be trimmed away on opaque tape for seamless 2x text alignment.
                    let mid_y = tg.label_rect.center().y;
                    let edge_margin_disp =
                        ((single_physical_h - single_printable_h) * 0.5).max(0.0) * state.zoom;
                    let edge_margin_mm = ((physical_mm - single_printable_h / ppm) * 0.5).max(0.0);
                    if edge_margin_disp > 1.0 {
                        let overlap_rect = egui::Rect::from_min_max(
                            egui::pos2(
                                tg.label_rect.left(),
                                (mid_y - edge_margin_disp).max(tg.label_rect.top()),
                            ),
                            egui::pos2(
                                tg.label_rect.right(),
                                (mid_y + edge_margin_disp).min(tg.label_rect.bottom()),
                            ),
                        );
                        painter.rect_filled(
                            overlap_rect,
                            0.0,
                            egui::Color32::from_rgba_unmultiplied(110, 118, 130, 56),
                        );
                        let edge_stroke = egui::Stroke::new(
                            1.0,
                            egui::Color32::from_rgba_unmultiplied(110, 118, 130, 135),
                        );
                        painter.line_segment(
                            [overlap_rect.left_top(), overlap_rect.right_top()],
                            edge_stroke,
                        );
                        painter.line_segment(
                            [overlap_rect.left_bottom(), overlap_rect.right_bottom()],
                            edge_stroke,
                        );
                    }
                    // Subtle horizontal dashed trim & join seam between top and bottom strips.
                    let seam_col = egui::Color32::from_rgba_unmultiplied(0xe3, 0xa8, 0x3f, 220);
                    let mut x = tg.label_rect.left();
                    while x < tg.label_rect.right() {
                        let x2 = (x + 6.0).min(tg.label_rect.right());
                        painter.line_segment(
                            [egui::pos2(x, mid_y), egui::pos2(x2, mid_y)],
                            egui::Stroke::new(1.2, seam_col),
                        );
                        x += 10.0;
                    }
                    let seam_label = if edge_margin_mm >= 0.5 {
                        format!("✂ Join seam · ±{edge_margin_mm:.1} mm tape overlap")
                    } else {
                        "✂ Join seam (prints as Top + Bottom strips)".to_string()
                    };
                    painter.with_clip_rect(tg.label_rect).text(
                        egui::pos2(tg.label_rect.left() + 6.0, mid_y - 2.0),
                        egui::Align2::LEFT_BOTTOM,
                        seam_label,
                        egui::FontId::proportional(9.5),
                        seam_col,
                    );
                }
                if tg.is_active && state.custom_margins {
                    let (ml, mr) = state.effective_margins_mm();
                    let px_per_mm = ppm * state.zoom;
                    let left_w = ((ml as f32) * px_per_mm).clamp(0.0, tg.label_rect.width() * 0.48);
                    let right_w =
                        ((mr as f32) * px_per_mm).clamp(0.0, tg.label_rect.width() * 0.48);
                    let shade = egui::Color32::from_rgba_unmultiplied(0x4f, 0x8c, 0xff, 34);
                    let guide = egui::Color32::from_rgba_unmultiplied(0x4f, 0x8c, 0xff, 200);
                    if left_w > 0.5 {
                        let r = egui::Rect::from_min_max(
                            tg.label_rect.min,
                            egui::pos2(tg.label_rect.left() + left_w, tg.label_rect.bottom()),
                        );
                        painter.rect_filled(r, 0.0, shade);
                    }
                    if right_w > 0.5 {
                        let r = egui::Rect::from_min_max(
                            egui::pos2(tg.label_rect.right() - right_w, tg.label_rect.top()),
                            tg.label_rect.max,
                        );
                        painter.rect_filled(r, 0.0, shade);
                    }
                    let lx = tg.label_rect.left() + left_w;
                    let rx = tg.label_rect.right() - right_w;
                    for gx in [lx, rx] {
                        let mut y = tg.tape_rect.top();
                        while y < tg.tape_rect.bottom() {
                            let y2 = (y + 4.0).min(tg.tape_rect.bottom());
                            painter.line_segment(
                                [egui::pos2(gx, y), egui::pos2(gx, y2)],
                                egui::Stroke::new(1.3, guide),
                            );
                            y += 7.0;
                        }
                        // Draggable triangular slider handle at top edge of tape strip.
                        let handle_poly = vec![
                            egui::pos2(gx - 6.0, tg.tape_rect.top() - 7.0),
                            egui::pos2(gx + 6.0, tg.tape_rect.top() - 7.0),
                            egui::pos2(gx, tg.tape_rect.top() + 3.0),
                        ];
                        painter.add(egui::Shape::convex_polygon(
                            handle_poly,
                            crate::theme::ACCENT,
                            egui::Stroke::new(1.0, egui::Color32::WHITE),
                        ));
                    }
                }
                painter.rect_stroke(
                    tg.label_rect,
                    0.0,
                    egui::Stroke::new(
                        1.0,
                        if tg.is_active {
                            egui::Color32::from_gray(128)
                        } else {
                            crate::theme::BORDER_STRONG
                        },
                    ),
                    egui::StrokeKind::Outside,
                );

                // Right-edge manual width grab handle.
                let handle_dragging =
                    active_width_drag.is_some_and(|wd| wd.track_idx == tg.idx);
                let handle_hovered = hover_pointer.is_some_and(|p| tg.handle_rect.contains(p));
                let handle_fill = if handle_dragging || handle_hovered {
                    crate::theme::ACCENT
                } else if tg.is_manual {
                    crate::theme::ACCENT_SUBTLE
                } else {
                    crate::theme::SURFACE_HOVER
                };
                painter.rect(
                    tg.handle_rect,
                    egui::CornerRadius {
                        nw: 0,
                        sw: 0,
                        ne: 4,
                        se: 4,
                    },
                    handle_fill,
                    egui::Stroke::new(
                        1.0,
                        if handle_dragging || handle_hovered {
                            crate::theme::ACCENT_HOVER
                        } else {
                            crate::theme::BORDER_STRONG
                        },
                    ),
                    egui::StrokeKind::Inside,
                );
                // Three vertical grip dots centered on the grab handle.
                let hc = tg.handle_rect.center();
                let dot_col = if handle_dragging || handle_hovered {
                    egui::Color32::WHITE
                } else {
                    crate::theme::TEXT_SECONDARY
                };
                for dy in [-6.0_f32, 0.0, 6.0] {
                    painter.circle_filled(egui::pos2(hc.x, hc.y + dy), 1.4, dot_col);
                }
                if handle_hovered || handle_dragging {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }

                // Label width measurement indicator off the right edge (click to type exact mm!).
                let pill_rect = tg.pill_rect;
                let pill_hovered = hover_pointer.is_some_and(|p| pill_rect.contains(p));
                let editing_this_pill = ui
                    .ctx()
                    .data(|d| d.get_temp::<WidthInlineEdit>(width_edit_id))
                    .filter(|e| e.track_idx == tg.idx);
                painter.rect(
                    pill_rect,
                    egui::CornerRadius::same(5),
                    if pill_hovered {
                        crate::theme::FIELD_BG_HOVER
                    } else {
                        crate::theme::SURFACE
                    },
                    egui::Stroke::new(
                        if pill_hovered || editing_this_pill.is_some() {
                            1.5
                        } else {
                            1.0
                        },
                        if tg.is_manual || pill_hovered || editing_this_pill.is_some() {
                            crate::theme::ACCENT
                        } else {
                            crate::theme::BORDER
                        },
                    ),
                    egui::StrokeKind::Inside,
                );
                if let Some(mut edit) = editing_this_pill {
                    let mut pill_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .id(ui.id().with(("width_pill_edit", tg.idx)))
                            .max_rect(pill_rect.shrink(3.0)),
                    );
                    let te_id = pill_ui.id().with("input");
                    let te_resp = pill_ui.add(
                        egui::TextEdit::singleline(&mut edit.text)
                            .id(te_id)
                            .desired_width(pill_rect.width() - 8.0)
                            .font(egui::FontId::monospace(11.5)),
                    );
                    if edit.focus_requested {
                        te_resp.request_focus();
                        edit.focus_requested = false;
                    }
                    let enter = pill_ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let esc = pill_ui.input(|i| i.key_pressed(egui::Key::Escape));
                    if esc {
                        ui.ctx().data_mut(|d| d.remove::<WidthInlineEdit>(width_edit_id));
                    } else if enter || te_resp.lost_focus() {
                        if let Some(val) = crate::widgets::parse_decimal(&edit.text)
                            && val.is_finite()
                            && val >= crate::tracks::MIN_MANUAL_WIDTH_MM
                        {
                            state.set_track_manual_width(tg.idx, Some(val));
                        }
                        ui.ctx().data_mut(|d| d.remove::<WidthInlineEdit>(width_edit_id));
                    } else {
                        ui.ctx().data_mut(|d| d.insert_temp(width_edit_id, edit));
                    }
                } else {
                    painter.text(
                        egui::pos2(pill_rect.center().x, pill_rect.top() + 10.5),
                        egui::Align2::CENTER_CENTER,
                        format!("↔ {:.1} mm", tg.width_mm),
                        egui::FontId::monospace(11.5),
                        crate::theme::TEXT_PRIMARY,
                    );
                    painter.text(
                        egui::pos2(pill_rect.center().x, pill_rect.bottom() - 9.0),
                        egui::Align2::CENTER_CENTER,
                        if tg.is_manual {
                            "Manual (click)"
                        } else {
                            "Auto (click)"
                        },
                        egui::FontId::proportional(9.2),
                        if tg.is_manual {
                            crate::theme::ACCENT_HOVER
                        } else {
                            crate::theme::TEXT_MUTED
                        },
                    );
                    if pill_hovered {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
                    }
                }

                // Drop target overlay banner when dragging an object from another label.
                if is_drop_target {
                    let banner = egui::Rect::from_center_size(
                        tg.label_rect.center(),
                        egui::vec2(210.0, 26.0),
                    );
                    painter.rect(
                        banner,
                        egui::CornerRadius::same(13),
                        crate::theme::SUCCESS,
                        egui::Stroke::NONE,
                        egui::StrokeKind::Inside,
                    );
                    painter.text(
                        banner.center(),
                        egui::Align2::CENTER_CENTER,
                        format!("Drop to move into {}", tg.name),
                        egui::FontId::proportional(12.0),
                        egui::Color32::from_rgb(0x10, 0x1a, 0x14),
                    );
                }

                // Interactive Track Header Bar (Audacity-style track controls).
                let mut hdr_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .id(ui.id().with(("track_hdr", tg.idx)))
                        .max_rect(tg.header_rect),
                );
                hdr_ui.horizontal(|ui| {
                    let dot_color = if tg.is_active {
                        crate::theme::ACCENT
                    } else {
                        crate::theme::TEXT_MUTED
                    };
                    let (dot_rect, _) =
                        ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot_rect.center(), 3.5, dot_color);
                    let name_text = if tg.is_active {
                        egui::RichText::new(&tg.name).strong().color(crate::theme::TEXT_PRIMARY)
                    } else {
                        egui::RichText::new(&tg.name).color(crate::theme::TEXT_SECONDARY)
                    };
                    let name_button=ui
                        .add(egui::Button::new(name_text).frame(false).truncate())
                        .on_hover_text(format!("{} · click to edit, right-click to rename", tg.name));
                    name_button.context_menu(|ui|{
                        ui.label("Label name");
                        if ui.text_edit_singleline(&mut state.tracks[tg.idx].name).changed(){state.mark_dirty();}
                    });
                    if name_button.clicked()
                    {
                        pending_activate = Some(tg.idx);
                    }
                    if tg.is_active {
                        egui::Frame::NONE
                            .fill(crate::theme::ACCENT_SUBTLE)
                            .corner_radius(egui::CornerRadius::same(4))
                            .inner_margin(egui::Margin::symmetric(5, 1))
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new("ACTIVE")
                                        .size(10.0)
                                        .strong()
                                        .color(crate::theme::ACCENT_HOVER),
                                );
                            });
                    }
                    ui.label(
                        egui::RichText::new(if tg.element_count == 0 {
                            "Empty".to_string()
                        } else if tg.element_count == 1 {
                            "1 object".to_string()
                        } else {
                            format!("{} objects", tg.element_count)
                        })
                        .small()
                        .color(crate::theme::TEXT_MUTED),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let del_tip = if track_count > 1 {
                            "Delete this label (asks for confirmation)"
                        } else {
                            "Clear all objects from this label (asks for confirmation)"
                        };
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new("×").strong().color(crate::theme::DANGER),
                                )
                                .min_size(egui::vec2(22.0, 20.0)),
                            )
                            .on_hover_text(del_tip)
                            .clicked()
                        {
                            pending_delete_prompt = Some(tg.idx);
                        }
                        if ui
                            .add(
                                egui::Button::new(egui::RichText::new("Duplicate").small())
                                    .min_size(egui::vec2(0.0, 20.0)),
                            )
                            .on_hover_text("Duplicate this label directly below")
                            .clicked()
                        {
                            pending_duplicate = Some(tg.idx);
                        }
                        if tg.is_manual
                            && ui
                                .add(
                                    egui::Button::new(egui::RichText::new("Reset Auto").small())
                                        .min_size(egui::vec2(0.0, 20.0)),
                                )
                                .on_hover_text(
                                    "Switch this label back to automatic width based on its contents",
                                )
                                .clicked()
                        {
                            pending_auto_width = Some(tg.idx);
                        }
                        if tg.joined {
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("✂ Split 2×")
                                            .small()
                                            .color(crate::theme::WARNING),
                                    )
                                    .min_size(egui::vec2(0.0, 20.0)),
                                )
                                .on_hover_text(
                                    "Split this double-height label back into two separate single-tape labels",
                                )
                                .clicked()
                            {
                                pending_toggle_join = Some(tg.idx);
                            }
                        } else if tg.idx + 1 < track_count
                            && !state.tracks[tg.idx + 1].joined_with_next
                            && ui
                                .add(
                                    egui::Button::new(egui::RichText::new("⛓ Join 2×").small())
                                        .min_size(egui::vec2(0.0, 20.0)),
                                )
                                .on_hover_text(
                                    "Snap this label and the label below into one double-height label (prints as Top + Bottom strips to trim & align)",
                                )
                                .clicked()
                        {
                            pending_toggle_join = Some(tg.idx);
                        }
                    });
                });
            }

            // Big `[ + Add Label ]` button always directly below the last label!
            let add_w = (max_display_w + WIDTH_HANDLE_W + WIDTH_CALLOUT_W + 6.0).clamp(220.0, 320.0);
            let add_btn_rect = egui::Rect::from_min_size(
                egui::pos2(rect.min.x + PADDING - TRACK_CARD_PAD, y_cursor),
                egui::vec2(add_w + TRACK_CARD_PAD * 2.0, ADD_BTN_H),
            );
            let mut add_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id(ui.id().with("add_label_track_btn"))
                    .max_rect(add_btn_rect),
            );
            let add_btn = egui::Button::new(
                egui::RichText::new("+  Add Label")
                    .size(14.0)
                    .strong()
                    .color(crate::theme::ACCENT_HOVER),
            )
            .fill(crate::theme::SURFACE)
            .stroke(egui::Stroke::new(1.5, crate::theme::ACCENT_SUBTLE))
            .corner_radius(egui::CornerRadius::same(7))
            .min_size(add_btn_rect.size());
            if add_ui
                .add(add_btn)
                .on_hover_text(
                    "Add a new label directly below to design and print multiple labels together",
                )
                .clicked()
            {
                pending_add_track = true;
            }

            // Active track geometry drives rulers and full interactive object editing.
            let active_tg = track_geoms
                .iter()
                .find(|tg| tg.is_active)
                .unwrap_or(&track_geoms[0]);
            let tape_rect = active_tg.tape_rect;
            let label_rect = active_tg.label_rect;
            ruler_label = Some((tape_rect, label_rect));

            // Raw primary press detection (for width handles, margin handles, width pill, track activation, and object editing).
            let raw_press = ui.input(|i| {
                if i.key_pressed(egui::Key::Escape) {
                    return None;
                }
                i.events.iter().find_map(|e| match e {
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        ..
                    } => Some(*pos),
                    _ => None,
                })
            });
            let valid_press_all = raw_press.filter(|start| {
                response.rect.contains(*start)
                    && painter.clip_rect().contains(*start)
                    && ui.ctx().layer_id_at(*start) == Some(ui.layer_id())
            });

            // 0) Check if the user grabbed one of the two draggable Custom Margin handles!
            let mut consumed_by_width_handle = false;
            if state.custom_margins {
                let (ml, mr) = state.effective_margins_mm();
                let px_per_mm = ppm * state.zoom;
                let lx = label_rect.left()
                    + ((ml as f32) * px_per_mm).clamp(0.0, label_rect.width() * 0.48);
                let rx = label_rect.right()
                    - ((mr as f32) * px_per_mm).clamp(0.0, label_rect.width() * 0.48);
                let left_hit = egui::Rect::from_center_size(
                    egui::pos2(lx, tape_rect.top() - 2.0),
                    egui::vec2(16.0, 18.0),
                );
                let right_hit = egui::Rect::from_center_size(
                    egui::pos2(rx, tape_rect.top() - 2.0),
                    egui::vec2(16.0, 18.0),
                );
                if hover_pointer.is_some_and(|p| left_hit.contains(p) || right_hit.contains(p)) {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
                if let Some(start) = valid_press_all {
                    if left_hit.contains(start) {
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(
                                margin_drag_id,
                                MarginHandleDrag {
                                    side: MarginHandleSide::Left,
                                    start_x: start.x,
                                    start_mm: state.margin_left_mm,
                                },
                            );
                        });
                        consumed_by_width_handle = true;
                    } else if right_hit.contains(start) {
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(
                                margin_drag_id,
                                MarginHandleDrag {
                                    side: MarginHandleSide::Right,
                                    start_x: start.x,
                                    start_mm: if state.equal_margins {
                                        state.margin_left_mm
                                    } else {
                                        state.margin_right_mm
                                    },
                                },
                            );
                        });
                        consumed_by_width_handle = true;
                    }
                }
                if let Some(md) = ui.ctx().data(|d| d.get_temp::<MarginHandleDrag>(margin_drag_id)) {
                    consumed_by_width_handle = true;
                    if ui.input(|i| i.pointer.primary_down()) {
                        if let Some(pos) =
                            ui.input(|i| i.pointer.interact_pos().or(i.pointer.hover_pos()))
                        {
                            let pixels_per_mm = f64::from(ppm) * f64::from(state.zoom);
                            let delta_mm =
                                f64::from(pos.x - md.start_x) / pixels_per_mm.max(0.001);
                            let raw_mm = match md.side {
                                MarginHandleSide::Left => (md.start_mm + delta_mm).clamp(0.0, 100.0),
                                MarginHandleSide::Right => (md.start_mm - delta_mm).clamp(0.0, 100.0),
                            };
                            let snapped = quantize_mm(raw_mm, snap_step).clamp(0.0, 100.0);
                            match md.side {
                                MarginHandleSide::Left => {
                                    state.margin_left_mm = snapped;
                                    if state.equal_margins {
                                        state.margin_right_mm = snapped;
                                    }
                                }
                                MarginHandleSide::Right => {
                                    if state.equal_margins {
                                        state.margin_left_mm = snapped;
                                        state.margin_right_mm = snapped;
                                    } else {
                                        state.margin_right_mm = snapped;
                                    }
                                }
                            }
                            state.enforce_custom_margins();
                            state.mark_dirty();
                            state.print_preview.needs_refresh = true;
                            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                        }
                    } else {
                        ui.ctx().data_mut(|d| d.remove::<MarginHandleDrag>(margin_drag_id));
                    }
                }
            }

            // 0.5) Clicking any track's measurement pill opens inline width editing!
            if !consumed_by_width_handle
                && let Some(start) = valid_press_all
                && let Some(tg) = track_geoms.iter().find(|tg| tg.pill_rect.contains(start))
            {
                ui.ctx().data_mut(|d| {
                    d.insert_temp(
                        width_edit_id,
                        WidthInlineEdit {
                            track_idx: tg.idx,
                            text: format!("{:.1}", tg.width_mm),
                            focus_requested: true,
                        },
                    );
                });
                consumed_by_width_handle = true;
            }

            // 1) Check if the user grabbed any track's right-edge width handle!
            if !consumed_by_width_handle
                && let Some(start) = valid_press_all
                && let Some(tg) = track_geoms.iter().find(|tg| tg.handle_rect.contains(start))
            {
                ui.ctx().data_mut(|data| {
                    data.insert_temp(
                        width_drag_id,
                        WidthHandleDrag {
                            track_idx: tg.idx,
                            start_x: start.x,
                            start_mm: f64::from(tg.width_mm),
                        },
                    );
                });
                state.zoom_fit = false;
                if !tg.is_active {
                    pending_activate = Some(tg.idx);
                }
                consumed_by_width_handle = true;
            }
            if let Some(wd) = ui
                .ctx()
                .data_mut(|data| data.get_temp::<WidthHandleDrag>(width_drag_id))
            {
                consumed_by_width_handle = true;
                if ui.input(|i| i.pointer.primary_down()) {
                    if let Some(pos) = ui.input(|i| i.pointer.interact_pos().or(i.pointer.hover_pos()))
                    {
                        let pixels_per_mm = f64::from(ppm) * f64::from(state.zoom);
                        let delta_mm = f64::from(pos.x - wd.start_x) / pixels_per_mm.max(0.001);
                        let raw_mm = (wd.start_mm + delta_mm).clamp(
                            crate::tracks::MIN_MANUAL_WIDTH_MM,
                            crate::tracks::MAX_MANUAL_WIDTH_MM,
                        );
                        let snapped_mm = quantize_mm(raw_mm, snap_step).clamp(
                            crate::tracks::MIN_MANUAL_WIDTH_MM,
                            crate::tracks::MAX_MANUAL_WIDTH_MM,
                        );
                        state.set_track_manual_width(wd.track_idx, Some(snapped_mm));
                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                    }
                } else {
                    ui.ctx().data_mut(|data| {
                        data.remove::<WidthHandleDrag>(width_drag_id);
                    });
                }
            }

            // 2) Clicking anywhere in an inactive track's card immediately activates it!
            let mut consumed_by_track_switch = false;
            if !consumed_by_width_handle
                && let Some(start) = valid_press_all
                && let Some(tg) = track_geoms.iter().find(|tg| {
                    !tg.is_active
                        && tg.card_rect.contains(start)
                        && !tg.header_rect.contains(start)
                        && !tg.handle_rect.contains(start)
                })
            {
                pending_activate = Some(tg.idx);
                consumed_by_track_switch = true;
            }

            // 3) Interactive object editing on the active track.
            if state.preview_bitmap.is_none() || consumed_by_width_handle || consumed_by_track_switch
            {
                paint_active_text_cursor_and_ghost(ui, painter, state, label_rect, ppm);
                if state.preview_bitmap.is_none() {
                    crate::selection_canvas::clear(ui.ctx());
                    ui.ctx().data_mut(|data| {
                        data.remove::<CanvasDrag>(drag_id);
                        data.remove::<CanvasPress>(press_id);
                    });
                    state.canvas_drag_target = None;
                }
                return;
            }

            let mut geometry: Vec<_> = state
                .preview_bounds
                .iter()
                .filter_map(|bound| editing_geometry(state, label_rect.min, bound))
                .collect();
            if state.uses_scene() {
                let mut ranks = vec![0; state.elements.len()];
                for (rank, index) in ptouch_render::scene::paint_order(&state.elements)
                    .into_iter()
                    .enumerate()
                {
                    ranks[index] = rank;
                }
                geometry.sort_by_key(|g| ranks[g.element]);
            }
            let selected = state.selected_canvas_target();
            let hit = |pos| {
                canvas_hit(
                    pos,
                    label_rect,
                    painter.clip_rect(),
                    &geometry,
                    selected,
                    can_drag,
                    state.overall_flip_v,
                )
            };
            let valid_press = valid_press_all.filter(|start| {
                !active_tg.header_rect.contains(*start) && !add_btn_rect.contains(*start)
            });
            if valid_press.is_some() {
                crate::editor_navigation::set_focus(
                    ui.ctx(),
                    crate::editor_navigation::EditorFocus::Canvas,
                );
            }
            let press_hit = valid_press.and_then(hit);
            let shapes: Vec<_> = geometry
                .iter()
                .map(|shape| {
                    (
                        shape.element,
                        shape.object.unwrap_or_else(|| rect_quad(shape.slot)),
                    )
                })
                .collect();
            let multiple_gesture = crate::selection_canvas::handle(
                ui,
                state,
                crate::selection_canvas::Input {
                    bounds: response.rect.intersect(painter.clip_rect()),
                    shapes: &shapes,
                    press: valid_press,
                    hit: press_hit.map(|hit| (hit.target, hit.action == CanvasAction::Move)),
                    pixels_per_mm: f64::from(dpi) / 25.4 * f64::from(state.zoom),
                    snap,
                    center_guides: Some(crate::selection_canvas::CenterGuideGeometry {
                        label_rect,
                        tape_rect,
                        margin_l_mm: state.effective_margins_mm().0,
                    }),
                },
            );
            if multiple_gesture {
                ui.ctx().data_mut(|data| {
                    data.remove::<CanvasPress>(press_id);
                    data.remove::<CanvasDrag>(drag_id);
                });
            }
            if !multiple_gesture
                && let Some(start) = raw_press
                && response.rect.contains(start)
                && painter.clip_rect().contains(start)
                && ui.ctx().layer_id_at(start) == Some(ui.layer_id())
            {
                let drag = press_hit.filter(|_| can_drag).and_then(|hit| {
                    let index = hit.target.element;
                    let object = state.elements.get(index)?.as_object()?;
                    let content_edit = hit.target.edit == CanvasEditTarget::Content;
                    let content = if content_edit {
                        Some(ContentDrag {
                            original: state.resolved_content_box(index)?,
                            corners: geometry.iter().find(|g| g.element == index)?.object?,
                        })
                    } else {
                        None
                    };
                    Some(CanvasDrag {
                        before: Some(state.document()),
                        gap: hit.action == CanvasAction::Gap,
                        scroll_offset: viewport_rect.min - rect.min,
                        reorder: if !content_edit && hit.action == CanvasAction::Move {
                            state
                                .flow_chain(index)
                                .filter(|chain| chain.len() > 1)
                                .map(|chain| ReorderDrag {
                                    members: chain.clone(),
                                    centers_mm: chain
                                        .into_iter()
                                        .filter(|i| *i != index)
                                        .filter_map(|i| {
                                            state.element_rect_mm(i).map(|(x, _, w, _)| x + w / 2.0)
                                        })
                                        .collect(),
                                    current: index,
                                })
                        } else {
                            None
                        },
                        element: index,
                        start,
                        frame: object.frame.clone(),
                        left_mm: state
                            .element_rect_mm(index)
                            .map_or(object.frame.x_mm, |r| r.0),
                        pixels_per_mm: f64::from(dpi) / 25.4 * f64::from(state.zoom),
                        resize: hit.action == CanvasAction::Resize,
                        pointer_moved: false,
                        flip_h: state.overall_flip_h ^ (content_edit && object.flip_h),
                        flip_v: state.overall_flip_v ^ (content_edit && object.flip_v),
                        rotation: (hit.action == CanvasAction::Rotate).then_some(RotationDrag {
                            last_pointer: start,
                            accumulated: 0.0,
                            initial: object.rotation,
                            reverse: object.flip_h
                                ^ object.flip_v
                                ^ state.overall_flip_h
                                ^ state.overall_flip_v,
                        }),
                        content,
                        font_styles: match &object.content {
                            ptouch_render::document::ObjectContent::Text { styles, .. } => {
                                styles.clone()
                            }
                            _ => Vec::new(),
                        },
                        font_size: match &object.content {
                            ptouch_render::document::ObjectContent::Text { font_size, .. } => {
                                *font_size
                            }
                            _ => None,
                        },
                    })
                });
                let target = press_hit.map(|hit| hit.target);
                ui.ctx().data_mut(|data| {
                    data.insert_temp(
                        press_id,
                        CanvasPress {
                            target,
                            action: press_hit.map_or(CanvasAction::Move, |h| h.action),
                            drag,
                        },
                    )
                });
                state.select_canvas_target(target);
                ui.ctx().request_repaint();
            }
            if response.secondary_clicked()
                && let Some(pos) = response.interact_pointer_pos()
            {
                let width_track = track_geoms
                    .iter()
                    .find(|tg| tg.pill_rect.contains(pos) || tg.handle_rect.contains(pos))
                    .map(|tg| (tg.idx, tg.width_mm, tg.is_manual));
                let target = canvas_hit(
                    pos,
                    label_rect,
                    painter.clip_rect(),
                    &geometry,
                    state.selected_canvas_target(),
                    false,
                    state.overall_flip_v,
                )
                .map(|h| h.target);
                ui.ctx().data_mut(|data| {
                    data.insert_temp(menu_id, target);
                    data.insert_temp(menu_pos_id, pos);
                    data.insert_temp(menu_width_track_id, width_track);
                });
            }
            response.context_menu(|ui| {
                if let Some((w_idx, w_mm, is_manual)) = ui
                    .ctx()
                    .data(|data| data.get_temp::<Option<(usize, f32, bool)>>(menu_width_track_id))
                    .flatten()
                {
                    if ui.button("Set exact width…").clicked() {
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(
                                width_edit_id,
                                WidthInlineEdit {
                                    track_idx: w_idx,
                                    text: format!("{w_mm:.1}"),
                                    focus_requested: true,
                                },
                            );
                        });
                        ui.close();
                    }
                    if is_manual && ui.button("Reset to Auto width").clicked() {
                        pending_auto_width = Some(w_idx);
                        ui.close();
                    }
                    return;
                }
                let mut selected_layer = false;
                if let Some(pos) = ui
                    .ctx()
                    .data_mut(|data| data.get_temp::<egui::Pos2>(menu_pos_id))
                {
                    let layers: Vec<_> = geometry
                        .iter()
                        .rev()
                        .filter(|g| {
                            g.object.is_some_and(|q| {
                                quad_contains(q, pos)
                                    || (g.line && quad_edge_distance(q, pos) <= 4.0)
                            })
                        })
                        .map(|g| (g.element, state.elements[g.element].display_name()))
                        .collect();
                    if !layers.is_empty() {
                        ui.menu_button("Select layer", |ui| {
                            for (element, label) in layers {
                                if ui.button(label).clicked() {
                                    state.select_canvas_target(Some(CanvasTarget {
                                        element,
                                        edit: CanvasEditTarget::Content,
                                    }));
                                    selected_layer = true;
                                    ui.close();
                                    return;
                                }
                            }
                        });
                    }
                }
                if selected_layer {
                    // Close the root context menu too, so Arrange cannot act on
                    // its previous target after selecting a covered object.
                    ui.close();
                    return;
                }
                let target = ui
                    .ctx()
                    .data_mut(|data| data.get_temp::<Option<CanvasTarget>>(menu_id))
                    .flatten();
                if let Some(target) = target {
                    ui.add_enabled_ui(state.is_free_layout(), |ui| {
                        ui.menu_button("Arrange", |ui| {
                            for (label, action) in [
                                ("Bring to front", crate::state::LayerMove::Front),
                                ("Bring forward", crate::state::LayerMove::Forward),
                                ("Send backward", crate::state::LayerMove::Backward),
                                ("Send to back", crate::state::LayerMove::Back),
                            ] {
                                if ui.button(label).clicked() {
                                    state.change_layer(target.element, action);
                                    ui.close();
                                }
                            }
                        });
                    });
                    if ui.button("Edit content").clicked() {
                        state.select_canvas_target(Some(CanvasTarget {
                            edit: CanvasEditTarget::Content,
                            ..target
                        }));
                        ui.close();
                    }
                    let attached = state
                        .elements
                        .get(target.element)
                        .and_then(|element| element.as_object())
                        .is_some_and(|object| {
                            object
                                .scene
                                .as_ref()
                                .is_some_and(|scene| scene.anchor.is_some())
                        });
                    let has_slot = !attached
                        && (state
                            .elements
                            .get(target.element)
                            .is_some_and(|e| e.as_object().is_some())
                            || geometry
                                .iter()
                                .any(|g| g.element == target.element && g.has_slot));
                    if ui
                        .add_enabled(has_slot, egui::Button::new("Adjust layout…"))
                        .clicked()
                    {
                        state.select_canvas_target(Some(CanvasTarget {
                            edit: CanvasEditTarget::Slot,
                            ..target
                        }));
                        ui.close();
                    }
                } else {
                    ui.weak("No object here");
                }
            });
            let raw_release = ui.input(|i| {
                i.events.iter().rev().find_map(|e| match e {
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        ..
                    } => Some(*pos),
                    _ => None,
                })
            });
            // egui may see movement and release in the same frame and never
            // report drag_started, even when the press was an earlier frame.
            // Finish from that frozen press; do not restart an active rotation.
            let fast_release = raw_release.is_some_and(|end| {
                ui.ctx().data_mut(|data| {
                    data.get_temp::<CanvasDrag>(drag_id).is_none()
                        && data
                            .get_temp::<CanvasPress>(press_id)
                            .and_then(|p| p.drag)
                            .is_some_and(|d| d.start.distance(end) > 4.0)
                })
            });
            if can_drag
                && (response.drag_started() || fast_release)
                && let Some(press) = ui
                    .ctx()
                    .data_mut(|data| data.get_temp::<CanvasPress>(press_id))
                && let Some(drag) = press.drag
            {
                state.canvas_drag_target = press.target;
                state.zoom_fit = false;
                ui.ctx().data_mut(|data| data.insert_temp(drag_id, drag));
            }
            let active_press = ui
                .ctx()
                .data_mut(|data| data.get_temp::<CanvasPress>(press_id));
            let hover_hit = if ui.input(|i| i.pointer.primary_down()) && active_press.is_some() {
                active_press.as_ref().and_then(|p| {
                    p.target.map(|target| CanvasHit {
                        target,
                        action: p.action,
                    })
                })
            } else {
                response.hover_pos().and_then(|pos| {
                    canvas_hit(
                        pos,
                        label_rect,
                        painter.clip_rect(),
                        &geometry,
                        state.selected_canvas_target(),
                        can_drag,
                        state.overall_flip_v,
                    )
                })
            };
            state.canvas_hover_target = hover_hit.map(|hit| hit.target);
            if let Some(hit) = hover_hit.filter(|_| can_drag) {
                let cursor = match hit.action {
                    CanvasAction::Rotate => egui::CursorIcon::Grab,
                    CanvasAction::Resize => {
                        let quad = target_quad(&geometry, hit.target).unwrap();
                        resize_cursor(quad[2] - quad[0])
                    }
                    CanvasAction::Move => egui::CursorIcon::Move,
                    CanvasAction::Gap => egui::CursorIcon::ResizeHorizontal,
                };
                response.clone().on_hover_cursor(cursor);
            }
            draw_targets(painter, state, &geometry, can_drag);
            if can_edit
                && (response.dragged()
                    || response.drag_stopped()
                    || fast_release
                    || raw_release.is_some())
                && let Some(pos) = response.interact_pointer_pos().or(raw_release)
                && let Some(mut drag) = ui
                    .ctx()
                    .data_mut(|data| data.get_temp::<CanvasDrag>(drag_id))
            {
                let scroll_offset = viewport_rect.min - rect.min;
                if drag.rotation.is_none() {
                    drag.start -= scroll_offset - drag.scroll_offset;
                    let visible = ui.clip_rect();
                    if ui.input(|i| i.pointer.primary_down())
                        && (pos.x < visible.left() + 24.0
                            || pos.x > visible.right() - 24.0
                            || pos.y < visible.top() + 24.0
                            || pos.y > visible.bottom() - 24.0)
                    {
                        ui.scroll_to_rect(
                            egui::Rect::from_center_size(pos, egui::vec2(64.0, 64.0)),
                            None,
                        );
                        ui.ctx().request_repaint();
                    }
                }
                drag.scroll_offset = scroll_offset;
                drag.pointer_moved |= pos != drag.start;
                // A long press can cross egui's drag threshold without moving.
                // It must not pin legacy content or quantize saved coordinates.
                if drag.pointer_moved
                    && let Some(reorder) = drag.reorder.as_mut()
                {
                    let x_mm = f64::from(pos.x - label_rect.left()) / drag.pixels_per_mm;
                    let to =
                        reorder.members[reorder.centers_mm.iter().filter(|x| x_mm > **x).count()];
                    if to != reorder.current
                        && let Some(before) = &drag.before
                    {
                        state.elements = before.elements.clone();
                        state.document_version = before.version;
                        state.select_canvas_target(Some(CanvasTarget {
                            element: drag.element,
                            edit: CanvasEditTarget::Slot,
                        }));
                        if to != drag.element {
                            state.reorder_object(drag.element, to);
                        } else {
                            state.mark_dirty();
                        }
                        let selected = state.selected_element.unwrap_or(drag.element);
                        state.select_canvas_target(Some(CanvasTarget {
                            element: selected,
                            edit: CanvasEditTarget::Slot,
                        }));
                        reorder.current = to;
                        let target = state.selected_canvas_target().unwrap_or(CanvasTarget {
                            element: to,
                            edit: CanvasEditTarget::Content,
                        });
                        state.canvas_drag_target = Some(target);
                        ui.ctx().data_mut(|data| {
                            if let Some(mut press) = data.get_temp::<CanvasPress>(press_id) {
                                press.target = Some(target);
                                data.insert_temp(press_id, press);
                            }
                        });
                    }
                    if let Some(g) = geometry
                        .iter()
                        .find(|g| Some(g.element) == state.selected_element)
                    {
                        let x = g.slot.left();
                        painter.line_segment(
                            [
                                egui::pos2(x, g.slot.top() - 8.0),
                                egui::pos2(x, g.slot.bottom() + 8.0),
                            ],
                            egui::Stroke::new(3.0, egui::Color32::from_rgb(205, 115, 0)),
                        );
                    }
                } else if drag.pointer_moved {
                    let rotation = if let Some(rotation) = drag.rotation.as_mut() {
                        let center = geometry
                            .iter()
                            .find(|g| g.element == drag.element)
                            .and_then(|g| g.object)
                            .map(quad_center);
                        center.and_then(|center| {
                            let mut angle = None;
                            let events = ui.input(|i| i.events.clone());
                            let first = if raw_press.is_some() {
                                events
                                    .iter()
                                    .rposition(|e| {
                                        matches!(
                                            e,
                                            egui::Event::PointerButton {
                                                button: egui::PointerButton::Primary,
                                                pressed: true,
                                                ..
                                            }
                                        )
                                    })
                                    .map_or(0, |i| i + 1)
                            } else {
                                0
                            };
                            for event in &events[first..] {
                                if let egui::Event::PointerMoved(point) = event {
                                    angle = dragged_rotation(
                                        rotation,
                                        *point,
                                        center,
                                        ui.input(|i| i.modifiers.shift),
                                    );
                                }
                            }
                            dragged_rotation(rotation, pos, center, ui.input(|i| i.modifiers.shift))
                                .or(angle)
                        })
                    } else {
                        None
                    };
                    let new_content = if drag.rotation.is_none() && can_drag {
                        drag.content.as_ref().map(|content| {
                            dragged_content(
                                &drag,
                                content,
                                pos - drag.start,
                                snap_step,
                                25.4 / f64::from(dpi),
                            )
                        })
                    } else {
                        None
                    };
                    let frame = if drag.content.is_none() && drag.rotation.is_none() && can_drag {
                        let mut frame = dragged_frame(
                            &drag,
                            pos - drag.start,
                            state.printable_height_mm(),
                            snap_step,
                            25.4 / f64::from(state.target_dpi()),
                        );
                        if drag.gap {
                            frame = drag.frame.clone();
                            frame.gap_mm = (drag.frame.gap_mm
                                + f64::from(pos.x - drag.start.x) / drag.pixels_per_mm)
                                .max(0.0);
                            frame.gap_mm = quantize_mm(frame.gap_mm, snap_step).max(0.0);
                        }
                        Some(frame)
                    } else {
                        None
                    };
                    let rotation = rotation.filter(|angle| {
                        state
                            .elements
                            .get(drag.element)
                            .and_then(|e| e.as_object())
                            .is_some_and(|o| o.rotation != *angle)
                    });
                    if let Some(before) = state
                        .elements
                        .get(drag.element)
                        .and_then(|e| e.as_object())
                        .cloned()
                    {
                        let mut object = before.clone();
                        if let Some(frame) = frame {
                            if drag.resize
                                && frame.width_mm != drag.frame.width_mm
                                && let Some(policy) = &mut object.layout
                            {
                                policy.width = ptouch_render::object_layout::WidthSizing::Fixed;
                            }
                            if drag.frame.position == PositionMode::Relative
                                && frame.position == PositionMode::Absolute
                            {
                                state.status_message =
                                    "Moved before the previous slot; using absolute position"
                                        .into();
                            }
                            object.frame = frame;
                        } else if let Some(content) = new_content {
                            if drag.resize
                                && object.layout.as_ref().is_some_and(|p| {
                                    p.placement == ptouch_render::object_layout::Placement::Free
                                })
                            {
                                object.layout.as_mut().unwrap().width =
                                    ptouch_render::object_layout::WidthSizing::Fixed;
                            }
                            let mut allowed = true;
                            if drag.resize
                                && let Some(size) = drag.font_size
                                && let Some(start) = &drag.content
                                && let ptouch_render::document::ObjectContent::Text {
                                    font_size,
                                    styles,
                                    ..
                                } = &mut object.content
                            {
                                let ratio = (content.width_mm / start.original.width_mm) as f32;
                                let mut scaled = drag.font_styles.clone();
                                for span in &mut scaled {
                                    if let Some(size) = &mut span.style.font_size {
                                        *size *= ratio;
                                    }
                                }
                                allowed = scaled.iter().all(|s| s.style.validate().is_ok());
                                if allowed {
                                    *font_size = Some(size * ratio);
                                    *styles = scaled;
                                }
                            }
                            if allowed {
                                object.content_box = Some(content);
                            } else {
                                state.status_message =
                                    "Resize exceeds the inline font size limit".into();
                            }
                        } else if let Some(rotation) = rotation {
                            if object.content_box.is_none() {
                                object.content_box =
                                    drag.content.as_ref().map(|c| c.original.clone());
                            }
                            object.rotation = rotation;
                        }
                        let original = drag
                            .before
                            .as_ref()
                            .and_then(|d| d.elements.get(drag.element))
                            .and_then(|e| e.as_object())
                            .unwrap_or(&before);
                        match state.constrain_transform(drag.element, original, &mut object) {
                            Err(message) => state.status_message = message.into(),
                            Ok(clamped) => {
                                let is_free = object.layout.as_ref().is_some_and(|p| {
                                    p.placement == ptouch_render::object_layout::Placement::Free
                                });
                                let is_free_move = is_free
                                    && !drag.resize
                                    && drag.rotation.is_none()
                                    && !drag.gap
                                    && drag.reorder.is_none()
                                    && object.scene.as_ref().is_none_or(|s| s.anchor.is_none());

                                // Enforce custom left/right margin boundaries when moving/resizing.
                                if is_free
                                    && state.custom_margins
                                    && let Some(usable_w) = state.usable_width_mm()
                                {
                                    let max_x = (usable_w - object.frame.width_mm).max(0.0);
                                    if object.frame.x_mm > max_x {
                                        object.frame.x_mm = max_x;
                                    }
                                    if drag.resize && object.frame.x_mm + object.frame.width_mm > usable_w {
                                        let avail = (usable_w - object.frame.x_mm).max(1.0);
                                        if let Some(c) = &mut object.content_box
                                            && object.frame.width_mm > 0.1
                                        {
                                            let scale = (avail / object.frame.width_mm).clamp(0.05, 1.0);
                                            c.width_mm *= scale;
                                            c.height_mm *= scale;
                                            object.frame.width_mm *= scale;
                                            object.frame.height_mm *= scale;
                                        }
                                    }
                                }

                                // Magnetic Snap-to-Center guides (horizontal & vertical) when dragging!
                                if is_free_move {
                                    let (margin_l, _) = state.effective_margins_mm();
                                    let printable_h_mm = state.printable_height_mm();
                                    let px_per_mm = f64::from(ppm) * f64::from(state.zoom);
                                    let snap_tol = (7.0 / px_per_mm.max(0.001)).max(0.6);
                                    let guide_col = egui::Color32::from_rgb(0x38, 0xd9, 0xf5);

                                    // Compute a stationary horizontal reference width so dragging
                                    // the rightmost object on an Auto-width label never causes a
                                    // snap -> resize -> unsnap oscillation loop.
                                    let stable_usable_w = if state.manual_width_mm.is_some() {
                                        Some(state.active_usable_width_mm())
                                    } else {
                                        let other_right = (0..state.elements.len())
                                            .filter(|&i| i != drag.element)
                                            .filter_map(|i| state.element_rect_mm(i))
                                            .map(|(x, _, w, _)| x + w)
                                            .fold(0.0_f64, f64::max);
                                        (other_right > object.frame.width_mm + 0.5)
                                            .then_some(other_right)
                                    };

                                    // Snap horizontal center to middle of stationary usable label area.
                                    if let Some(usable_w) = stable_usable_w {
                                        let target_cx = usable_w * 0.5;
                                        let obj_cx = object.frame.x_mm + object.frame.width_mm * 0.5;
                                        if (obj_cx - target_cx).abs() <= snap_tol {
                                            object.frame.x_mm =
                                                (target_cx - object.frame.width_mm * 0.5).max(0.0);
                                            let gx = label_rect.left()
                                                + ((margin_l + target_cx) * px_per_mm) as f32;
                                            let mut y = tape_rect.top();
                                            while y < tape_rect.bottom() {
                                                let y2 = (y + 5.0).min(tape_rect.bottom());
                                                painter.line_segment(
                                                    [egui::pos2(gx, y), egui::pos2(gx, y2)],
                                                    egui::Stroke::new(1.5, guide_col),
                                                );
                                                y += 8.0;
                                            }
                                            let badge = egui::Rect::from_center_size(
                                                egui::pos2(gx, tape_rect.top() - 8.0),
                                                egui::vec2(46.0, 14.0),
                                            );
                                            painter.rect_filled(badge, 3.0, guide_col);
                                            painter.text(
                                                badge.center(),
                                                egui::Align2::CENTER_CENTER,
                                                "Center",
                                                egui::FontId::proportional(9.5),
                                                egui::Color32::from_rgb(0x0b, 0x15, 0x1a),
                                            );
                                        }
                                    }

                                    // Snap vertical center to middle of printable tape height.
                                    let target_cy = printable_h_mm * 0.5;
                                    let obj_cy = object.frame.y_mm + object.frame.height_mm * 0.5;
                                    if (obj_cy - target_cy).abs() <= snap_tol {
                                        object.frame.y_mm = (target_cy
                                            - object.frame.height_mm * 0.5)
                                            .clamp(
                                                0.0,
                                                (printable_h_mm - object.frame.height_mm).max(0.0),
                                            );
                                        let gy = label_rect.top() + (target_cy * px_per_mm) as f32;
                                        let mut x = label_rect.left();
                                        while x < label_rect.right() {
                                            let x2 = (x + 5.0).min(label_rect.right());
                                            painter.line_segment(
                                                [egui::pos2(x, gy), egui::pos2(x2, gy)],
                                                egui::Stroke::new(1.5, guide_col),
                                            );
                                            x += 8.0;
                                        }
                                    }
                                }

                                state.transform_feedback(clamped, is_free);
                                if object != before
                                    && let Err(message) =
                                        state.apply_object_edit(drag.element, object)
                                {
                                    state.status_message = message;
                                }
                            }
                        }
                    }
                }
                ui.ctx().data_mut(|data| data.insert_temp(drag_id, drag));
            }
            if response.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
                // If an object move drag was released over another label track, move it there!
                if let Some(drag) = ui
                    .ctx()
                    .data_mut(|data| data.get_temp::<CanvasDrag>(drag_id))
                    && drag.pointer_moved
                    && !drag.resize
                    && drag.rotation.is_none()
                    && !drag.gap
                    && drag.reorder.is_none()
                    && let Some(release_pos) =
                        raw_release.or_else(|| response.interact_pointer_pos()).or(hover_pointer)
                    && let Some(target_tg) = track_geoms
                        .iter()
                        .find(|tg| !tg.is_active && tg.card_rect.contains(release_pos))
                {
                    if let Some(before) = drag.before {
                        state.elements = before.elements;
                        state.document_version = before.version;
                    }
                    let target_margin_l = state.tracks[target_tg.idx].effective_margins_mm().0;
                    let drop_x_mm = quantize_mm(
                        f64::from(release_pos.x - target_tg.label_rect.left())
                            / drag.pixels_per_mm.max(0.001)
                            - target_margin_l,
                        snap_step,
                    )
                    .max(0.0);
                    let drop_y_mm = quantize_mm(
                        f64::from(release_pos.y - target_tg.label_rect.top())
                            / drag.pixels_per_mm.max(0.001),
                        snap_step,
                    )
                    .max(0.0);
                    pending_cross_track_drop = Some((
                        state.active_track,
                        drag.element,
                        target_tg.idx,
                        drop_x_mm,
                        drop_y_mm,
                    ));
                }
                ui.ctx().data_mut(|data| {
                    data.remove::<CanvasDrag>(drag_id);
                    data.remove::<CanvasPress>(press_id);
                });
                state.canvas_drag_target = None;
            }
            if response.double_clicked()
                && let Some(sel_idx) = state.selected_element
                && state.elements.get(sel_idx).is_some_and(|el| {
                    matches!(
                        el,
                        ptouch_render::document::LabelElement::Text { .. }
                            | ptouch_render::document::LabelElement::Object(
                                ptouch_render::document::LabelObject {
                                    content: ptouch_render::document::ObjectContent::Text { .. },
                                    ..
                                }
                            )
                    )
                })
            {
                state.focus_text_editor = true;
            }
            paint_active_text_cursor_and_ghost(ui, painter, state, label_rect, ppm);
        });
    if let Some((from_track, element_idx, to_track, x_mm, y_mm)) = pending_cross_track_drop {
        state.move_element_to_track(from_track, element_idx, to_track, x_mm, y_mm);
    } else if pending_toggle_join.is_none()
        && let Some(idx) = pending_activate
    {
        state.activate_track(idx);
    }
    if let Some(idx) = pending_auto_width {
        state.set_track_manual_width(idx, None);
    }
    if let Some(idx) = pending_toggle_join {
        state.toggle_join_track(idx);
    }
    if let Some(idx) = pending_duplicate {
        state.duplicate_track(idx);
    }
    if let Some(idx) = pending_delete_prompt {
        state.pending_delete_track = Some(idx);
    }
    if pending_add_track {
        state.add_track();
    }
    if let Some((tape, label)) = ruler_label {
        draw_rulers(
            ui.painter(),
            canvas_rect,
            scroll.inner_rect,
            tape,
            label,
            dpi,
            state.zoom,
        );
        // The scale and the tape share the same physical band boundaries.
        let y_clip = egui::Rect::from_min_max(
            egui::pos2(canvas_rect.left(), scroll.inner_rect.top()),
            egui::pos2(scroll.inner_rect.left(), scroll.inner_rect.bottom()),
        );
        let band_painter = ui.painter().with_clip_rect(y_clip);
        for y in [label.top(), label.bottom()] {
            band_painter.line_segment(
                [
                    egui::pos2(scroll.inner_rect.left() - 10.0, y),
                    egui::pos2(scroll.inner_rect.left(), y),
                ],
                egui::Stroke::new(2.0, crate::theme::ACCENT),
            );
        }
    }
    show_delete_track_modal(ui.ctx(), state);
    if previous_hover != state.canvas_hover_target || previous_drag != state.canvas_drag_target {
        ui.ctx().request_repaint();
    }
    if can_edit && !state.overall_flip_h {
        keyboard_move(ui, state, dpi);
    }
}

fn show_delete_track_modal(ctx: &egui::Context, state: &mut AppState) {
    let Some(idx) = state.pending_delete_track else {
        return;
    };
    let Some(track) = state.tracks.get(idx) else {
        state.pending_delete_track = None;
        return;
    };
    let is_only = state.tracks.len() <= 1;
    let name = track.name.clone();
    let count = track.elements.len();
    let title = if is_only {
        format!("Clear {name}?")
    } else {
        format!("Delete {name}?")
    };
    let body = if is_only {
        format!(
            "Remove all {count} object{} from {name} and reset its width to Auto?",
            if count == 1 { "" } else { "s" }
        )
    } else {
        format!(
            "Permanently delete {name} ({count} object{}) from this label stack?",
            if count == 1 { "" } else { "s" }
        )
    };

    let mut open = true;
    let mut confirm = false;
    let mut cancel = false;
    let frame = egui::Frame::window(&ctx.global_style())
        .fill(crate::theme::PANEL_BG)
        .stroke(egui::Stroke::new(1.0, crate::theme::BORDER_STRONG))
        .inner_margin(egui::Margin::same(16));
    egui::Window::new(title)
        .open(&mut open)
        .frame(frame)
        .fade_in(false)
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            ui.set_min_width(300.0);
            ui.label(body);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
                let action_text = if is_only {
                    "Clear Label"
                } else {
                    "Delete Label"
                };
                let del_btn = egui::Button::new(
                    egui::RichText::new(action_text)
                        .strong()
                        .color(egui::Color32::WHITE),
                )
                .fill(crate::theme::DANGER);
                if ui.add(del_btn).clicked() {
                    confirm = true;
                }
            });
        });

    if confirm {
        state.pending_delete_track = None;
        state.delete_track(idx);
    } else if cancel || !open {
        state.pending_delete_track = None;
    }
}

#[derive(Clone)]
struct CanvasPress {
    target: Option<CanvasTarget>,
    action: CanvasAction,
    drag: Option<CanvasDrag>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CanvasAction {
    Move,
    Resize,
    Rotate,
    Gap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CanvasHit {
    target: CanvasTarget,
    action: CanvasAction,
}

struct CanvasGeometry {
    line: bool,
    element: usize,
    slot: egui::Rect,
    object: Option<[egui::Pos2; 4]>,
    has_slot: bool,
    relative: bool,
}

/// Independent objects have exact physical edit geometry. Raster bounds stay
/// unchanged: rounding a width and rounding two edges can differ by one dot.
fn editing_geometry(
    state: &AppState,
    origin: egui::Pos2,
    bound: &ElementBounds,
) -> Option<CanvasGeometry> {
    let index = bound.element_index;
    let element = state.elements.get(index)?;
    let mut slot = screen_bounds(origin, state.zoom, bound);
    let mut object = state
        .preview_content_bounds
        .iter()
        .find(|g| g.element_index == index)
        .map(|g| {
            g.corners
                .map(|p| origin + egui::vec2(p[0], p[1]) * state.zoom)
        });
    if let Some(item) = element.as_object()
        && let Some(content) = &item.content_box
        && let Some((x, y, w, h)) = state.element_rect_mm(index)
    {
        let ppm = f64::from(state.preview_render_dpi()) / 25.4;
        let (margin_l_mm, _) = state.effective_margins_mm();
        let tape_width = state
            .preview_bitmap
            .as_ref()
            .map_or(0.0, |b| f64::from(b.width()));
        let active_tape_h = f64::from(state.preview_display_tape_px());
        let screen = |mut x: f64, mut y: f64| {
            x = (x + margin_l_mm) * ppm;
            y *= ppm;
            if state.overall_flip_h {
                x = tape_width - x;
            }
            if state.overall_flip_v {
                y = active_tape_h - y;
            }
            origin + egui::vec2(x as f32, y as f32) * state.zoom
        };
        slot = egui::Rect::from_two_pos(screen(x, y), screen(x + w, y + h));
        let center = [x + w / 2.0, y + h / 2.0];
        let (sin, cos) = f64::from(item.rotation).to_radians().sin_cos();
        object = Some(
            [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]].map(|[dx, dy]| {
                let dx = dx * content.width_mm;
                let dy = dy * content.height_mm;
                let mut px = dx * cos - dy * sin + content.offset_x_mm;
                let mut py = dx * sin + dy * cos + content.offset_y_mm;
                if item.flip_h {
                    px = -px;
                }
                if item.flip_v {
                    py = -py;
                }
                screen(center[0] + px, center[1] + py)
            }),
        );
    }
    if object.is_none() && element.as_object().is_none() {
        object = Some(rect_quad(slot));
    }
    Some(CanvasGeometry {
        line: matches!(
            element.as_object().map(|o| &o.content),
            Some(ptouch_render::document::ObjectContent::Line { .. })
        ),
        element: index,
        slot,
        object,
        relative: element
            .as_object()
            .is_some_and(|o| o.frame.position == PositionMode::Relative),
        has_slot: matches!(
            element,
            crate::state::LabelElement::Object(_)
                | crate::state::LabelElement::Text {
                    text_box: Some(_),
                    ..
                }
        ) && !element
            .as_object()
            .and_then(|o| o.layout.as_ref())
            .is_some_and(|p| p.placement == ptouch_render::object_layout::Placement::Free),
    })
}

/// Omit only coincident edges, not merely nearby shapes at a low zoom.
#[cfg(test)]
fn same_edge(a: egui::Pos2, b: egui::Pos2, c: egui::Pos2, d: egui::Pos2) -> bool {
    let close = |x: egui::Pos2, y: egui::Pos2| x.distance_sq(y) < 0.0001;
    close(a, c) && close(b, d) || close(a, d) && close(b, c)
}

fn target_quad(geometry: &[CanvasGeometry], target: CanvasTarget) -> Option<[egui::Pos2; 4]> {
    let g = geometry.iter().find(|g| g.element == target.element)?;
    match target.edit {
        CanvasEditTarget::Content => g.object,
        CanvasEditTarget::Slot => g.has_slot.then(|| rect_quad(g.slot)),
    }
}

fn resize_position(quad: [egui::Pos2; 4], target: CanvasTarget, flip_v: bool) -> egui::Pos2 {
    if target.edit == CanvasEditTarget::Slot && flip_v {
        quad[1]
    } else {
        quad[2]
    }
}

fn gap_position(quad: [egui::Pos2; 4]) -> egui::Pos2 {
    quad[0].lerp(quad[3], 0.5) - egui::vec2(14.0, 0.0)
}

fn canvas_hit(
    pos: egui::Pos2,
    _paper: egui::Rect,
    clip: egui::Rect,
    geometry: &[CanvasGeometry],
    selected: Option<CanvasTarget>,
    can_drag: bool,
    flip_v: bool,
) -> Option<CanvasHit> {
    if !clip.contains(pos) {
        return None;
    }
    if can_drag
        && let Some(target) = selected
        && let Some(quad) = target_quad(geometry, target)
    {
        let action = if target.edit == CanvasEditTarget::Content
            && rotation_handle(quad).distance(pos) <= ROTATE_RADIUS + 4.0
        {
            Some(CanvasAction::Rotate)
        } else if target.edit == CanvasEditTarget::Slot
            && geometry
                .iter()
                .any(|g| g.element == target.element && g.relative)
            && egui::Rect::from_center_size(gap_position(quad), egui::vec2(12.0, 12.0))
                .contains(pos)
        {
            Some(CanvasAction::Gap)
        } else if egui::Rect::from_center_size(
            resize_position(quad, target, flip_v),
            egui::vec2(12.0, 12.0),
        )
        .contains(pos)
        {
            Some(CanvasAction::Resize)
        } else {
            None
        };
        if let Some(action) = action {
            return Some(CanvasHit { target, action });
        }
        // Layout editing is entered explicitly in properties. Its interior is
        // then a layout drag surface, never an implicit second selection.
        if target.edit == CanvasEditTarget::Slot && quad_contains(quad, pos) {
            return Some(CanvasHit {
                target,
                action: CanvasAction::Move,
            });
        }
        // The selected dashed border doubles as a move handle. It keeps
        // fully covered slots and lower overlapping objects mouse-accessible.
        if (0..4).any(|i| {
            let a = quad[i];
            let edge = quad[(i + 1) % 4] - a;
            let t = ((pos - a).dot(edge) / edge.length_sq().max(f32::EPSILON)).clamp(0.0, 1.0);
            (a + edge * t).distance(pos) <= 4.0
        }) {
            return Some(CanvasHit {
                target,
                action: CanvasAction::Move,
            });
        }
    }
    if let Some(g) = geometry.iter().rev().find(|g| {
        g.object
            .is_some_and(|q| quad_contains(q, pos) || (g.line && quad_edge_distance(q, pos) <= 4.0))
    }) {
        return Some(CanvasHit {
            target: CanvasTarget {
                element: g.element,
                edit: CanvasEditTarget::Content,
            },
            action: CanvasAction::Move,
        });
    }
    None
}

fn draw_targets(
    painter: &egui::Painter,
    state: &AppState,
    geometry: &[CanvasGeometry],
    can_drag: bool,
) {
    let selected = state.selected_canvas_target();
    let hovered = state.canvas_hover_target;
    let blue = egui::Color32::from_rgb(0, 90, 190);
    let orange = egui::Color32::from_rgb(205, 115, 0);
    for index in state
        .selected_indices()
        .into_iter()
        .filter(|index| Some(*index) != state.selected_element)
    {
        if let Some(shape) = geometry.iter().find(|shape| shape.element == index) {
            dashed_quad(
                painter,
                shape.object.unwrap_or_else(|| rect_quad(shape.slot)),
                egui::Stroke::new(1.5, blue),
            );
        }
    }
    for target in [selected, hovered.filter(|target| Some(*target) != selected)]
        .into_iter()
        .flatten()
        .filter(|t| t.edit == CanvasEditTarget::Slot)
    {
        for index in state.slot_related(target.element) {
            if let Some(g) = geometry.iter().find(|g| g.element == index) {
                dashed_quad(
                    painter,
                    rect_quad(g.slot),
                    egui::Stroke::new(1.0, orange.gamma_multiply(0.28)),
                );
            }
        }
        if let Some(quad) = target_quad(
            geometry,
            CanvasTarget {
                edit: CanvasEditTarget::Content,
                ..target
            },
        ) {
            dashed_quad(
                painter,
                quad,
                egui::Stroke::new(1.0, blue.gamma_multiply(0.4)),
            );
        }
    }
    if let Some(target) = hovered.filter(|t| Some(*t) != selected)
        && let Some(quad) = target_quad(geometry, target)
    {
        let color = if target.edit == CanvasEditTarget::Slot {
            orange
        } else {
            blue
        };
        dashed_quad(painter, quad, egui::Stroke::new(1.5, color));
    }
    if let Some(target) = selected
        && let Some(quad) = target_quad(geometry, target)
    {
        let color = if target.edit == CanvasEditTarget::Slot {
            orange
        } else {
            blue
        };
        dashed_quad(painter, quad, egui::Stroke::new(2.0, color));
        if can_drag {
            painter.rect_filled(
                egui::Rect::from_center_size(
                    resize_position(quad, target, state.overall_flip_v),
                    egui::vec2(10.0, 10.0),
                ),
                1.0,
                color,
            );
            if target.edit == CanvasEditTarget::Content {
                let center = rotation_handle(quad);
                painter.line_segment([quad[1], center], egui::Stroke::new(1.5, blue));
                painter.circle_filled(center, ROTATE_RADIUS, egui::Color32::WHITE);
                painter.circle_stroke(center, ROTATE_RADIUS, egui::Stroke::new(2.0, blue));
            } else if state.elements[target.element]
                .as_object()
                .is_some_and(|o| o.frame.position == PositionMode::Relative)
            {
                let center = gap_position(quad);
                painter.line_segment(
                    [quad[0].lerp(quad[3], 0.5), center],
                    egui::Stroke::new(1.0, orange),
                );
                painter.rect_filled(
                    egui::Rect::from_center_size(center, egui::vec2(10.0, 8.0)),
                    1.0,
                    orange,
                );
                painter.text(
                    center,
                    egui::Align2::CENTER_CENTER,
                    "↔",
                    egui::FontId::proportional(10.0),
                    egui::Color32::WHITE,
                );
            }
        }
    }
}

// Clip before expanding dashes: a long label at high zoom must cost only
// visible perimeter, not millions of offscreen segments.
fn clipped_segment(a: egui::Pos2, b: egui::Pos2, clip: egui::Rect) -> Option<[egui::Pos2; 2]> {
    let delta = b - a;
    let mut start = 0.0_f32;
    let mut end = 1.0_f32;
    for (origin, direction, min, max) in [
        (a.x, delta.x, clip.min.x, clip.max.x),
        (a.y, delta.y, clip.min.y, clip.max.y),
    ] {
        if direction.abs() < f32::EPSILON {
            if origin < min || origin > max {
                return None;
            }
        } else {
            let t1 = (min - origin) / direction;
            let t2 = (max - origin) / direction;
            start = start.max(t1.min(t2));
            end = end.min(t1.max(t2));
            if start > end {
                return None;
            }
        }
    }
    Some([a + delta * start, a + delta * end])
}

fn dashed_quad(painter: &egui::Painter, quad: [egui::Pos2; 4], stroke: egui::Stroke) {
    let clip = painter.clip_rect().expand(stroke.width);
    let edges = (0..4)
        .map(|i| {
            let a = quad[i];
            let b = quad[(i + 1) % 4];
            let shapes = clipped_segment(a, b, clip).map_or_else(Vec::new, |line| {
                egui::Shape::dashed_line(&line, stroke, 6.0, 4.0)
            });
            egui::Shape::Vec(shapes)
        })
        .collect();
    painter.add(egui::Shape::Vec(edges));
}

fn dragged_frame(
    drag: &CanvasDrag,
    delta: egui::Vec2,
    height_mm: f64,
    snap_step: Option<f64>,
    minimum: f64,
) -> TextBox {
    let mut frame = drag.frame.clone();
    let dx = f64::from(delta.x) / drag.pixels_per_mm * if drag.flip_h { -1.0 } else { 1.0 };
    let dy = f64::from(delta.y) / drag.pixels_per_mm * if drag.flip_v { -1.0 } else { 1.0 };
    let quantize = |value: f64| quantize_mm(value, snap_step);
    if drag.resize {
        frame.width_mm = quantize(frame.width_mm + dx).clamp(minimum, 10_000.0);
        frame.height_mm =
            quantize(frame.height_mm + dy).clamp(minimum, (height_mm - frame.y_mm).max(minimum));
    } else {
        let left = quantize(drag.left_mm + dx).max(0.0);
        if frame.position == PositionMode::Relative {
            let gap = left - (drag.left_mm - drag.frame.gap_mm);
            frame.gap_mm = gap.max(0.0);
        } else {
            frame.x_mm = left;
        }
        frame.y_mm = quantize(frame.y_mm + dy).clamp(0.0, (height_mm - frame.height_mm).max(0.0));
    }
    frame
}

fn keyboard_move(ui: &egui::Ui, state: &mut AppState, _dpi: u16) {
    if crate::editor_navigation::focus(ui.ctx()) != crate::editor_navigation::EditorFocus::Canvas
        || state.pending_file_action.is_some()
        || crate::panels::repeat_tools::is_open(ui.ctx())
        || ui.input(|input| input.pointer.any_down())
        || egui::Popup::is_any_open(ui.ctx())
        || ui.ctx().egui_wants_keyboard_input()
    {
        return;
    }
    let delta = ui.input(|input| {
        input
            .events
            .iter()
            .filter_map(|event| {
                let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = event
                else {
                    return None;
                };
                if modifiers.ctrl || modifiers.alt || modifiers.command {
                    return None;
                }
                let step = if modifiers.shift { 1.0 } else { 0.1 };
                Some(match key {
                    egui::Key::ArrowRight => egui::vec2(step, 0.0),
                    egui::Key::ArrowLeft => egui::vec2(-step, 0.0),
                    egui::Key::ArrowDown => egui::vec2(0.0, step),
                    egui::Key::ArrowUp => egui::vec2(0.0, -step),
                    _ => return None,
                })
            })
            .fold(egui::Vec2::ZERO, |total, step| total + step)
    });
    if delta == egui::Vec2::ZERO {
        return;
    }
    if state.selected_indices().len() > 1 {
        let delta = delta * egui::vec2(1.0, if state.overall_flip_v { -1.0 } else { 1.0 });
        if let Err(message) = state.translate_selection(delta) {
            state.status_message = message;
        }
        return;
    }
    if let Some(index) = state.selected_element
        && let Some(object) = state.elements[index].as_object()
    {
        if state.canvas_edit_target == CanvasEditTarget::Content {
            let before = object.clone();
            let flip_h = object.flip_h ^ state.overall_flip_h;
            let flip_v = object.flip_v ^ state.overall_flip_v;
            let resolved = if before.content_box.is_none() {
                state.pin_content_box(index)
            } else {
                state.resolved_content_box(index)
            };
            if let Some(mut content) = resolved {
                content.offset_x_mm += f64::from(delta.x) * if flip_h { -1.0 } else { 1.0 };
                content.offset_y_mm += f64::from(delta.y) * if flip_v { -1.0 } else { 1.0 };
                let mut candidate = before.clone();
                candidate.content_box = Some(content);
                match state.constrain_transform(index, &before, &mut candidate) {
                    Err(message) => state.status_message = message.into(),
                    Ok(clamped) => {
                        state.transform_feedback(
                            clamped,
                            candidate.layout.as_ref().is_some_and(|p| {
                                p.placement == ptouch_render::object_layout::Placement::Free
                            }),
                        );
                        if candidate != before
                            && let Err(message) = state.apply_object_edit(index, candidate)
                        {
                            state.status_message = message;
                        }
                    }
                }
            }
            return;
        }
        let drag = CanvasDrag {
            before: None,
            gap: false,
            scroll_offset: egui::Vec2::ZERO,
            reorder: None,
            element: index,
            start: egui::Pos2::ZERO,
            frame: object.frame.clone(),
            left_mm: state
                .element_rect_mm(index)
                .map_or(object.frame.x_mm, |r| r.0),
            pixels_per_mm: 1.0,
            resize: false,
            pointer_moved: false,
            flip_h: state.overall_flip_h,
            flip_v: state.overall_flip_v,
            rotation: None,
            content: None,
            font_size: None,
            font_styles: Vec::new(),
        };
        let frame = dragged_frame(
            &drag,
            delta,
            state.printable_height_mm(),
            Some(0.1),
            25.4 / f64::from(state.target_dpi()),
        );
        let mut candidate = state.elements[index].as_object().unwrap().clone();
        candidate.frame = frame;
        if let Err(message) = state.apply_object_edit(index, candidate) {
            state.status_message = message;
        }
    }
}

fn fit_zoom(original_size: egui::Vec2, canvas_size: egui::Vec2) -> f32 {
    let avail_x = (canvas_size.x
        - (PADDING * 2.0 + RULER_WIDTH + WIDTH_HANDLE_W + WIDTH_CALLOUT_W + 24.0))
        .max(160.0);
    let avail_y = (canvas_size.y
        - (PADDING * 2.0 + RULER_HEIGHT + TRACK_HEADER_H + ADD_BTN_H + 36.0))
        .max(84.0);
    (avail_x / original_size.x.max(1.0))
        .min(avail_y / original_size.y.max(1.0))
        .clamp(f32::EPSILON, 10.0)
}

fn screen_bounds(origin: egui::Pos2, zoom: f32, bound: &ElementBounds) -> egui::Rect {
    egui::Rect::from_min_size(
        origin + egui::vec2(bound.x as f32, bound.y as f32) * zoom,
        egui::vec2(bound.width as f32, bound.height as f32) * zoom,
    )
}

fn rect_quad(rect: egui::Rect) -> [egui::Pos2; 4] {
    [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ]
}

fn quad_center(quad: [egui::Pos2; 4]) -> egui::Pos2 {
    (quad[0].to_vec2() + quad[1].to_vec2() + quad[2].to_vec2() + quad[3].to_vec2()).to_pos2() / 4.0
}

fn rotation_handle(quad: [egui::Pos2; 4]) -> egui::Pos2 {
    quad[1] + (quad[1] - quad_center(quad)).normalized() * 16.0
}

fn quad_edge_distance(quad: [egui::Pos2; 4], point: egui::Pos2) -> f32 {
    (0..4)
        .map(|i| {
            let a = quad[i];
            let edge = quad[(i + 1) % 4] - a;
            let t = ((point - a).dot(edge) / edge.length_sq().max(f32::EPSILON)).clamp(0.0, 1.0);
            (a + edge * t).distance(point)
        })
        .fold(f32::INFINITY, f32::min)
}

fn quad_contains(quad: [egui::Pos2; 4], point: egui::Pos2) -> bool {
    let mut positive = false;
    let mut negative = false;
    for i in 0..4 {
        let edge = quad[(i + 1) % 4] - quad[i];
        let delta = point - quad[i];
        let cross = edge.x * delta.y - edge.y * delta.x;
        positive |= cross > 0.01;
        negative |= cross < -0.01;
    }
    !(positive && negative)
}

fn resize_cursor(direction: egui::Vec2) -> egui::CursorIcon {
    let sector = ((direction.angle().to_degrees().rem_euclid(180.0) + 22.5) / 45.0) as u32 % 4;
    match sector {
        0 => egui::CursorIcon::ResizeHorizontal,
        1 => egui::CursorIcon::ResizeNwSe,
        2 => egui::CursorIcon::ResizeVertical,
        _ => egui::CursorIcon::ResizeNeSw,
    }
}

fn dragged_content(
    drag: &CanvasDrag,
    content: &ContentDrag,
    delta: egui::Vec2,
    snap_step: Option<f64>,
    minimum: f64,
) -> ContentBox {
    let mut result = content.original.clone();
    let mut shift = delta;
    if drag.resize {
        // Project onto the object's own diagonal, preserving its aspect ratio
        // and anchoring its opposite corner, regardless of rotation/mirroring.
        let diagonal = content.corners[2] - content.corners[0];
        let mut scale = f64::from((diagonal + delta).dot(diagonal) / diagonal.length_sq().max(1.0));
        if snap_step.is_some() {
            scale = quantize_mm(result.width_mm * scale, snap_step) / result.width_mm;
        }
        scale = scale.clamp(
            (minimum / result.width_mm).max(minimum / result.height_mm),
            (10_000.0 / result.width_mm).min(10_000.0 / result.height_mm),
        );
        result.width_mm *= scale;
        result.height_mm *= scale;
        shift = diagonal * ((scale - 1.0) as f32 / 2.0);
    }
    let quantize = |value: f64| {
        if !drag.resize {
            quantize_mm(value, snap_step)
        } else {
            value
        }
    };
    result.offset_x_mm = quantize(
        result.offset_x_mm
            + f64::from(shift.x) / drag.pixels_per_mm * if drag.flip_h { -1.0 } else { 1.0 },
    );
    result.offset_y_mm = quantize(
        result.offset_y_mm
            + f64::from(shift.y) / drag.pixels_per_mm * if drag.flip_v { -1.0 } else { 1.0 },
    );
    result
}

/// Accumulate wrapped pointer steps so crossing ±180° and multiple turns are
/// continuous. Mirroring reverses the visible angular direction of content.
fn dragged_rotation(
    drag: &mut RotationDrag,
    pointer: egui::Pos2,
    center: egui::Pos2,
    snap: bool,
) -> Option<f32> {
    // Measure both pointer positions around the current frame center. Diagnostics
    // or window resizing can move the canvas during a gesture; a stationary
    // pointer must not rotate content when that happens.
    let previous = drag.last_pointer - center;
    let vector = pointer - center;
    drag.last_pointer = pointer;
    if vector.length_sq() < 16.0 || previous.length_sq() < 16.0 {
        return None;
    }
    let step = (vector.angle() - previous.angle() + std::f32::consts::PI)
        .rem_euclid(std::f32::consts::TAU)
        - std::f32::consts::PI;
    drag.accumulated += step.to_degrees();
    let value = drag.initial + drag.accumulated * if drag.reverse { -1.0 } else { 1.0 };
    Some(
        (if snap {
            (value / 15.0).round() * 15.0
        } else {
            value
        })
        .rem_euclid(360.0),
    )
}

struct RulerTick {
    screen: f32,
    mm: f32,
    major: bool,
}

/// Use original raster coordinates, even if the preview texture was reduced.
fn ruler_ticks(
    visible_start: f32,
    visible_end: f32,
    origin: f32,
    length: f32,
    pixels_per_mm: f32,
    label_spacing: f32,
) -> (f32, Vec<RulerTick>) {
    let step = ruler_step(pixels_per_mm * 55.0 / label_spacing);
    let minor = step / 5.0;
    let start = (((visible_start - origin) / pixels_per_mm / minor).floor() as i64).max(0);
    let end = (((visible_end.min(origin + length) - origin) / pixels_per_mm / minor).ceil() as i64)
        .max(-1);
    let ticks = (start..=end)
        .filter_map(|tick| {
            let mm = tick as f32 * minor;
            let screen = origin + mm * pixels_per_mm;
            (screen >= visible_start && screen <= visible_end && screen <= origin + length + 0.01)
                .then_some(RulerTick {
                    screen,
                    mm,
                    major: tick % 5 == 0,
                })
        })
        .collect();
    (step, ticks)
}

fn draw_rulers(
    painter: &egui::Painter,
    canvas: egui::Rect,
    viewport: egui::Rect,
    label: egui::Rect,
    printable: egui::Rect,
    dpi: u16,
    zoom: f32,
) {
    let pixels_per_mm = f32::from(dpi) / 25.4 * zoom;
    let color = crate::theme::TEXT_SECONDARY;
    let font = egui::FontId::monospace(11.0);
    // Fixed gutters stay visible while the label scrolls in either direction.
    // Only tick coordinates follow the scrolled label's original pixel origin.
    let x_band = egui::Rect::from_min_max(
        egui::pos2(viewport.left(), canvas.top()),
        egui::pos2(viewport.right(), viewport.top()),
    );
    let y_band = egui::Rect::from_min_max(
        egui::pos2(canvas.left(), viewport.top()),
        egui::pos2(viewport.left(), viewport.bottom()),
    );
    let corner_band = egui::Rect::from_min_max(canvas.min, viewport.min);
    painter.rect_filled(x_band, 0.0, crate::theme::RULER_BG);
    painter.rect_filled(y_band, 0.0, crate::theme::RULER_BG);
    painter.rect_filled(corner_band, 0.0, crate::theme::RULER_BG);
    let x_painter = painter.with_clip_rect(painter.clip_rect().intersect(x_band));
    let y_painter = painter.with_clip_rect(painter.clip_rect().intersect(y_band));
    y_painter.rect_filled(
        egui::Rect::from_min_max(
            egui::pos2(y_band.left(), label.top()),
            egui::pos2(y_band.right(), label.bottom()),
        ),
        0.0,
        crate::theme::RULER_TAPE_BG,
    );
    y_painter.rect_filled(
        egui::Rect::from_min_max(
            egui::pos2(y_band.left(), printable.top()),
            egui::pos2(y_band.right(), printable.bottom()),
        ),
        0.0,
        crate::theme::RULER_PRINTABLE_BG,
    );
    let text = |mm: f32, step: f32| {
        if step < 1.0 {
            format!("{mm:.1}")
        } else {
            format!("{mm:.0}")
        }
    };
    let x_baseline = viewport.top() - 3.0;
    let y_baseline = viewport.left() - 3.0;
    let (x_step, x_ticks) = ruler_ticks(
        viewport.left(),
        viewport.right(),
        label.left(),
        label.width(),
        pixels_per_mm,
        55.0,
    );
    for tick in x_ticks {
        x_painter.line_segment(
            [
                egui::pos2(tick.screen, x_baseline),
                egui::pos2(tick.screen, x_baseline - if tick.major { 9.0 } else { 4.0 }),
            ],
            egui::Stroke::new(1.0, color),
        );
        if tick.major {
            x_painter.text(
                egui::pos2(tick.screen, x_baseline - 11.0),
                egui::Align2::CENTER_BOTTOM,
                text(tick.mm, x_step),
                font.clone(),
                color,
            );
        }
    }
    if label.right() > viewport.left() && label.left() < viewport.right() {
        x_painter.line_segment(
            [
                egui::pos2(label.left().max(viewport.left()), x_baseline),
                egui::pos2(label.right().min(viewport.right()), x_baseline),
            ],
            egui::Stroke::new(1.0, color),
        );
    }
    let (y_step, y_ticks) = ruler_ticks(
        viewport.top(),
        viewport.bottom(),
        label.top(),
        label.height(),
        pixels_per_mm,
        28.0,
    );
    let end_visible = label.bottom() >= viewport.top() && label.bottom() + 7.0 <= viewport.bottom();
    for tick in y_ticks {
        y_painter.line_segment(
            [
                egui::pos2(y_baseline, tick.screen),
                egui::pos2(y_baseline - if tick.major { 9.0 } else { 4.0 }, tick.screen),
            ],
            egui::Stroke::new(1.0, color),
        );
        if tick.major && (!end_visible || label.bottom() - tick.screen > 17.0) {
            y_painter.text(
                egui::pos2(y_baseline - 12.0, tick.screen),
                egui::Align2::RIGHT_CENTER,
                text(tick.mm, y_step),
                font.clone(),
                color,
            );
        }
    }
    if label.bottom() > viewport.top() && label.top() < viewport.bottom() {
        y_painter.line_segment(
            [
                egui::pos2(y_baseline, label.top().max(viewport.top())),
                egui::pos2(y_baseline, label.bottom().min(viewport.bottom())),
            ],
            egui::Stroke::new(1.0, color),
        );
    }
    if end_visible {
        y_painter.line_segment(
            [
                egui::pos2(y_baseline, label.bottom()),
                egui::pos2(y_baseline - 9.0, label.bottom()),
            ],
            egui::Stroke::new(1.0, color),
        );
        y_painter.text(
            egui::pos2(y_baseline - 12.0, label.bottom()),
            egui::Align2::RIGHT_CENTER,
            format!("{:.2}", label.height() / pixels_per_mm),
            font.clone(),
            color,
        );
    }
    painter.text(
        egui::pos2(
            canvas.left() + RULER_WIDTH / 2.0,
            canvas.top() + RULER_HEIGHT / 2.0,
        ),
        egui::Align2::CENTER_CENTER,
        "mm",
        font,
        color,
    );
}

/// Keep numbers legible at every zoom, including very long labels in Fit mode.
fn ruler_step(pixels_per_mm: f32) -> f32 {
    let desired = 55.0 / pixels_per_mm;
    let base = 10.0_f32.powf(desired.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|multiple| multiple * base)
        .find(|step| *step >= desired)
        .unwrap_or(base * 10.0)
}

/// Paint the live blinking text cursor directly on the active label canvas
/// (and gray placeholder ghost text when a newly added text box is still empty).
fn paint_active_text_cursor_and_ghost(
    ui: &egui::Ui,
    painter: &egui::Painter,
    state: &mut AppState,
    label_rect: egui::Rect,
    ppm: f32,
) {
    let Some(sel_idx) = state.selected_element else {
        return;
    };
    let Some(element) = state.elements.get(sel_idx).cloned() else {
        return;
    };
    let (
        content,
        align,
        line_spacing,
        styles,
        base_pt,
        rotation_deg,
        obj_flip_h,
        obj_flip_v,
        frame_rect_opt,
    ) = match &element {
        ptouch_render::document::LabelElement::Object(obj) => {
            let ptouch_render::document::ObjectContent::Text {
                content,
                font_size,
                align,
                line_spacing,
                styles,
                ..
            } = &obj.content
            else {
                return;
            };
            let (margin_l, _) = state.effective_margins_mm();
            let px_per_mm = ppm * state.zoom;
            let fx = label_rect.left() + ((obj.frame.x_mm + margin_l) as f32) * px_per_mm;
            let fy = label_rect.top() + (obj.frame.y_mm as f32) * px_per_mm;
            let fw = ((obj.frame.width_mm.max(4.0)) as f32) * px_per_mm;
            let fh = ((obj.frame.height_mm.max(4.0)) as f32) * px_per_mm;
            let rect = egui::Rect::from_min_size(egui::pos2(fx, fy), egui::vec2(fw, fh))
                .intersect(label_rect);
            (
                content.as_str(),
                *align,
                *line_spacing,
                styles.as_slice(),
                font_size.unwrap_or(12.0),
                obj.rotation,
                obj.flip_h,
                obj.flip_v,
                Some(rect),
            )
        }
        ptouch_render::document::LabelElement::Text {
            content,
            font_size,
            align,
            rotation,
            flip_h,
            flip_v,
            ..
        } => (
            content.as_str(),
            *align,
            1.2_f32,
            &[][..],
            font_size.unwrap_or(12.0),
            *rotation,
            *flip_h,
            *flip_v,
            Some(label_rect.shrink(4.0)),
        ),
        _ => return,
    };

    let now = ui.input(|i| i.time);
    let caret_visible = ((now * 2.0) as i64) % 2 == 0;
    let is_editing = ui.ctx().text_edit_focused() || content.is_empty();
    if is_editing {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(450));
    }

    if content.is_empty() {
        // `preview_bounds` is already in `preview_render_dpi()` pixel coordinates
        // matching `label_rect` (no extra stretch_y factor).
        let resolved_bound_rect = state
            .preview_bounds
            .iter()
            .find(|b| b.element_index == sel_idx)
            .map(|b| {
                egui::Rect::from_min_size(
                    label_rect.min + egui::vec2(b.x as f32 * state.zoom, b.y as f32 * state.zoom),
                    egui::vec2(
                        (b.width as f32 * state.zoom).max(2.0),
                        (b.height as f32 * state.zoom).max(4.0),
                    ),
                )
            });
        let Some(box_rect) = resolved_bound_rect.or(frame_rect_opt) else {
            return;
        };
        if box_rect.width() < 1.0 || box_rect.height() < 2.0 {
            return;
        }
        // Only paint a fallback frame when no rendered preview exists yet;
        // otherwise the canvas selection overlay already paints the exact dashed box.
        if state.preview_bitmap.is_none() {
            painter.rect_stroke(
                box_rect,
                2.0,
                egui::Stroke::new(1.5, crate::theme::ACCENT),
                egui::StrokeKind::Inside,
            );
        }
        let ghost_size = (box_rect.height() * 0.42).clamp(11.0, 24.0);
        let pad_x = 4.0_f32;
        let (align2, text_pos, caret_x) = match align {
            ptouch_render::text::TextAlign::Left => (
                egui::Align2::LEFT_CENTER,
                egui::pos2(box_rect.left() + pad_x + 4.0, box_rect.center().y),
                box_rect.left() + pad_x,
            ),
            ptouch_render::text::TextAlign::Center => (
                egui::Align2::CENTER_CENTER,
                box_rect.center(),
                box_rect.center().x,
            ),
            ptouch_render::text::TextAlign::Right => (
                egui::Align2::RIGHT_CENTER,
                egui::pos2(box_rect.right() - pad_x - 4.0, box_rect.center().y),
                box_rect.right() - pad_x,
            ),
        };
        // Clip ghost text to the full printable label strip so it never truncates
        // inside a narrow auto-sized empty text frame.
        painter.with_clip_rect(label_rect).text(
            text_pos,
            align2,
            "Type label text…",
            egui::FontId::proportional(ghost_size),
            egui::Color32::from_gray(155),
        );
        if caret_visible {
            let cy_pad = (box_rect.height() * 0.16).clamp(2.0, 10.0);
            painter.line_segment(
                [
                    egui::pos2(caret_x, box_rect.top() + cy_pad),
                    egui::pos2(caret_x, box_rect.bottom() - cy_pad),
                ],
                egui::Stroke::new(2.0, crate::theme::ACCENT),
            );
        }
        return;
    }

    // Only draw the live blinking cursor over non-empty text while the text
    // editor is focused (or cursor state is actively tracked for this element).
    let Some((_, _, cursor_char)) = state
        .active_text_cursor
        .filter(|(idx, _, _)| *idx == sel_idx)
    else {
        return;
    };
    if !ui.ctx().text_edit_focused() {
        return;
    }

    // `preview_content_bounds` and `preview_bounds` are already in
    // `preview_render_dpi()` pixel coordinates matching `label_rect`.
    let quad_opt: Option<[egui::Pos2; 4]> = state
        .preview_content_bounds
        .iter()
        .find(|b| b.element_index == sel_idx)
        .map(|g| {
            g.corners
                .map(|[cx, cy]| label_rect.min + egui::vec2(cx * state.zoom, cy * state.zoom))
        })
        .or_else(|| {
            state
                .preview_bounds
                .iter()
                .find(|b| b.element_index == sel_idx)
                .map(|b| {
                    let r = egui::Rect::from_min_size(
                        label_rect.min
                            + egui::vec2(b.x as f32 * state.zoom, b.y as f32 * state.zoom),
                        egui::vec2(
                            (b.width as f32 * state.zoom).max(2.0),
                            (b.height as f32 * state.zoom).max(4.0),
                        ),
                    );
                    [
                        r.left_top(),
                        r.right_top(),
                        r.right_bottom(),
                        r.left_bottom(),
                    ]
                })
        });
    let Some(quad) = quad_opt else {
        return;
    };

    #[derive(Clone)]
    struct CachedCaret {
        key: (u64, usize, usize, String),
        frac: Option<(f32, f32, f32)>,
    }
    let cache_id = egui::Id::new("ptouch_canvas_text_caret_cache");
    let key = (
        state.edit_revision,
        sel_idx,
        cursor_char,
        state.font_name.clone(),
    );
    let frac = if let Some(cached) = ui
        .ctx()
        .data(|d| d.get_temp::<CachedCaret>(cache_id))
        .filter(|c| c.key == key)
    {
        cached.frac
    } else {
        let renderer = state
            .scene_measurement_renderer
            .get_or_insert_with(ptouch_render::text::TextRenderer::new);
        let measured = renderer.measure_cursor_fraction(
            content,
            &state.font_name,
            align,
            line_spacing,
            styles,
            base_pt,
            cursor_char,
        );
        ui.ctx().data_mut(|d| {
            d.insert_temp(
                cache_id,
                CachedCaret {
                    key,
                    frac: measured,
                },
            );
        });
        measured
    };

    let Some((raw_xf, raw_y0, raw_y1)) = frac else {
        return;
    };
    if !caret_visible {
        return;
    }

    let flip_h = obj_flip_h ^ state.overall_flip_h;
    let flip_v = obj_flip_v ^ state.overall_flip_v;
    let xf = if flip_h { 1.0 - raw_xf } else { raw_xf };
    let (y0, y1) = if flip_v {
        (1.0 - raw_y1, 1.0 - raw_y0)
    } else {
        (raw_y0, raw_y1)
    };

    // Bilinear interpolation inside the quad [TL, TR, BR, BL] handles rotation naturally.
    let lerp2 = |a: egui::Pos2, b: egui::Pos2, t: f32| {
        egui::pos2(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
    };
    let top = lerp2(quad[0], quad[1], xf);
    let bot = lerp2(quad[3], quad[2], xf);
    let p0 = lerp2(top, bot, y0);
    let p1 = lerp2(top, bot, y1);
    let _ = rotation_deg;
    painter.line_segment([p0, p1], egui::Stroke::new(2.2, crate::theme::ACCENT));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thin_printed_lines_get_mouse_slop_without_expanding_their_geometry() {
        let paper = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 200.0));
        let bounds = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(80.0, 1.0));
        let mut geometry = [CanvasGeometry {
            element: 0,
            slot: bounds,
            object: Some(rect_quad(bounds)),
            line: true,
            has_slot: false,
            relative: false,
        }];
        let near = egui::pos2(140.0, 104.0);
        assert!(canvas_hit(near, paper, paper, &geometry, None, true, false).is_some());
        assert!(
            canvas_hit(
                egui::pos2(140.0, 106.0),
                paper,
                paper,
                &geometry,
                None,
                true,
                false
            )
            .is_none()
        );
        assert_eq!(geometry[0].object.unwrap(), rect_quad(bounds));
        geometry[0].line = false;
        assert!(canvas_hit(near, paper, paper, &geometry, None, true, false).is_none());
    }

    #[test]
    fn blank_layout_bands_never_implicitly_select_a_second_target() {
        let rect = |x, y, w, h| egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h));
        let geometry = vec![
            CanvasGeometry {
                line: false,
                element: 0,
                slot: rect(10.0, 10.0, 40.0, 20.0),
                object: Some([
                    egui::pos2(30.0, 10.0),
                    egui::pos2(50.0, 30.0),
                    egui::pos2(30.0, 50.0),
                    egui::pos2(10.0, 30.0),
                ]),
                has_slot: true,
                relative: false,
            },
            CanvasGeometry {
                line: false,
                element: 1,
                slot: rect(10.0, 60.0, 40.0, 20.0),
                object: None,
                has_slot: true,
                relative: false,
            },
            CanvasGeometry {
                line: false,
                element: 2,
                slot: rect(10.0, 60.0, 40.0, 20.0),
                object: None,
                has_slot: true,
                relative: false,
            },
        ];
        let paper = rect(0.0, 0.0, 100.0, 100.0);
        let hit = |x, y| {
            canvas_hit(
                egui::pos2(x, y),
                paper,
                paper.expand(20.0),
                &geometry,
                None,
                true,
                false,
            )
            .map(|h| h.target)
        };
        let target = |element, edit| Some(CanvasTarget { element, edit });
        assert_eq!(hit(30.0, 40.0), target(0, CanvasEditTarget::Content)); // content beyond slot
        assert_eq!(hit(11.0, 11.0), None); // outside rotated quad
        assert_eq!(hit(30.0, 95.0), None); // X band, not full rectangle
        assert_eq!(hit(11.0, 45.0), None); // nearest tie, reverse order
        assert_eq!(hit(30.0, 105.0), None); // gray workspace
        assert_eq!(hit(70.0, 20.0), None);
        let selected = CanvasTarget {
            element: 0,
            edit: CanvasEditTarget::Content,
        };
        let circle = rotation_handle(geometry[0].object.unwrap());
        let handle = canvas_hit(
            circle,
            paper,
            paper.expand(20.0),
            &geometry,
            Some(selected),
            true,
            false,
        )
        .unwrap();
        assert_eq!(handle.action, CanvasAction::Rotate);
        assert_eq!(handle.target, selected);
        assert!(
            canvas_hit(
                circle,
                paper,
                rect(70.0, 70.0, 20.0, 20.0),
                &geometry,
                Some(selected),
                true,
                false
            )
            .is_none()
        );
    }

    #[test]
    fn selected_slot_border_remains_draggable_when_object_covers_it() {
        let rect = egui::Rect::from_min_max(egui::pos2(10.0, 10.0), egui::pos2(90.0, 90.0));
        let geometry = [CanvasGeometry {
            line: false,
            element: 0,
            slot: rect,
            object: Some(rect_quad(rect)),
            has_slot: true,
            relative: false,
        }];
        let selected = CanvasTarget {
            element: 0,
            edit: CanvasEditTarget::Slot,
        };
        let paper = rect.expand(10.0);
        let hit = |pos, selected| {
            canvas_hit(pos, paper, paper, &geometry, selected, true, false).unwrap()
        };
        assert_eq!(hit(rect.left_center(), Some(selected)).target, selected);
        assert_eq!(
            hit(rect.center(), Some(selected)).target.edit,
            CanvasEditTarget::Slot
        );
        assert_eq!(
            hit(rect.left_center(), None).target.edit,
            CanvasEditTarget::Content
        );
        assert_eq!(
            hit(rect.right_bottom(), Some(selected)).action,
            CanvasAction::Resize
        );
    }

    #[test]
    fn selected_object_border_keeps_lower_overlapping_objects_accessible() {
        let rect = egui::Rect::from_min_max(egui::pos2(10.0, 10.0), egui::pos2(90.0, 90.0));
        let geometry: Vec<_> = (0..2)
            .map(|element| CanvasGeometry {
                line: false,
                element,
                slot: rect,
                object: Some(rect_quad(rect)),
                has_slot: true,
                relative: false,
            })
            .collect();
        let selected = CanvasTarget {
            element: 0,
            edit: CanvasEditTarget::Content,
        };
        let paper = rect.expand(20.0);
        let hit =
            |pos| canvas_hit(pos, paper, paper, &geometry, Some(selected), true, false).unwrap();
        assert_eq!(hit(rect.left_center()).target, selected);
        assert_eq!(hit(rect.center()).target.element, 1);
        assert_eq!(
            hit(rotation_handle(rect_quad(rect))).action,
            CanvasAction::Rotate
        );
        assert_eq!(hit(rect.right_bottom()).action, CanvasAction::Resize);
    }

    #[test]
    fn hover_and_fast_click_do_not_pin_legacy_objects_or_change_keyboard_target() {
        let context = egui::Context::default();
        let mut state = canvas_fixture(&context, false, 0);
        state.elements[0].as_object_mut().unwrap().content_box = None;
        state.document_version = 3;
        state.needs_rerender = false;
        state.selected_element = None;
        let before = state.document().to_toml_string().unwrap();
        let idle = canvas_event(&context, &mut state, vec![]);
        assert!(
            !idle
                .shapes
                .iter()
                .any(|s| matches!(s.shape, egui::Shape::Vec(_)))
        );
        // Use rendered geometry with the actual paper origin from the output image.
        let paper = idle
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                    Some(mesh.calc_bounds())
                }
                _ => None,
            })
            .unwrap();
        let g = &state.preview_content_bounds[0];
        let quad = g
            .corners
            .map(|p| paper.min + egui::vec2(p[0], p[1]) * state.zoom);
        let center = quad_center(quad);
        let hover = canvas_event(
            &context,
            &mut state,
            vec![egui::Event::PointerMoved(center)],
        );
        assert_eq!(
            state.canvas_hover_target,
            Some(CanvasTarget {
                element: 0,
                edit: CanvasEditTarget::Content
            })
        );
        assert_eq!(state.selected_element, None);
        assert!(
            !hover
                .shapes
                .iter()
                .any(|s| matches!(&s.shape,egui::Shape::Circle(c) if c.radius==ROTATE_RADIUS))
        );
        assert_eq!(state.document().to_toml_string().unwrap(), before);
        canvas_event(
            &context,
            &mut state,
            vec![pointer_button(center, true), pointer_button(center, false)],
        );
        assert_eq!(state.selected_element, Some(0));
        assert_eq!(state.document().to_toml_string().unwrap(), before);
        assert!(!state.needs_rerender);
        let blank = paper.max + egui::vec2(15.0, 15.0);
        canvas_event(
            &context,
            &mut state,
            vec![
                egui::Event::PointerMoved(blank),
                pointer_button(blank, true),
                pointer_button(blank, false),
            ],
        );
        assert_eq!(state.selected_element, None);
        assert_eq!(state.document().to_toml_string().unwrap(), before);
    }

    #[test]
    fn slot_press_stays_slot_across_object_and_empty_preview_clears_drag() {
        let context = egui::Context::default();
        let mut state = canvas_fixture(&context, false, 0);
        state.canvas_edit_target = CanvasEditTarget::Slot;
        let output = canvas_event(&context, &mut state, vec![]);
        let slot = selected_slot(&output);
        let start = slot.left_center();
        let content = state.elements[0].as_object().unwrap().content_box.clone();
        canvas_event(
            &context,
            &mut state,
            vec![
                egui::Event::PointerMoved(start),
                pointer_button(start, true),
            ],
        );
        let end = slot.center();
        canvas_event(&context, &mut state, vec![egui::Event::PointerMoved(end)]);
        assert_eq!(
            state.canvas_drag_target,
            Some(CanvasTarget {
                element: 0,
                edit: CanvasEditTarget::Slot
            })
        );
        assert_eq!(state.elements[0].as_object().unwrap().content_box, content);
        assert!(state.elements[0].as_object().unwrap().frame.x_mm > 5.0);
        state.preview_content_bounds.clear();
        state.preview_bitmap = None;
        state.preview_texture = None;
        canvas_event(&context, &mut state, vec![pointer_button(end, false)]);
        assert_eq!(state.canvas_drag_target, None);
        assert_eq!(state.canvas_hover_target, None);
    }

    #[test]
    fn held_sequence_drag_restores_legacy_spacing_and_keeps_attached_host_selected() {
        use ptouch_render::document::{LabelElement, LabelObject};
        use ptouch_render::object_layout::{LayoutOptions, Placement, WidthSizing};
        let context = egui::Context::default();
        let mut state = AppState {
            document_version: 12,
            zoom_fit: false,
            zoom: 2.0,
            ..Default::default()
        };
        for i in 0..3 {
            let mut object = LabelObject::text(
                format!("P{i}"),
                TextBox {
                    width_mm: 14.5,
                    height_mm: 8.0,
                    position: if i == 0 {
                        PositionMode::Absolute
                    } else {
                        PositionMode::Relative
                    },
                    gap_mm: [0.0, 2.8, 3.1][i],
                    ..Default::default()
                },
            );
            object.sequence = Some(1);
            object.content_box = Some(ContentBox {
                width_mm: 8.0,
                height_mm: 6.0,
                offset_x_mm: 0.0,
                offset_y_mm: 0.0,
            });
            object.layout = Some(LayoutOptions {
                placement: Placement::Flow,
                width: WidthSizing::Fixed,
                constrain: false,
                padding_mm: 0.0,
            });
            state.elements.push(LabelElement::Object(object));
        }
        assert!(state.add_overlay_text(0));
        assert!(state.add_overlay_text(1));
        state.select_canvas_target(Some(CanvasTarget {
            element: 0,
            edit: CanvasEditTarget::Slot,
        }));
        render_fixture(&context, &mut state);
        let before = state.document();
        let id = state.elements[0]
            .as_object()
            .unwrap()
            .scene
            .as_ref()
            .unwrap()
            .id;
        let output = canvas_event(&context, &mut state, vec![]);
        let quad = selected_quad(&output);
        let start = (quad[0] + quad[3].to_vec2()) / 2.0;
        canvas_event(
            &context,
            &mut state,
            vec![
                egui::Event::PointerMoved(start),
                pointer_button(start, true),
            ],
        );
        for offset in [610.0, 350.0, 0.0, 610.0] {
            let end = start + egui::vec2(offset, 0.0);
            canvas_event(&context, &mut state, vec![egui::Event::PointerMoved(end)]);
            let selected = state.selected_element.unwrap();
            assert_eq!(
                state.elements[selected]
                    .as_object()
                    .unwrap()
                    .scene
                    .as_ref()
                    .unwrap()
                    .id,
                id
            );
            if offset == 0.0 {
                assert_eq!(state.document(), before);
            } else {
                assert_eq!(state.document().version, 13);
                assert_eq!(
                    state.elements[selected].as_object().unwrap().frame.gap_mm,
                    2.8
                );
            }
            render_fixture(&context, &mut state);
        }
        let end = start + egui::vec2(610.0, 0.0);
        canvas_event(&context, &mut state, vec![pointer_button(end, false)]);
        assert!(state.canvas_drag_target.is_none());
    }

    #[test]
    fn holding_without_moving_never_pins_or_quantizes_but_later_motion_works() {
        for slot in [false, true] {
            for legacy in [false, true] {
                let context = egui::Context::default();
                let mut state = canvas_fixture(&context, false, 0);
                let object = state.elements[0].as_object_mut().unwrap();
                object.frame.x_mm = 5.123;
                if legacy {
                    object.content_box = None;
                    state.document_version = 3;
                } else {
                    object.content_box.as_mut().unwrap().offset_x_mm = 0.123;
                }
                state.canvas_edit_target = if slot {
                    CanvasEditTarget::Slot
                } else {
                    CanvasEditTarget::Content
                };
                state.needs_rerender = false;
                let before = state.document().to_toml_string().unwrap();
                let output = canvas_event(&context, &mut state, vec![]);
                let quad = selected_quad(&output);
                let start = if slot {
                    (quad[0] + quad[3].to_vec2()) / 2.0
                } else {
                    quad_center(quad)
                };
                canvas_event(
                    &context,
                    &mut state,
                    vec![
                        egui::Event::PointerMoved(start),
                        pointer_button(start, true),
                    ],
                );
                let time = context.input(|i| i.time) + 2.0;
                let _ = context.run_ui(
                    egui::RawInput {
                        time: Some(time),
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(800.0, 600.0),
                        )),
                        ..Default::default()
                    },
                    |ui| show_canvas(ui, &mut state),
                );
                assert_eq!(state.document().to_toml_string().unwrap(), before);
                assert!(!state.needs_rerender);
                canvas_event(
                    &context,
                    &mut state,
                    vec![egui::Event::PointerMoved(start + egui::vec2(20.0, 0.0))],
                );
                assert_ne!(state.document().to_toml_string().unwrap(), before);
                assert!(state.needs_rerender);
            }
        }
    }

    #[test]
    fn pending_press_keeps_fit_scale_when_properties_panel_changes_width() {
        let context = egui::Context::default();
        let mut state = canvas_fixture(&context, false, 0);
        state.zoom_fit = true;
        let output = canvas_event(&context, &mut state, vec![]);
        let quad = selected_quad(&output);
        let start = quad_center(quad);
        canvas_event(
            &context,
            &mut state,
            vec![
                egui::Event::PointerMoved(start),
                pointer_button(start, true),
            ],
        );
        let zoom = state.zoom;
        let _ = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(700.0, 600.0),
                )),
                ..Default::default()
            },
            |ui| show_canvas(ui, &mut state),
        );
        assert_eq!(state.zoom, zoom);
    }

    #[test]
    fn clipping_long_dashed_edges_is_bounded_by_visible_viewport() {
        let clip = egui::Rect::from_min_max(egui::pos2(10.0, 10.0), egui::pos2(110.0, 110.0));
        let line = clipped_segment(
            egui::pos2(-1_000_000.0, 50.0),
            egui::pos2(1_000_000.0, 50.0),
            clip,
        )
        .unwrap();
        assert!((line[1] - line[0]).length() <= 101.0);
        assert!(
            clipped_segment(
                egui::pos2(-1_000_000.0, 0.0),
                egui::pos2(1_000_000.0, 0.0),
                clip
            )
            .is_none()
        );
    }

    fn drag(frame: TextBox, left_mm: f64) -> CanvasDrag {
        CanvasDrag {
            before: None,
            gap: false,
            scroll_offset: egui::Vec2::ZERO,
            reorder: None,
            element: 0,
            start: egui::Pos2::ZERO,
            frame,
            left_mm,
            pixels_per_mm: 20.0,
            resize: false,
            pointer_moved: false,
            flip_h: false,
            flip_v: false,
            rotation: None,
            content: None,
            font_size: None,
            font_styles: Vec::new(),
        }
    }

    fn canvas_event(
        context: &egui::Context,
        state: &mut AppState,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        if !state.preview_content_bounds.is_empty() {
            render_fixture(context, state);
        }
        let mut output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                events,
                ..Default::default()
            },
            |ui| show_canvas(ui, state),
        );
        output.textures_delta.clear();
        output
    }

    fn render_fixture(context: &egui::Context, state: &mut AppState) {
        thread_local! {
            static RENDERER: std::cell::RefCell<ptouch_render::text::TextRenderer> =
                std::cell::RefCell::new(ptouch_render::text::TextRenderer::new());
        }
        let rendered = RENDERER.with(|renderer| {
            ptouch_render::document::render_document(
                &state.document(),
                state.tape_width_px,
                state.target_dpi(),
                &mut renderer.borrow_mut(),
            )
            .unwrap()
        });
        state.preview_bounds = rendered.bounds;
        state.preview_content_bounds = rendered.content_bounds;
        state.preview_bitmap = rendered.bitmap;
        let bitmap = state.preview_bitmap.as_ref().unwrap().to_rgba_image();
        state.preview_texture = Some(context.load_texture(
            "gesture_fixture",
            egui::ColorImage::from_rgba_unmultiplied(
                [bitmap.width() as usize, bitmap.height() as usize],
                bitmap.as_raw(),
            ),
            Default::default(),
        ));
    }

    #[test]
    fn equal_physical_boxes_share_edit_edges_despite_raster_rounding() {
        use ptouch_render::document::{LabelElement, LabelObject};
        for dpi in [180, 360] {
            for mirrors in 0..16 {
                let context = egui::Context::default();
                let mut object = LabelObject::text(
                    "PORT",
                    TextBox {
                        x_mm: 17.3,
                        y_mm: 0.0,
                        width_mm: 14.5,
                        height_mm: 10.0,
                        ..Default::default()
                    },
                );
                object.content_box = Some(ContentBox {
                    width_mm: 14.5,
                    height_mm: 10.0,
                    offset_x_mm: 0.0,
                    offset_y_mm: 0.0,
                });
                object.flip_h = mirrors & 1 != 0;
                object.flip_v = mirrors & 2 != 0;
                let mut state = AppState {
                    document_version: 4,
                    design_dpi: dpi,
                    tape_width_px: if dpi == 180 { 76 } else { 150 },
                    elements: vec![LabelElement::Object(object)],
                    overall_flip_h: mirrors & 4 != 0,
                    overall_flip_v: mirrors & 8 != 0,
                    zoom: 6.4,
                    ..Default::default()
                };
                render_fixture(&context, &mut state);
                let geometry =
                    editing_geometry(&state, egui::pos2(100.0, 60.0), &state.preview_bounds[0])
                        .unwrap();
                let content = geometry.object.unwrap();
                let slot = rect_quad(geometry.slot);
                for edge in 0..4 {
                    assert!(
                        (0..4).any(|i| same_edge(
                            content[edge],
                            content[(edge + 1) % 4],
                            slot[i],
                            slot[(i + 1) % 4]
                        )),
                        "dpi={dpi}, mirrors={mirrors}"
                    );
                }
                // A genuinely narrower object must remain distinguishable.
                state.elements[0]
                    .as_object_mut()
                    .unwrap()
                    .content_box
                    .as_mut()
                    .unwrap()
                    .width_mm = 14.0;
                let narrower =
                    editing_geometry(&state, egui::Pos2::ZERO, &state.preview_bounds[0]).unwrap();
                assert!(
                    narrower
                        .object
                        .unwrap()
                        .iter()
                        .all(|p| p.x > narrower.slot.left() && p.x < narrower.slot.right())
                );
            }
        }
    }

    fn canvas_fixture(context: &egui::Context, image: bool, mirrors: u8) -> AppState {
        use ptouch_render::document::{LabelElement, LabelObject};
        let frame = TextBox {
            x_mm: 5.0,
            y_mm: 1.0,
            width_mm: 10.0,
            height_mm: 4.0,
            ..TextBox::default()
        };
        let mut object = if image {
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
                8,
                8,
                image::Rgba([0, 0, 0, 255]),
            ))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
            LabelObject::image_from_bytes(None, bytes.into_inner(), frame)
        } else {
            LabelObject::text("PORT 1", frame)
        };
        object.content_box = Some(ContentBox {
            width_mm: 7.0,
            height_mm: 3.0,
            offset_x_mm: 0.0,
            offset_y_mm: 1.0,
        });
        object.rotation = 30.0;
        object.flip_h = mirrors & 1 != 0;
        object.flip_v = mirrors & 2 != 0;
        let mut state = AppState {
            zoom_fit: false,
            zoom: 2.0,
            overall_flip_h: mirrors & 4 != 0,
            overall_flip_v: mirrors & 8 != 0,
            elements: vec![LabelElement::Object(object)],
            selected_element: Some(0),
            ..AppState::default()
        };
        render_fixture(context, &mut state);
        state
    }

    fn selected_quad(output: &egui::FullOutput) -> [egui::Pos2; 4] {
        output
            .shapes
            .iter()
            .find_map(|shape| {
                let egui::Shape::Vec(edges) = &shape.shape else {
                    return None;
                };
                let corners: Option<Vec<_>> = edges
                    .iter()
                    .map(|edge| {
                        let egui::Shape::Vec(dashes) = edge else {
                            return None;
                        };
                        match dashes.first()? {
                            egui::Shape::LineSegment { points, stroke }
                                if (stroke.color == egui::Color32::from_rgb(0, 90, 190)
                                    || stroke.color == egui::Color32::from_rgb(205, 115, 0))
                                    && stroke.width == 2.0 =>
                            {
                                Some(points[0])
                            }
                            _ => None,
                        }
                    })
                    .collect();
                corners?.try_into().ok()
            })
            .unwrap()
    }

    fn selected_quad_and_circle(output: &egui::FullOutput) -> ([egui::Pos2; 4], egui::Pos2) {
        let circle = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Circle(c)
                    if c.stroke.color == egui::Color32::from_rgb(0, 90, 190)
                        && c.radius == ROTATE_RADIUS =>
                {
                    Some(c.center)
                }
                _ => None,
            })
            .unwrap();
        (selected_quad(output), circle)
    }

    fn selected_slot(output: &egui::FullOutput) -> egui::Rect {
        let quad = selected_quad(output);
        egui::Rect::from_min_max(quad[0], quad[2])
    }

    fn pointer_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    #[test]
    fn round_handle_rotates_text_and_images_with_mirrors_and_release_position() {
        for image in [false, true] {
            for mirrors in [0_u8, 1, 2, 3, 8, 9, 10, 11] {
                let context = egui::Context::default();
                let mut state = canvas_fixture(&context, image, mirrors);
                let original = state.elements[0].as_object().unwrap().frame.clone();
                let original_content = state.elements[0].as_object().unwrap().content_box.clone();
                let output = canvas_event(&context, &mut state, vec![]);
                let (frame, circle) = selected_quad_and_circle(&output);
                // Clicking an external handle must not trigger blank-canvas deselection.
                canvas_event(
                    &context,
                    &mut state,
                    vec![
                        egui::Event::PointerMoved(circle),
                        pointer_button(circle, true),
                    ],
                );
                canvas_event(&context, &mut state, vec![pointer_button(circle, false)]);
                assert_eq!(state.selected_element, Some(0));
                canvas_event(&context, &mut state, vec![pointer_button(circle, true)]);
                let vector = circle - quad_center(frame);
                let moved = quad_center(frame)
                    + egui::emath::Rot2::from_angle(90_f32.to_radians()) * vector;
                canvas_event(&context, &mut state, vec![egui::Event::PointerMoved(moved)]);
                let released = quad_center(frame)
                    + egui::emath::Rot2::from_angle(105_f32.to_radians()) * vector;
                canvas_event(
                    &context,
                    &mut state,
                    vec![
                        egui::Event::PointerMoved(released),
                        pointer_button(released, false),
                    ],
                );
                let object = state.elements[0].as_object().unwrap();
                let expected = if mirrors.count_ones() % 2 == 0 {
                    135.0
                } else {
                    285.0
                };
                assert!(
                    (object.rotation - expected).abs() < 0.01,
                    "image={image} mirrors={mirrors}: {}",
                    object.rotation
                );
                assert_eq!(object.frame, original);
                assert_eq!(object.content_box, original_content);
                let saved = state.document().to_toml_string().unwrap();
                let reopened =
                    ptouch_render::document::LabelDocument::from_toml_str(&saved).unwrap();
                assert_eq!(reopened.elements[0].as_object().unwrap().frame, original);
                assert_eq!(
                    reopened.elements[0].as_object().unwrap().rotation,
                    object.rotation
                );
                let (rotated, new_circle) =
                    selected_quad_and_circle(&canvas_event(&context, &mut state, vec![]));
                assert!(new_circle.distance(circle) > 20.0);
                assert!(
                    ((rotated[1] - rotated[0]).length() - (frame[1] - frame[0]).length()).abs()
                        < 0.01
                );
            }
        }
    }

    #[test]
    fn fast_move_resize_and_rotation_finish_with_same_or_separate_press_frame() {
        for separate_press in [false, true] {
            for action in [
                CanvasAction::Move,
                CanvasAction::Resize,
                CanvasAction::Rotate,
            ] {
                let context = egui::Context::default();
                let mut state = canvas_fixture(&context, true, 0);
                let output = canvas_event(&context, &mut state, vec![]);
                let (quad, circle) = selected_quad_and_circle(&output);
                let center = quad_center(quad);
                let original = state.elements[0]
                    .as_object()
                    .unwrap()
                    .content_box
                    .clone()
                    .unwrap();
                let (start, end) = match action {
                    CanvasAction::Rotate => (
                        circle,
                        center + egui::vec2(-(circle - center).y, (circle - center).x),
                    ),
                    CanvasAction::Resize => (quad[2], quad[2] + (quad[2] - quad[0]) * 0.2),
                    _ => (center, center + egui::vec2(20.0, 10.0)),
                };
                let mut events = vec![
                    egui::Event::PointerMoved(start),
                    pointer_button(start, true),
                ];
                if separate_press {
                    canvas_event(&context, &mut state, std::mem::take(&mut events));
                }
                events.extend([egui::Event::PointerMoved(end), pointer_button(end, false)]);
                canvas_event(&context, &mut state, events);
                assert_eq!(state.selected_element, Some(0));
                assert!(state.canvas_drag_target.is_none());
                let object = state.elements[0].as_object().unwrap();
                let content = object.content_box.as_ref().unwrap();
                match action {
                    CanvasAction::Rotate => assert!(
                        (object.rotation - 120.0).abs() < 0.01,
                        "angle: {}",
                        object.rotation
                    ),
                    CanvasAction::Resize => assert!(content.width_mm > original.width_mm * 1.1),
                    _ => assert!(content.offset_x_mm > original.offset_x_mm),
                }
            }
        }
    }

    #[test]
    fn diagnostic_layout_changes_do_not_shift_rotation_angles() {
        let context = egui::Context::default();
        let mut state = canvas_fixture(&context, false, 0);
        let output = canvas_event(&context, &mut state, vec![]);
        let (frame, circle) = selected_quad_and_circle(&output);
        canvas_event(
            &context,
            &mut state,
            vec![
                egui::Event::PointerMoved(circle),
                pointer_button(circle, true),
            ],
        );
        let pointer = quad_center(frame)
            + egui::emath::Rot2::from_angle(45_f32.to_radians()) * (circle - quad_center(frame));
        canvas_event(
            &context,
            &mut state,
            vec![egui::Event::PointerMoved(pointer)],
        );
        assert!((state.elements[0].as_object().unwrap().rotation - 75.0).abs() < 0.01);
        state.preview_diagnostics = vec!["Fixed-size text was clipped".into()];
        let output = canvas_event(&context, &mut state, vec![]);
        let (shifted, _) = selected_quad_and_circle(&output);
        assert!(quad_center(shifted).y > quad_center(frame).y);
        assert!((state.elements[0].as_object().unwrap().rotation - 75.0).abs() < 0.01);
        let moved = quad_center(shifted)
            + egui::emath::Rot2::from_angle(30_f32.to_radians()) * (pointer - quad_center(shifted));
        let after = canvas_event(&context, &mut state, vec![egui::Event::PointerMoved(moved)]);
        assert!(
            (state.elements[0].as_object().unwrap().rotation - 105.0).abs() < 0.01,
            "rotation={} old={:?} new={:?}",
            state.elements[0].as_object().unwrap().rotation,
            shifted,
            selected_quad_and_circle(&after).0
        );
        state.preview_diagnostics.clear();
        canvas_event(&context, &mut state, vec![pointer_button(moved, false)]);
        assert!((state.elements[0].as_object().unwrap().rotation - 105.0).abs() < 0.01);
    }

    #[test]
    fn moving_and_resizing_still_work_beside_the_fixed_rulers() {
        for image in [false, true] {
            for resize in [false, true] {
                let context = egui::Context::default();
                let mut state = canvas_fixture(&context, image, 0);
                state.canvas_edit_target = CanvasEditTarget::Slot;
                let original = state.elements[0].as_object().unwrap().content_box.clone();
                let output = canvas_event(&context, &mut state, vec![]);
                let frame = selected_slot(&output);
                let start = if resize {
                    frame.right_bottom()
                } else {
                    egui::pos2(frame.left() + 3.0, frame.top() + 2.0)
                };
                canvas_event(
                    &context,
                    &mut state,
                    vec![
                        egui::Event::PointerMoved(start),
                        pointer_button(start, true),
                    ],
                );
                let end = start + egui::vec2(20.0, 14.0);
                canvas_event(&context, &mut state, vec![egui::Event::PointerMoved(end)]);
                canvas_event(&context, &mut state, vec![pointer_button(end, false)]);
                let object = state.elements[0].as_object().unwrap();
                assert_eq!(object.rotation, 30.0);
                assert_eq!(object.content_box, original);
                if resize {
                    assert_eq!((object.frame.x_mm, object.frame.y_mm), (5.0, 1.0));
                    assert_eq!((object.frame.width_mm, object.frame.height_mm), (11.4, 5.0));
                } else {
                    assert_eq!((object.frame.x_mm, object.frame.y_mm), (6.4, 2.0));
                    assert_eq!((object.frame.width_mm, object.frame.height_mm), (10.0, 4.0));
                }
            }
        }
    }

    #[test]
    fn object_gestures_leave_slots_fixed_and_scale_in_rotated_local_axes() {
        use ptouch_render::document::ObjectContent;
        for image in [false, true] {
            for mirrors in [0, 1, 2, 3, 8, 9, 10, 11] {
                for resize in [false, true] {
                    let context = egui::Context::default();
                    let mut state = canvas_fixture(&context, image, mirrors);
                    if let ObjectContent::Text {
                        font_size, styles, ..
                    } = &mut state.elements[0].as_object_mut().unwrap().content
                    {
                        *font_size = Some(5.0);
                        styles.push(ptouch_render::styled_text::StyleSpan {
                            start: 0,
                            end: 1,
                            style: ptouch_render::styled_text::TextStyle {
                                font_size: Some(7.5),
                                bold: true,
                                ..Default::default()
                            },
                        });
                    }
                    let original = state.elements[0].as_object().unwrap().clone();
                    let (quad, _) =
                        selected_quad_and_circle(&canvas_event(&context, &mut state, vec![]));
                    let start = if resize { quad[2] } else { quad_center(quad) };
                    let delta = if resize {
                        (quad[2] - quad[0]) * 0.2
                    } else {
                        egui::vec2(14.0, 7.0)
                    };
                    canvas_event(
                        &context,
                        &mut state,
                        vec![
                            egui::Event::PointerMoved(start),
                            pointer_button(start, true),
                        ],
                    );
                    canvas_event(
                        &context,
                        &mut state,
                        vec![egui::Event::PointerMoved(start + delta)],
                    );
                    canvas_event(
                        &context,
                        &mut state,
                        vec![pointer_button(start + delta, false)],
                    );
                    let object = state.elements[0].as_object().unwrap();
                    assert_eq!(object.frame, original.frame);
                    assert_eq!(object.rotation, original.rotation);
                    let edited = object.content_box.as_ref().unwrap();
                    let old = original.content_box.as_ref().unwrap();
                    if resize {
                        assert!((edited.width_mm - old.width_mm * 1.2).abs() < 0.001);
                        assert!(
                            (edited.height_mm / edited.width_mm - old.height_mm / old.width_mm)
                                .abs()
                                < 1e-8
                        );
                        if let ObjectContent::Text {
                            font_size, styles, ..
                        } = &object.content
                        {
                            assert!((font_size.unwrap() - 6.0).abs() < 0.001);
                            assert!((styles[0].style.font_size.unwrap() - 9.0).abs() < 0.001);
                            assert!(styles[0].style.bold);
                        }
                        let (resized, _) =
                            selected_quad_and_circle(&canvas_event(&context, &mut state, vec![]));
                        assert!(
                            resized[0].distance(quad[0]) < state.zoom * 1.5,
                            "opposite corner moved: {quad:?} -> {resized:?}"
                        );
                    } else {
                        assert_eq!(
                            (edited.width_mm, edited.height_mm),
                            (old.width_mm, old.height_mm)
                        );
                        let dx = if mirrors & 1 != 0 { -1.0 } else { 1.0 };
                        let dy = if (mirrors & 2 != 0) ^ (mirrors & 8 != 0) {
                            -0.5
                        } else {
                            0.5
                        };
                        assert!((edited.offset_x_mm - old.offset_x_mm - dx).abs() < 0.001);
                        assert!((edited.offset_y_mm - old.offset_y_mm - dy).abs() < 0.001);
                    }
                }
            }
        }
    }

    #[test]
    fn quick_shift_arrow_uses_the_key_event_modifiers_after_shift_is_released() {
        let context = egui::Context::default();
        let mut state = AppState::default();
        state.add_text();
        let before = state.elements[0].as_object().unwrap().frame.x_mm;
        let mut output = context.run_ui(
            egui::RawInput {
                events: vec![
                    egui::Event::Key {
                        key: egui::Key::ArrowRight,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::SHIFT,
                    },
                    egui::Event::ModifiersChanged(egui::Modifiers::NONE),
                ],
                ..Default::default()
            },
            |ui| keyboard_move(ui, &mut state, 180),
        );
        output.textures_delta.clear();
        assert!((state.elements[0].as_object().unwrap().frame.x_mm - before - 1.0).abs() < 1e-7);
    }

    #[test]
    fn keyboard_moves_object_offsets_or_slot_according_to_edit_target() {
        for target in [CanvasEditTarget::Content, CanvasEditTarget::Slot] {
            let context = egui::Context::default();
            let mut state = canvas_fixture(&context, true, 1);
            state.canvas_edit_target = target;
            let original = state.elements[0].as_object().unwrap().clone();
            canvas_event(&context, &mut state, vec![]);
            canvas_event(
                &context,
                &mut state,
                vec![egui::Event::Key {
                    key: egui::Key::ArrowRight,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }],
            );
            let object = state.elements[0].as_object().unwrap();
            if target == CanvasEditTarget::Content {
                assert_eq!(object.frame, original.frame);
                assert!((object.content_box.as_ref().unwrap().offset_x_mm + 0.1).abs() < 1e-6);
            } else {
                assert_eq!(object.content_box, original.content_box);
                assert_eq!(object.frame.x_mm, 5.1);
            }
        }
    }

    #[test]
    fn whole_label_horizontal_mirror_disables_mouse_transforms_with_dynamic_extent() {
        let context = egui::Context::default();
        let mut state = canvas_fixture(&context, true, 4);
        let object = state.elements[0].as_object_mut().unwrap();
        object.content_box.as_mut().unwrap().width_mm = 20.0;
        let before = state.document().to_toml_string().unwrap();
        let output = canvas_event(&context, &mut state, vec![]);
        assert!(!output.shapes.iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Circle(c) if c.radius == ROTATE_RADIUS
        )));
        canvas_event(
            &context,
            &mut state,
            vec![egui::Event::Key {
                key: egui::Key::ArrowRight,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        assert_eq!(state.document().to_toml_string().unwrap(), before);
    }

    #[test]
    fn rotation_unwraps_multiple_turns_ignores_the_center_and_snaps_angles() {
        let point =
            |degrees: f32| egui::Pos2::ZERO + egui::Vec2::angled(degrees.to_radians()) * 50.0;
        let mut rotation = RotationDrag {
            last_pointer: point(179.0),
            accumulated: 0.0,
            initial: 30.0,
            reverse: false,
        };
        assert!(
            (dragged_rotation(&mut rotation, point(-179.0), egui::Pos2::ZERO, false).unwrap()
                - 32.0)
                .abs()
                < 0.01
        );
        assert_eq!(
            dragged_rotation(&mut rotation, egui::pos2(1.0, 1.0), egui::Pos2::ZERO, false),
            None
        );
        // Leaving the ignored center re-establishes the pointer without a jump.
        assert_eq!(
            dragged_rotation(&mut rotation, point(-179.0), egui::Pos2::ZERO, false),
            None
        );
        for angle in [-89.0, 1.0, 91.0, -179.0] {
            dragged_rotation(&mut rotation, point(angle), egui::Pos2::ZERO, false);
        }
        assert!((rotation.accumulated - 362.0).abs() < 0.01);
        assert_eq!(
            dragged_rotation(&mut rotation, point(-170.0), egui::Pos2::ZERO, true),
            Some(45.0)
        );
    }

    #[test]
    fn y_ruler_uses_physical_tape_and_tracks_scrolled_original_coordinates() {
        for (dpi, height, endpoint) in [(180, 76, "12.00"), (360, 150, "12.00")] {
            let context = egui::Context::default();
            let mut state = canvas_fixture(&context, false, 0);
            state.design_dpi = dpi;
            state.preview_content_bounds.clear();
            state.preview_bitmap = Some(ptouch_render::bitmap::LabelBitmap::new(200, height));
            let output = canvas_event(&context, &mut state, vec![]);
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(t) if t.galley.job.text == endpoint)));
            let scale = f32::from(dpi) / 25.4 * 2.0;
            let (_, ticks) = ruler_ticks(100.0, 400.0, -75.0, 1000.0, scale, 28.0);
            assert!(!ticks.is_empty());
            for tick in ticks {
                assert!((tick.screen + 75.0 - tick.mm * scale).abs() < 0.001);
                assert!((100.0..=400.0).contains(&tick.screen));
            }
        }
    }

    #[test]
    fn legacy_flow_elements_remain_selectable_without_conversion() {
        use ptouch_render::document::LabelElement;
        let context = egui::Context::default();
        let mut state = canvas_fixture(&context, true, 0);
        state.document_version = 1;
        state.elements = vec![LabelElement::Padding { pixels: 80 }];
        state.selected_element = None;
        render_fixture(&context, &mut state);
        let output = canvas_event(&context, &mut state, vec![]);
        let label = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.fill == egui::Color32::WHITE => Some(rect.rect),
                _ => None,
            })
            .unwrap();
        let point = label.center();
        canvas_event(
            &context,
            &mut state,
            vec![
                egui::Event::PointerMoved(point),
                pointer_button(point, true),
            ],
        );
        canvas_event(&context, &mut state, vec![pointer_button(point, false)]);
        assert_eq!(state.selected_element, Some(0));
        assert_eq!(state.document().version, 1);
        assert!(matches!(
            state.elements[0],
            LabelElement::Padding { pixels: 80 }
        ));
    }

    #[test]
    fn clicking_blank_canvas_deselects_and_arrow_keys_leave_objects_in_place() {
        use ptouch_render::document::{LabelElement, LabelObject};
        let context = egui::Context::default();
        let mut state = AppState {
            zoom_fit: false,
            zoom: 2.0,
            elements: vec![LabelElement::Object(LabelObject::text(
                "A",
                TextBox {
                    x_mm: 5.0,
                    ..TextBox::default()
                },
            ))],
            selected_element: Some(0),
            preview_bitmap: Some(ptouch_render::bitmap::LabelBitmap::new(200, 76)),
            preview_bounds: vec![ElementBounds {
                element_index: 0,
                x: 35,
                y: 0,
                width: 71,
                height: 57,
            }],
            ..AppState::default()
        };
        state.preview_texture = Some(context.load_texture(
            "test_canvas",
            egui::ColorImage::filled([200, 76], egui::Color32::WHITE),
            Default::default(),
        ));
        let blank = egui::pos2(500.0, 400.0);
        for events in [
            vec![],
            vec![
                egui::Event::PointerMoved(blank),
                egui::Event::PointerButton {
                    pos: blank,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ],
            vec![egui::Event::PointerButton {
                pos: blank,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }],
            vec![egui::Event::Key {
                key: egui::Key::ArrowRight,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        ] {
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 600.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| show_canvas(ui, &mut state),
            );
            output.textures_delta.clear();
        }
        assert_eq!(state.selected_element, None);
        assert_eq!(state.elements[0].as_object().unwrap().frame.x_mm, 5.0);
    }

    #[test]
    fn dragging_relative_allocations_stops_at_the_predecessor_without_detaching() {
        let original = TextBox {
            position: PositionMode::Relative,
            gap_mm: 3.0,
            height_mm: 4.0,
            ..TextBox::default()
        };
        let drag = drag(original, 18.0);
        let moved = dragged_frame(&drag, egui::vec2(40.0, 20.0), 10.0, Some(0.1), 0.15);
        assert_eq!(moved.position, PositionMode::Relative);
        assert_eq!((moved.gap_mm, moved.y_mm), (5.0, 1.0));
        let overlap = dragged_frame(&drag, egui::vec2(-80.0, 0.0), 10.0, Some(0.1), 0.15);
        assert_eq!(overlap.position, PositionMode::Relative);
        assert_eq!(overlap.gap_mm, 0.0);
    }

    #[test]
    fn dragging_uses_frozen_scale_and_respects_printable_height() {
        let mut drag = drag(
            TextBox {
                x_mm: 5.0,
                height_mm: 4.0,
                ..TextBox::default()
            },
            5.0,
        );
        let moved = dragged_frame(&drag, egui::vec2(-200.0, 500.0), 10.0, None, 0.15);
        assert_eq!((moved.x_mm, moved.y_mm), (0.0, 6.0));
        drag.flip_h = true;
        drag.flip_v = true;
        let mirrored = dragged_frame(&drag, egui::vec2(-40.0, -20.0), 10.0, None, 0.15);
        assert_eq!((mirrored.x_mm, mirrored.y_mm), (7.0, 1.0));
        drag.resize = true;
        let resized = dragged_frame(&drag, egui::vec2(-40.0, -500.0), 10.0, None, 0.15);
        assert_eq!(
            (resized.x_mm, resized.width_mm, resized.height_mm),
            (5.0, 12.0, 10.0)
        );
    }

    #[test]
    fn long_label_fit_uses_original_pixels_and_keeps_bounds_on_ruler() {
        let original = egui::vec2(100_000.0, 128.0);
        let canvas = egui::vec2(800.0, 500.0);
        let zoom = fit_zoom(original, canvas);
        assert!(zoom < 0.1);
        assert!(original.x * zoom < canvas.x);
        let bound = ElementBounds {
            element_index: 0,
            x: 709,
            y: 0,
            width: 142,
            height: 100,
        };
        let rect = screen_bounds(egui::Pos2::ZERO, zoom, &bound);
        assert!((rect.min.x - 709.0 * zoom).abs() < 0.001);
        let measured_mm = rect.min.x / zoom * 25.4 / 180.0;
        assert!((measured_mm - 100.05).abs() < 0.02);
        assert!(ruler_step(180.0 / 25.4 * zoom) * 180.0 / 25.4 * zoom >= 55.0);
    }
}
