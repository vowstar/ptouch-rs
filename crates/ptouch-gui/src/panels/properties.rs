// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Right properties panel for editing selected element attributes.

use log::{error, info};
use std::io::Cursor;
use std::path::{Path, PathBuf};

use ptouch_render::document::{
    ContentBox, LabelObject, ObjectContent, PositionMode, TextBox, VerticalAlign,
};
use ptouch_render::image_loader;
use ptouch_render::text::TextAlign;

use crate::alignment::ContentAlignment;
use crate::positioning::Positioning;
use crate::state::{AppState, CanvasEditTarget, CanvasTarget, LabelElement};

/// Render the right-side properties panel.
pub fn show_properties(ui: &mut egui::Ui, state: &mut AppState) {
    super::repeat_tools::buttons(ui, state);
    if state.selected_indices().len() > 1 {
        ui.push_id("multiple_objects", |ui| {
            super::selection_tools::show(ui, state)
        });
        return;
    }
    // Loaded history or a completed relation edit can retain a previous layout
    // target. Apply the shared attachment selection rule before widget IDs.
    state.select_canvas_target(state.selected_canvas_target());
    ui.push_id(
        (
            state.selection_revision,
            state.selected_element,
            state.canvas_edit_target == CanvasEditTarget::Slot,
        ),
        |ui| {
            show_selected_properties(ui, state);
        },
    );
}

fn show_selected_properties(ui: &mut egui::Ui, state: &mut AppState) {
    ui.heading("Object");
    ui.add_space(4.0);

    let selected = match state.selected_element {
        Some(idx) if idx < state.elements.len() => idx,
        _ => {
            ui.label("Select an element to edit properties");
            return;
        }
    };
    if super::scene_tools::show_attachment(ui, state) {
        return;
    }
    if let Some(frame) = state
        .position_frames()
        .get(selected)
        .and_then(Option::as_ref)
    {
        ui.collapsing(
            format!(
                "Position: X {:.1} · Y {:.1} · R {:.1} mm",
                frame.x_mm,
                frame.y_mm,
                frame.x_mm + frame.width_mm
            ),
            |ui| {
                egui::Grid::new("resolved_position")
                    .num_columns(2)
                    .show(ui, |ui| {
                        for (name, value) in [
                            ("X", frame.x_mm),
                            ("Y", frame.y_mm),
                            ("Right edge", frame.x_mm + frame.width_mm),
                        ] {
                            ui.label(name);
                            ui.label(format!("{value:.3} mm"));
                            ui.end_row();
                        }
                    });
                ui.small("Positions start at the upper left corner of the printable area.");
            },
        );
        ui.separator();
    }

    // We need to clone the element to avoid borrow issues, then write back.
    let scene_font_before = state.uses_scene().then(|| state.font_name.clone());
    let mut element = state.elements[selected].clone();
    let mut changed = false;
    let mut alignment = None;
    let mut positioning = None;

    match &mut element {
        LabelElement::Object(object) => {
            changed |= show_object_properties(ui, object, state, &mut alignment, &mut positioning);
        }
        LabelElement::Text {
            content,
            font_size,
            align,
            rotation,
            flip_h,
            flip_v,
            text_box,
        } => {
            changed |= show_text_properties(
                ui,
                TextProps {
                    content,
                    font_size,
                    align,
                    rotation,
                    flip_h,
                    flip_v,
                    text_box,
                },
                state,
            );
        }
        LabelElement::Image {
            path,
            image_data,
            bitmap,
            rotation,
            target_height,
            flip_h,
            flip_v,
        } => {
            changed |= show_image_properties(
                ui,
                ImageProps {
                    path,
                    image_data,
                    bitmap,
                    rotation,
                    target_height,
                    flip_h,
                    flip_v,
                },
                state,
            );
        }
        LabelElement::CutMark => {
            ui.label("Cut Mark");
            ui.add_space(4.0);
            ui.label("No editable properties.");
        }
        LabelElement::Padding { pixels } => {
            changed |= show_padding_properties(ui, pixels);
        }
    }

    // The global font transaction resolves every host and attached child. Give
    // it this frame rather than writing stale local geometry over its result.
    if scene_font_before.is_some_and(|font| font != state.font_name) {
        return;
    }
    if changed || alignment.is_some() {
        if let (Some(before), Some(candidate)) = (
            state.elements[selected].as_object(),
            element.as_object_mut(),
        ) {
            let geometric = candidate.content_box != before.content_box
                || candidate.frame != before.frame
                || candidate.layout != before.layout
                || candidate.rotation != before.rotation
                || candidate.flip_h != before.flip_h
                || candidate.flip_v != before.flip_v;
            let became_free = candidate
                .layout
                .as_ref()
                .is_some_and(|p| p.placement == ptouch_render::object_layout::Placement::Free)
                && before
                    .layout
                    .as_ref()
                    .is_none_or(|p| p.placement != ptouch_render::object_layout::Placement::Free);
            if geometric && !became_free {
                match state.constrain_transform(selected, before, candidate) {
                    Err(message) => {
                        state.status_message = message.into();
                        return;
                    }
                    Ok(clamped) => state.transform_feedback(
                        clamped,
                        candidate.layout.as_ref().is_some_and(|p| {
                            p.placement == ptouch_render::object_layout::Placement::Free
                        }),
                    ),
                }
            }
        }
        if let (Some(alignment), Some(candidate)) = (alignment, element.as_object_mut())
            && let Err(message) = state.align_candidate(selected, candidate, alignment)
        {
            state.status_message = message;
            return;
        }
        if alignment.is_some() && element == state.elements[selected] {
            return;
        }
        if element
            .as_object()
            .is_some_and(|object| object.content_box.is_some())
        {
            state.document_version = state.document_version.max(4);
        }
        if let LabelElement::Object(object) = element {
            if let Err(message) = state.apply_object_edit(selected, object) {
                state.status_message = message;
                return;
            }
        } else {
            state.elements[selected] = element;
            state.mark_dirty();
        }
    }
    if let Some(choice) = positioning
        && let Err(message) = state.set_positioning(selected, choice)
    {
        state.status_message = message;
    }
}

/// Mutable references to a text element's editable fields.
struct TextProps<'a> {
    content: &'a mut String,
    font_size: &'a mut Option<f32>,
    align: &'a mut TextAlign,
    rotation: &'a mut f32,
    flip_h: &'a mut bool,
    flip_v: &'a mut bool,
    text_box: &'a mut Option<TextBox>,
}

/// Mutable references to an image element's editable fields.
struct ImageProps<'a> {
    path: &'a mut Option<PathBuf>,
    image_data: &'a mut Vec<u8>,
    bitmap: &'a mut Option<ptouch_render::bitmap::LabelBitmap>,
    rotation: &'a mut f32,
    target_height: &'a mut Option<u32>,
    flip_h: &'a mut bool,
    flip_v: &'a mut bool,
}

/// Two checkboxes for per-element horizontal/vertical mirroring. Returns true if
/// either changed. Shared by the text and image property panels.
fn show_flip_controls(ui: &mut egui::Ui, flip_h: &mut bool, flip_v: &mut bool) -> bool {
    let mut changed = false;
    ui.label("Object Mirror (this object only):");
    if ui
        .checkbox(flip_h, "Flip object horizontal")
        .on_hover_text(
            "Mirror ONLY this selected object left-to-right. To flip the entire label, use Whole-Label Mirror in the left sidebar.",
        )
        .changed()
    {
        changed = true;
    }
    if ui
        .checkbox(flip_v, "Flip object vertical")
        .on_hover_text(
            "Mirror ONLY this selected object top-to-bottom. To flip the entire label, use Whole-Label Mirror in the left sidebar.",
        )
        .changed()
    {
        changed = true;
    }
    changed
}

/// Show properties for a text element. Returns true if any value changed.
fn show_text_properties(ui: &mut egui::Ui, props: TextProps, state: &mut AppState) -> bool {
    let TextProps {
        content,
        font_size,
        align,
        rotation,
        flip_h,
        flip_v,
        text_box,
    } = props;
    let mut changed = false;

    ui.label("Text Content:");
    let response = ui.add(
        egui::TextEdit::multiline(content)
            .hint_text("Type label text...")
            .desired_width(f32::INFINITY)
            .desired_rows(4),
    );
    if state.focus_text_editor {
        state.focus_text_editor = false;
        response.request_focus();
    }
    if response.changed() {
        changed = true;
    }

    ui.add_space(8.0);

    let mut fixed_box = text_box.is_some();
    if ui.checkbox(&mut fixed_box, "Fixed text box (mm)").changed() {
        *text_box = fixed_box.then(|| {
            let x_mm = state
                .preview_bounds
                .iter()
                .find(|bound| Some(bound.element_index) == state.selected_element)
                .map_or(0.0, |bound| {
                    let x = if state.overall_flip_h {
                        state.preview_bitmap.as_ref().map_or(bound.x, |bitmap| {
                            bitmap.width().saturating_sub(bound.x + bound.width)
                        })
                    } else {
                        bound.x
                    };
                    f64::from(x) * 25.4 / f64::from(state.target_dpi())
                });
            TextBox {
                x_mm,
                height_mm: 8.0_f64
                    .min(f64::from(state.tape_width_px) * 25.4 / f64::from(state.target_dpi())),
                ..TextBox::default()
            }
        });
        if fixed_box {
            state.document_version = state.document_version.max(2);
        }
        if let Some(size) = font_size {
            *size *= if fixed_box {
                72.0 / f32::from(state.target_dpi())
            } else {
                f32::from(state.target_dpi()) / 72.0
            };
        }
        changed = true;
    }
    if let Some(bounds) = text_box {
        changed |= show_text_box(ui, bounds, state, true, None);
    } else {
        ui.small("Natural width; follows the previous element.");
    }
    ui.separator();

    changed |= show_font_properties(
        ui,
        font_size,
        align,
        text_box.is_some(),
        true,
        true,
        true,
        None,
        state,
    );
    ui.add_space(4.0);

    // Rotation
    ui.label("Rotation:");
    ui.horizontal(|ui| {
        if ui
            .add(
                crate::widgets::decimal_drag(rotation)
                    .speed(1.0)
                    .clamp_existing_to_range(false)
                    .range(-360.0..=360.0)
                    .suffix(" deg"),
            )
            .changed()
        {
            state.rotation_input = format!("{}", *rotation as i32);
            changed = true;
        }
    });
    ui.horizontal(|ui| {
        for &deg in &[0.0_f32, 45.0, 90.0, 135.0, 180.0, 270.0] {
            if ui
                .selectable_label((*rotation - deg).abs() < 0.5, format!("{}", deg as i32))
                .clicked()
            {
                *rotation = deg;
                state.rotation_input = format!("{}", deg as i32);
                changed = true;
            }
        }
    });

    // Manual angle input field
    ui.horizontal(|ui| {
        ui.label("Angle:");
        let resp = ui.add(
            egui::TextEdit::singleline(&mut state.rotation_input)
                .desired_width(60.0)
                .hint_text("deg"),
        );
        if resp.lost_focus()
            && ui.input(|i| i.key_pressed(egui::Key::Enter))
            && let Ok(val) = state.rotation_input.parse::<f32>()
        {
            let clamped = val.clamp(-360.0, 360.0);
            *rotation = clamped;
            state.rotation_input = format!("{}", clamped);
            changed = true;
        }
    });

    ui.add_space(4.0);
    changed |= show_flip_controls(ui, flip_h, flip_v);

    changed
}

/// Paint a crisp Word-style horizontal justification or vertical alignment icon button.
fn alignment_icon_button(
    ui: &mut egui::Ui,
    selected: bool,
    tooltip: &str,
    paint_fn: impl FnOnce(&egui::Painter, egui::Rect, egui::Color32),
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(26.0, 22.0), egui::Sense::click());
    let fill = if selected {
        crate::theme::ACCENT
    } else if response.hovered() {
        crate::theme::FIELD_BG_HOVER
    } else {
        crate::theme::FIELD_BG
    };
    let stroke_col = if selected {
        crate::theme::ACCENT_HOVER
    } else if response.hovered() {
        crate::theme::BORDER_STRONG
    } else {
        crate::theme::BORDER
    };
    ui.painter().rect(
        rect,
        egui::CornerRadius::same(4),
        fill,
        egui::Stroke::new(1.0, stroke_col),
        egui::StrokeKind::Inside,
    );
    let fg = if selected {
        egui::Color32::WHITE
    } else {
        crate::theme::TEXT_PRIMARY
    };
    paint_fn(ui.painter(), rect.shrink(4.5), fg);
    response.on_hover_text(tooltip)
}

fn paint_h_align_icon(painter: &egui::Painter, r: egui::Rect, fg: egui::Color32, align: TextAlign) {
    let widths = [1.0_f32, 0.68, 0.92, 0.56];
    let stroke = egui::Stroke::new(1.5, fg);
    for (i, &frac) in widths.iter().enumerate() {
        let t = (i as f32 + 0.5) / widths.len() as f32;
        let y = r.top() + r.height() * t;
        let w = r.width() * frac;
        let x0 = match align {
            TextAlign::Left => r.left(),
            TextAlign::Center => r.center().x - w * 0.5,
            TextAlign::Right => r.right() - w,
        };
        painter.line_segment([egui::pos2(x0, y), egui::pos2(x0 + w, y)], stroke);
    }
}

fn paint_v_align_icon(
    painter: &egui::Painter,
    r: egui::Rect,
    fg: egui::Color32,
    align: VerticalAlign,
) {
    let bar_stroke = egui::Stroke::new(1.6, fg);
    let line_stroke = egui::Stroke::new(1.3, fg);
    // Faint box outline showing vertical allocation bounds
    painter.rect_stroke(
        r,
        egui::CornerRadius::same(1),
        egui::Stroke::new(0.8, fg.gamma_multiply(0.35)),
        egui::StrokeKind::Inside,
    );
    let inner = r.shrink(2.0);
    let (y1, y2) = match align {
        VerticalAlign::Top => (inner.top() + 1.0, inner.top() + 4.5),
        VerticalAlign::Center => (inner.center().y - 1.8, inner.center().y + 1.8),
        VerticalAlign::Bottom => (inner.bottom() - 4.5, inner.bottom() - 1.0),
    };
    painter.line_segment(
        [egui::pos2(inner.left(), y1), egui::pos2(inner.right(), y1)],
        bar_stroke,
    );
    let short = inner.width() * 0.68;
    painter.line_segment(
        [
            egui::pos2(inner.center().x - short * 0.5, y2),
            egui::pos2(inner.center().x + short * 0.5, y2),
        ],
        line_stroke,
    );
}

/// Unified Word-style horizontal + vertical alignment icon strip in one section.
fn show_unified_alignment_icons(
    ui: &mut egui::Ui,
    h_align: Option<&mut TextAlign>,
    v_align: &mut VerticalAlign,
    flow_alignment: Option<&mut Option<ContentAlignment>>,
) -> bool {
    let mut changed = false;
    let mut v_clicked: Option<VerticalAlign> = None;
    let mut h_clicked: Option<f64> = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.label("Align:");
        if let Some(align) = h_align {
            for (val, tip, frac) in [
                (
                    TextAlign::Left,
                    "Align left (text & position on label)",
                    0.0,
                ),
                (
                    TextAlign::Center,
                    "Align center (text & horizontal middle of label)",
                    0.5,
                ),
                (
                    TextAlign::Right,
                    "Align right (text & right margin of label)",
                    1.0,
                ),
            ] {
                if alignment_icon_button(ui, *align == val, tip, |p, r, fg| {
                    paint_h_align_icon(p, r, fg, val);
                })
                .clicked()
                {
                    *align = val;
                    changed = true;
                    h_clicked = Some(frac);
                }
            }
            ui.add_space(4.0);
            let (sep_rect, _) = ui.allocate_exact_size(egui::vec2(2.0, 18.0), egui::Sense::hover());
            ui.painter().line_segment(
                [
                    egui::pos2(sep_rect.center().x, sep_rect.top()),
                    egui::pos2(sep_rect.center().x, sep_rect.bottom()),
                ],
                egui::Stroke::new(1.0, crate::theme::BORDER_STRONG),
            );
            ui.add_space(4.0);
        }
        for (val, tip) in [
            (VerticalAlign::Top, "Align to top of label"),
            (VerticalAlign::Center, "Align to vertical middle of label"),
            (VerticalAlign::Bottom, "Align to bottom of label"),
        ] {
            if alignment_icon_button(ui, *v_align == val, tip, |p, r, fg| {
                paint_v_align_icon(p, r, fg, val);
            })
            .clicked()
            {
                *v_align = val;
                v_clicked = Some(val);
                changed = true;
            }
        }
    });
    if let Some(slot_align) = flow_alignment {
        if let Some(frac) = h_clicked {
            *slot_align = Some(ContentAlignment {
                horizontal: Some(frac),
                vertical: None,
            });
        }
        if let Some(va) = v_clicked {
            let frac = match va {
                VerticalAlign::Top => 0.0,
                VerticalAlign::Center => 0.5,
                VerticalAlign::Bottom => 1.0,
            };
            *slot_align = Some(ContentAlignment {
                horizontal: None,
                vertical: Some(frac),
            });
        }
    }
    changed
}

/// Visual font effect buttons: each button draws `"Sample"` styled with its effect.
fn show_text_effect_buttons(
    ui: &mut egui::Ui,
    effect: &mut ptouch_render::text::TextEffect,
) -> bool {
    use ptouch_render::text::TextEffect;
    let mut changed = false;
    ui.label("Text effect:");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        for &(variant, tip) in &[
            (TextEffect::None, "None — plain solid ink letters"),
            (TextEffect::Outline, "Outline — hollow outlined letters"),
            (
                TextEffect::Shadow,
                "Shadow — solid letters with a drop shadow",
            ),
            (
                TextEffect::OutlineShadow,
                "Outline + Shadow — hollow outlined letters with a drop shadow",
            ),
            (
                TextEffect::Invert,
                "Invert — white knockout text inside a solid ink plaque",
            ),
        ] {
            let selected = *effect == variant;
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(64.0, 26.0), egui::Sense::click());
            let fill = if selected {
                crate::theme::ACCENT_SUBTLE
            } else if response.hovered() {
                crate::theme::FIELD_BG_HOVER
            } else {
                crate::theme::FIELD_BG
            };
            let border = if selected {
                crate::theme::ACCENT
            } else if response.hovered() {
                crate::theme::BORDER_STRONG
            } else {
                crate::theme::BORDER
            };
            let painter = ui.painter();
            painter.rect(
                rect,
                egui::CornerRadius::same(4),
                fill,
                egui::Stroke::new(if selected { 1.6 } else { 1.0 }, border),
                egui::StrokeKind::Inside,
            );
            let font_id = egui::FontId::proportional(13.0);
            let center = rect.center();
            let ink = crate::theme::TEXT_PRIMARY;
            let bg_cut = fill;
            let shadow_col = egui::Color32::from_rgba_unmultiplied(150, 165, 195, 150);
            match variant {
                TextEffect::None => {
                    painter.text(center, egui::Align2::CENTER_CENTER, "Sample", font_id, ink);
                }
                TextEffect::Outline => {
                    for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
                        painter.text(
                            center + egui::vec2(dx, dy),
                            egui::Align2::CENTER_CENTER,
                            "Sample",
                            font_id.clone(),
                            ink,
                        );
                    }
                    painter.text(
                        center,
                        egui::Align2::CENTER_CENTER,
                        "Sample",
                        font_id,
                        bg_cut,
                    );
                }
                TextEffect::Shadow => {
                    painter.text(
                        center + egui::vec2(1.8, 1.8),
                        egui::Align2::CENTER_CENTER,
                        "Sample",
                        font_id.clone(),
                        shadow_col,
                    );
                    painter.text(center, egui::Align2::CENTER_CENTER, "Sample", font_id, ink);
                }
                TextEffect::OutlineShadow => {
                    painter.text(
                        center + egui::vec2(2.0, 2.0),
                        egui::Align2::CENTER_CENTER,
                        "Sample",
                        font_id.clone(),
                        shadow_col,
                    );
                    for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
                        painter.text(
                            center + egui::vec2(dx, dy),
                            egui::Align2::CENTER_CENTER,
                            "Sample",
                            font_id.clone(),
                            ink,
                        );
                    }
                    painter.text(
                        center,
                        egui::Align2::CENTER_CENTER,
                        "Sample",
                        font_id,
                        bg_cut,
                    );
                }
                TextEffect::Invert => {
                    let plaque = rect.shrink2(egui::vec2(5.0, 4.0));
                    painter.rect_filled(plaque, egui::CornerRadius::same(2), ink);
                    painter.text(
                        center,
                        egui::Align2::CENTER_CENTER,
                        "Sample",
                        font_id,
                        crate::theme::WINDOW_BG,
                    );
                }
            }
            if response.on_hover_text(tip).clicked() && !selected {
                *effect = variant;
                changed = true;
            }
        }
    });
    changed
}

/// Visual outline border buttons: each icon previews the border style rectangle
/// (None, Solid, Dashed, Dotted).
fn show_object_border_buttons(
    ui: &mut egui::Ui,
    object: &mut LabelObject,
    resolved: &ContentBox,
) -> bool {
    use ptouch_render::stroke::PatternKind;
    let mut changed = false;
    let current = object.border.as_ref().map(|b| b.pattern.kind);
    ui.label("Object outline border:");
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        for (choice, tip) in [
            (None, "No object outline border"),
            (
                Some(PatternKind::Solid),
                "Solid outline border tightly around this object",
            ),
            (
                Some(PatternKind::Dashed),
                "Dashed outline border tightly around this object",
            ),
            (
                Some(PatternKind::Dotted),
                "Dotted outline border tightly around this object",
            ),
        ] {
            let selected = current == choice;
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(46.0, 26.0), egui::Sense::click());
            let fill = if selected {
                crate::theme::ACCENT_SUBTLE
            } else if response.hovered() {
                crate::theme::FIELD_BG_HOVER
            } else {
                crate::theme::FIELD_BG
            };
            let outer_border = if selected {
                crate::theme::ACCENT
            } else if response.hovered() {
                crate::theme::BORDER_STRONG
            } else {
                crate::theme::BORDER
            };
            let painter = ui.painter();
            painter.rect(
                rect,
                egui::CornerRadius::same(4),
                fill,
                egui::Stroke::new(if selected { 1.6 } else { 1.0 }, outer_border),
                egui::StrokeKind::Inside,
            );

            let box_r = rect.shrink2(egui::vec2(8.0, 6.0));
            let fg = if selected {
                egui::Color32::WHITE
            } else {
                crate::theme::TEXT_PRIMARY
            };
            match choice {
                None => {
                    painter.rect_stroke(
                        box_r,
                        egui::CornerRadius::same(1),
                        egui::Stroke::new(1.0, crate::theme::TEXT_MUTED.gamma_multiply(0.5)),
                        egui::StrokeKind::Inside,
                    );
                    painter.line_segment(
                        [box_r.left_bottom(), box_r.right_top()],
                        egui::Stroke::new(1.3, crate::theme::DANGER.gamma_multiply(0.85)),
                    );
                }
                Some(PatternKind::Solid) => {
                    painter.rect_stroke(
                        box_r,
                        egui::CornerRadius::same(1),
                        egui::Stroke::new(1.6, fg),
                        egui::StrokeKind::Inside,
                    );
                }
                Some(PatternKind::Dashed) => {
                    let stroke = egui::Stroke::new(1.6, fg);
                    // Top & bottom dashes
                    for y in [box_r.top(), box_r.bottom()] {
                        let mut x = box_r.left();
                        while x < box_r.right() - 1.0 {
                            let x2 = (x + 5.0).min(box_r.right());
                            painter.line_segment([egui::pos2(x, y), egui::pos2(x2, y)], stroke);
                            x += 8.0;
                        }
                    }
                    // Left & right dashes
                    for x in [box_r.left(), box_r.right()] {
                        let mut y = box_r.top();
                        while y < box_r.bottom() - 1.0 {
                            let y2 = (y + 4.0).min(box_r.bottom());
                            painter.line_segment([egui::pos2(x, y), egui::pos2(x, y2)], stroke);
                            y += 7.0;
                        }
                    }
                }
                Some(PatternKind::Dotted) => {
                    // Top & bottom dots
                    for y in [box_r.top(), box_r.bottom()] {
                        let mut x = box_r.left();
                        while x <= box_r.right() + 0.5 {
                            painter.circle_filled(egui::pos2(x, y), 1.15, fg);
                            x += 4.2;
                        }
                    }
                    // Left & right dots
                    for x in [box_r.left(), box_r.right()] {
                        let mut y = box_r.top() + 3.5;
                        while y < box_r.bottom() - 1.5 {
                            painter.circle_filled(egui::pos2(x, y), 1.15, fg);
                            y += 3.8;
                        }
                    }
                }
            }

            if response.on_hover_text(tip).clicked() && !selected {
                match choice {
                    None => {
                        object.border = None;
                    }
                    Some(kind) => {
                        let border = object.border.get_or_insert_with(Default::default);
                        border.pattern.kind = kind;
                        object.content_box.get_or_insert_with(|| resolved.clone());
                    }
                }
                changed = true;
            }
        }
    });
    changed
}

/// Live WYSIWYG thermal-tape mini-preview of the selected text object inside
/// its blue placement border, right above the text input box.
fn show_text_object_wysiwyg_preview(ui: &mut egui::Ui, object: &LabelObject, state: &mut AppState) {
    #[derive(Clone)]
    struct CachedWysiwyg {
        key: (u64, Option<usize>, String, u32, u16),
        texture: Option<egui::TextureHandle>,
    }

    let active_tape_px = state.active_tape_width_px();
    let key = (
        state.edit_revision,
        state.selected_element,
        state.font_name.clone(),
        active_tape_px,
        state.target_dpi(),
    );
    let cache_id = egui::Id::new("ptouch_text_wysiwyg_preview");
    let cached = ui
        .ctx()
        .data(|d| d.get_temp::<CachedWysiwyg>(cache_id))
        .filter(|c| c.key == key);

    let texture = if let Some(c) = cached {
        c.texture
    } else {
        let target_dpi = state.target_dpi();
        let mut isolated = object.clone();
        isolated.frame.x_mm = 0.0;
        isolated.frame.y_mm = 0.0;
        isolated.sequence = None;
        isolated.scene = None;
        let needed_h_px = ((isolated.frame.height_mm * f64::from(target_dpi) / 25.4).ceil() as u32)
            .saturating_add(4);
        let tape_px = needed_h_px.max(active_tape_px).clamp(16, 2048);
        let doc = ptouch_render::document::LabelDocument {
            version: state.document_version.max(15),
            tape_width_mm: state.tape_width_mm,
            dpi: target_dpi,
            font_name: state.font_name.clone(),
            font_margin: state.font_margin,
            flip_h: false,
            flip_v: false,
            elements: vec![LabelElement::Object(isolated)],
        };
        let renderer = state
            .scene_measurement_renderer
            .get_or_insert_with(ptouch_render::text::TextRenderer::new);
        let tex = ptouch_render::document::render_document(&doc, tape_px, target_dpi, renderer)
            .ok()
            .and_then(|res| res.bitmap)
            .map(|bm| {
                let w = bm.width().max(1) as usize;
                let h = bm.height().max(1) as usize;
                let mut rgba = vec![255u8; w * h * 4];
                for y in 0..h {
                    for x in 0..w {
                        if bm.get_pixel(x as u32, y as u32) {
                            let off = (y * w + x) * 4;
                            rgba[off] = 18;
                            rgba[off + 1] = 20;
                            rgba[off + 2] = 24;
                            rgba[off + 3] = 255;
                        }
                    }
                }
                let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                ui.ctx().load_texture(
                    "text_wysiwyg_mini_preview",
                    img,
                    egui::TextureOptions::LINEAR,
                )
            });
        ui.ctx().data_mut(|d| {
            d.insert_temp(
                cache_id,
                CachedWysiwyg {
                    key,
                    texture: tex.clone(),
                },
            );
        });
        tex
    };

    let avail_w = (ui.available_width() - 2.0).max(120.0);
    let card_h = 54.0_f32;
    let (card_rect, resp) =
        ui.allocate_exact_size(egui::vec2(avail_w, card_h), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect(
        card_rect,
        egui::CornerRadius::same(4),
        egui::Color32::from_rgb(248, 249, 252),
        egui::Stroke::new(1.5, crate::theme::ACCENT),
        egui::StrokeKind::Inside,
    );
    if let Some(tex) = texture {
        let [tw, th] = tex.size();
        let inner = card_rect.shrink(4.0);
        let scale = (inner.width() / tw as f32).min(inner.height() / th as f32);
        let draw_size = egui::vec2((tw as f32 * scale).max(1.0), (th as f32 * scale).max(1.0));
        let draw_rect = egui::Rect::from_center_size(inner.center(), draw_size);
        painter.image(
            tex.id(),
            draw_rect,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
    } else {
        painter.text(
            card_rect.center(),
            egui::Align2::CENTER_CENTER,
            "Type label text…",
            egui::FontId::proportional(11.5),
            crate::theme::TEXT_MUTED,
        );
    }
    resp.on_hover_text(
        "Live WYSIWYG preview of this text inside its placement border (exact print font, effects, alignment, and border)",
    );
}

/// Text appearance is shared by legacy text and free-layout text.
/// Free-layout rich text elements already show the primary Element font +
/// Favorites pickers directly inside `rich_text_editor`, so `show_font_pickers`
/// controls whether to show them here (true for legacy text / table cells).
#[allow(clippy::too_many_arguments)]
fn show_font_properties(
    ui: &mut egui::Ui,
    font_size: &mut Option<f32>,
    align: &mut TextAlign,
    points: bool,
    show_size_input: bool,
    show_alignment: bool,
    show_font_pickers: bool,
    resolved_auto_pt: Option<f32>,
    state: &mut AppState,
) -> bool {
    let mut changed = false;
    if show_font_pickers {
        let preview_sample = state.active_preview_sample_text();
        ui.label("Font:");
        let current_font = state.font_name.clone();
        let selected_font = crate::font_preview::show_font_picker_row(
            ui,
            "font_selector",
            &state.available_fonts,
            &mut state.font_library,
            crate::font_preview::FontPickerTarget::LabelDefault,
            Some(current_font.as_str()),
            &current_font,
            &mut state.font_search,
            false,
            preview_sample.as_deref(),
        )
        .flatten()
        .or_else(|| {
            ui.add_space(4.0);
            ui.small("Favorite fonts:");
            crate::font_preview::show_favorites_picker_row(
                ui,
                "font_selector_favorites",
                &state.available_fonts,
                &mut state.font_library,
                crate::font_preview::FontPickerTarget::LabelDefault,
                Some(current_font.as_str()),
                preview_sample.as_deref(),
            )
        });
        if let Some(font) = selected_font {
            if state.uses_scene() {
                match state.apply_scene_font(font) {
                    Ok(()) => state.font_search.clear(),
                    Err(error) => state.status_message = error,
                }
            } else {
                state.remember_last_used_font(&font);
                state.font_search.clear();
                changed = true;
            }
        }
    }
    let mut auto = font_size.is_none();
    if ui
        .checkbox(&mut auto, "Auto font size")
        .on_hover_text(
            "Automatically scale text to fill its box height (and adapt when rotated). Displays the live computed size in Size (pt).",
        )
        .changed()
    {
        let fallback = resolved_auto_pt.unwrap_or(if points { 12.0 } else { 24.0 });
        *font_size = (!auto).then_some(fallback);
        changed = true;
    }
    if show_size_input && let Some(size) = font_size {
        ui.horizontal(|ui| {
            ui.label(if points { "Size (pt):" } else { "Size (px):" });
            changed |= ui
                .add(
                    crate::widgets::decimal_drag(size)
                        .speed(0.5)
                        .clamp_existing_to_range(false)
                        .range(1.0..=200.0),
                )
                .on_hover_text("Exact font size for this text element")
                .changed();
        });
    }
    if show_alignment {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            ui.label("Align:");
            for (value, tip) in [
                (TextAlign::Left, "Align text left"),
                (TextAlign::Center, "Align text center"),
                (TextAlign::Right, "Align text right"),
            ] {
                if alignment_icon_button(ui, *align == value, tip, |p, r, fg| {
                    paint_h_align_icon(p, r, fg, value);
                })
                .clicked()
                    && *align != value
                {
                    *align = value;
                    changed = true;
                }
            }
        });
    }
    changed
}

/// Change the positioning mode without moving the frame. Relative layouts
/// intentionally use nonnegative gaps; overlapping frames remain absolute.
fn switch_position_mode(
    frame: &mut TextBox,
    mode: PositionMode,
    previous_right_mm: f64,
) -> Result<bool, &'static str> {
    if frame.position == mode {
        return Ok(false);
    }
    let x = match frame.position {
        PositionMode::Absolute => frame.x_mm,
        PositionMode::Relative => previous_right_mm + frame.gap_mm,
    };
    match mode {
        PositionMode::Absolute => frame.x_mm = x,
        PositionMode::Relative => {
            let gap = x - previous_right_mm;
            if gap < -1e-9 {
                return Err(
                    "This object overlaps or precedes the previous object. Keep Absolute positioning or move it after the previous right edge.",
                );
            }
            frame.gap_mm = gap.max(0.0);
        }
    }
    frame.position = mode;
    Ok(true)
}

fn show_text_box(
    ui: &mut egui::Ui,
    bounds: &mut TextBox,
    state: &mut AppState,
    show_alignment: bool,
    mut positioning: Option<&mut Option<Positioning>>,
) -> bool {
    let mut changed = false;
    let selected = state.selected_element.unwrap_or(0);
    let linked_previous = state
        .elements
        .get(selected)
        .and_then(|e| e.as_object())
        .filter(|o| o.sequence.is_some() && o.frame.position == PositionMode::Relative)
        .and_then(|_| state.flow_chain(selected))
        .and_then(|chain| chain.into_iter().take_while(|i| *i < selected).last());
    let previous_right = linked_previous
        .and_then(|i| state.element_rect_mm(i))
        .or_else(|| {
            (0..selected)
                .rev()
                .filter(|i| state.layout_host(*i) == Some(*i))
                .find_map(|i| state.element_rect_mm(i))
        })
        .map_or(0.0, |(x, _, w, _)| x + w);
    ui.horizontal(|ui| {
        for (mode, label) in [
            (PositionMode::Absolute, "Absolute"),
            (PositionMode::Relative, "After previous"),
        ] {
            if ui
                .selectable_label(bounds.position == mode, label)
                .clicked()
            {
                if let Some(positioning) = positioning.as_mut() {
                    **positioning = Some(match mode {
                        PositionMode::Absolute => Positioning::Absolute,
                        PositionMode::Relative => Positioning::AfterPrevious,
                    });
                    continue;
                }
                match switch_position_mode(bounds, mode, previous_right) {
                    Ok(did_change) => changed |= did_change,
                    Err(message) => state.status_message = message.into(),
                }
            }
        }
    });
    let minimum = 25.4 / f64::from(state.target_dpi());
    let printable_height = state.printable_height_mm();
    let mut height_changed = false;
    egui::Grid::new("object_frame_dimensions")
        .num_columns(2)
        .show(ui, |ui| {
            for (label, value, maximum) in [
                ("Allocation width", &mut bounds.width_mm, 10_000.0),
                ("Height", &mut bounds.height_mm, printable_height),
            ] {
                ui.label(label);
                let requested = std::cell::Cell::new(None);
                let edited = ui
                    .add(
                        crate::widgets::decimal_drag(value)
                            .custom_parser(|text| {
                                let parsed = crate::widgets::parse_decimal(text);
                                requested.set(parsed);
                                parsed
                            })
                            .speed(0.1)
                            .clamp_existing_to_range(false)
                            .range(minimum..=maximum)
                            .suffix(" mm"),
                    )
                    .changed();
                if label == "Height" && requested.get().is_some_and(|height| height > maximum) {
                    state.status_message = format!(
                        "Height limited to the printable area: {maximum:.3} mm on {} mm tape.",
                        state.tape_width_mm
                    );
                }
                changed |= edited;
                height_changed |= label == "Height" && edited;
                ui.end_row();
            }
            let (label, value) = match bounds.position {
                PositionMode::Absolute => ("X", &mut bounds.x_mm),
                PositionMode::Relative => ("Gap before", &mut bounds.gap_mm),
            };
            ui.label(label);
            changed |= ui
                .add(
                    crate::widgets::decimal_drag(value)
                        .speed(0.1)
                        .clamp_existing_to_range(false)
                        .range(0.0..=10_000.0)
                        .suffix(" mm"),
                )
                .changed();
            ui.end_row();
            ui.label("Y");
            changed |= ui
                .add(
                    crate::widgets::decimal_drag(&mut bounds.y_mm)
                        .speed(0.1)
                        .clamp_existing_to_range(false)
                        .range(0.0..=(printable_height - bounds.height_mm).max(0.0))
                        .suffix(" mm"),
                )
                .changed();
            ui.end_row();
        });
    if height_changed {
        bounds.y_mm = bounds
            .y_mm
            .min((printable_height - bounds.height_mm).max(0.0));
    }
    if show_alignment {
        changed |= show_vertical_alignment(ui, &mut bounds.vertical_align);
    }
    ui.small("Origin: printable top-left, not the cut edge. Rotation keeps this frame fixed.");
    if bounds.position == PositionMode::Relative {
        ui.small(
            "Gap before is empty space after the previous allocation. Allocation width includes the content and its inner whitespace.",
        );
    }
    changed
}

fn show_vertical_alignment(ui: &mut egui::Ui, align: &mut VerticalAlign) -> bool {
    show_unified_alignment_icons(ui, None, align, None)
}

/// Freeze the existing unrotated geometry before changing an auto-fit object's
/// angle. Subsequent rotations keep its physical size independent of the slot.
fn set_object_rotation(object: &mut LabelObject, rotation: f32, resolved: &ContentBox) -> bool {
    if rotation == object.rotation {
        return false;
    }
    if object.content_box.is_none() {
        object.content_box = Some(resolved.clone());
    }
    object.rotation = rotation;
    true
}

/// Rotate an object and, when it is auto-width or auto-fit text, automatically
/// resize its box proportionally so the rotated bounding height fits cleanly
/// inside the available printable tape height.
fn set_object_rotation_autofit(
    object: &mut LabelObject,
    rotation: f32,
    resolved: &ContentBox,
    available_h_mm: f64,
) -> bool {
    if !set_object_rotation(object, rotation, resolved) {
        return false;
    }
    let is_auto_width = object
        .layout
        .as_ref()
        .is_some_and(|l| l.width == ptouch_render::object_layout::WidthSizing::Content);
    let is_auto_font = matches!(
        object.content,
        ObjectContent::Text {
            font_size: None,
            ..
        }
    );
    if matches!(object.content, ObjectContent::Text { .. })
        && (is_auto_width || is_auto_font)
        && available_h_mm > 0.5
        && let Some(c) = &mut object.content_box
    {
        let (sin, cos) = f64::from(object.rotation).to_radians().sin_cos();
        let rot_h = c.width_mm * sin.abs() + c.height_mm * cos.abs();
        if rot_h > 0.01
            && (rot_h > available_h_mm || (is_auto_font && rot_h < available_h_mm * 0.98))
        {
            let scale = (available_h_mm / rot_h).clamp(0.05, 8.0);
            c.width_mm *= scale;
            c.height_mm *= scale;
            if let ObjectContent::Text {
                font_size: Some(sz),
                ..
            } = &mut object.content
            {
                *sz = (*sz * scale as f32).clamp(2.0, 200.0);
            }
        }
    }
    true
}

fn show_layout_properties(
    ui: &mut egui::Ui,
    object: &mut LabelObject,
    resolved: &ContentBox,
    state: &mut AppState,
    positioning: &mut Option<Positioning>,
) -> bool {
    use ptouch_render::object_layout::{LayoutOptions, Placement, WidthSizing};
    let mut changed = false;
    let free = object
        .layout
        .as_ref()
        .is_some_and(|p| p.placement == Placement::Free);
    let legacy = object.layout.is_none();
    if legacy {
        ui.small("Existing layout preserved. Choose positioning to use the new layout rules.");
    }
    ui.horizontal(|ui| {
        if ui.selectable_label(free, "Free positioning").clicked() && !free {
            *positioning = Some(Positioning::Free);
        }
        if ui
            .selectable_label(!free && !legacy, "In sequence")
            .clicked()
            && (free || legacy)
        {
            *positioning = Some(Positioning::Sequence);
        }
    });
    let free = object
        .layout
        .as_ref()
        .is_some_and(|p| p.placement == Placement::Free);
    if free {
        ui.small("Position and size follow the object. Use its blue handles to edit it.");
        ui.label(format!(
            "X {:.2} · Y {:.2} mm",
            object.frame.x_mm, object.frame.y_mm
        ));
        return changed;
    }
    let current = object
        .layout
        .as_ref()
        .map_or(WidthSizing::Fixed, |p| p.width);
    ui.horizontal(|ui| {
        ui.label("Allocation sizing:");
        for (sizing, label) in [
            (WidthSizing::Fixed, "Fixed"),
            (WidthSizing::Content, "Auto width"),
        ] {
            if ui.selectable_label(current == sizing, label).clicked() && current != sizing {
                object.content_box.get_or_insert_with(|| resolved.clone());
                object
                    .layout
                    .get_or_insert(LayoutOptions {
                        placement: Placement::Flow,
                        width: sizing,
                        constrain: false,
                        padding_mm: 0.5,
                    })
                    .width = sizing;
                changed = true;
            }
        }
    });
    if let Some(policy) = &mut object.layout {
        changed |= ui
            .checkbox(&mut policy.constrain, "Keep content inside allocation")
            .changed();
        ui.horizontal(|ui| {
            ui.label("Inner margin:");
            changed |= ui
                .add(
                    crate::widgets::decimal_drag(&mut policy.padding_mm)
                        .range(0.0..=1000.0)
                        .speed(0.1)
                        .suffix(" mm"),
                )
                .changed();
        });
    }
    let old_width = object.frame.width_mm;
    let edited = show_text_box(ui, &mut object.frame, state, false, Some(positioning));
    if edited
        && object.frame.width_mm != old_width
        && let Some(policy) = &mut object.layout
    {
        policy.width = WidthSizing::Fixed;
    }
    changed | edited
}

fn show_allocation_alignment(ui: &mut egui::Ui, alignment: &mut Option<ContentAlignment>) {
    ui.label("Align within allocation");
    for (horizontal, labels) in [
        (true, ["Left", "Center", "Right"]),
        (false, ["Top", "Middle", "Bottom"]),
    ] {
        ui.horizontal(|ui| {
            for (fraction, label) in [0.0, 0.5, 1.0].into_iter().zip(labels) {
                if ui.button(label).clicked() {
                    *alignment = Some(ContentAlignment {
                        horizontal: horizontal.then_some(fraction),
                        vertical: (!horizontal).then_some(fraction),
                    });
                }
            }
        });
    }
}

fn show_content_box(
    ui: &mut egui::Ui,
    object: &mut LabelObject,
    resolved: &ContentBox,
    state: &AppState,
    alignment: &mut Option<ContentAlignment>,
) -> bool {
    let mut changed = false;
    let free = object
        .layout
        .as_ref()
        .is_some_and(|p| p.placement == ptouch_render::object_layout::Placement::Free);
    let mut auto_fit = object.content_box.is_none();
    if object.layout.is_none()
        && ui
            .add_enabled(
                object.border.is_none(),
                egui::Checkbox::new(&mut auto_fit, "Follow allocation size"),
            )
            .on_disabled_hover_text("Turn off Printed border to follow allocation size.")
            .changed()
    {
        object.content_box = (!auto_fit).then(|| resolved.clone());
        changed = true;
    }
    let mut dimensions = object
        .content_box
        .clone()
        .unwrap_or_else(|| resolved.clone());
    if free && matches!(object.content, ObjectContent::Text { .. }) {
        let policy = object.layout.as_mut().unwrap();
        ui.horizontal(|ui| {
            ui.label("Text box:");
            for (value, label, tip) in [
                (
                    ptouch_render::object_layout::WidthSizing::Content,
                    "Auto fit",
                    "Resize the text box tightly around the text content (keeps label width independent)",
                ),
                (
                    ptouch_render::object_layout::WidthSizing::Fixed,
                    "Manual",
                    "Keep a fixed text box size that you can resize independently with the handles",
                ),
            ] {
                changed |= ui
                    .selectable_value(&mut policy.width, value, label)
                    .on_hover_text(tip)
                    .changed();
            }
        });
    }
    let minimum = 25.4 / f64::from(state.target_dpi());
    let old = dimensions.clone();
    if free && object.scene.as_ref().is_some_and(|s| s.anchor.is_some()) {
        ui.small("Move on the canvas or edit Attachment offsets.");
    }
    ui.add_enabled_ui(!auto_fit, |ui| {
        egui::Grid::new("object_content_dimensions")
            .num_columns(2)
            .show(ui, |ui| {
                for (label, value, min) in [
                    (
                        if matches!(object.content, ObjectContent::Line { .. }) {
                            "Line length"
                        } else {
                            "Object width"
                        },
                        &mut dimensions.width_mm,
                        minimum,
                    ),
                    (
                        if matches!(object.content, ObjectContent::Line { .. }) {
                            "Line width"
                        } else {
                            "Object height"
                        },
                        &mut dimensions.height_mm,
                        minimum,
                    ),
                ] {
                    ui.label(label);
                    let response = ui.add(
                        crate::widgets::decimal_drag(value)
                            .speed(0.1)
                            .clamp_existing_to_range(false)
                            .range(min..=10_000.0)
                            .suffix(" mm"),
                    );
                    changed |= response.changed();
                    if response.lost_focus() {
                        // Automatic sizing can immediately replace this value.
                        // Do not replay the consumed text on the next blur frame.
                        ui.data_mut(|data| data.remove_temp::<String>(response.id));
                    }
                    ui.end_row();
                }
            });
    });
    if changed && !auto_fit {
        if object
            .layout
            .as_ref()
            .is_some_and(|p| p.width == ptouch_render::object_layout::WidthSizing::Content)
            && dimensions.width_mm != old.width_mm
            && dimensions.height_mm == old.height_mm
        {
            dimensions.height_mm *= dimensions.width_mm / old.width_mm;
        }
        if free && (dimensions.width_mm != old.width_mm || dimensions.height_mm != old.height_mm) {
            object.layout.as_mut().unwrap().width =
                ptouch_render::object_layout::WidthSizing::Fixed;
        }
        object.content_box = Some(dimensions);
    }
    ui.small(if free {
        "Move, resize and rotate this object within the printable area."
    } else {
        "Content transforms keep the layout allocation fixed."
    });
    if !free && !matches!(object.content, ObjectContent::Text { .. }) {
        show_allocation_alignment(ui, alignment);
    }
    if ui
        .button("Fit inside")
        .on_hover_text("Scale proportionally (growing or shrinking) to fit the printable area; text switches to automatic font size")
        .clicked()
    {
        let c = object.content_box.get_or_insert_with(|| resolved.clone());
        let (sin, cos) = f64::from(object.rotation).to_radians().sin_cos();
        let w = (c.width_mm * cos.abs() + c.height_mm * sin.abs()).max(0.1);
        let h = (c.width_mm * sin.abs() + c.height_mm * cos.abs()).max(0.1);
        let pad = object.layout.as_ref().map_or(0.0, |p| p.padding_mm) * 2.0;
        let available_w = if free {
            state
                .usable_width_mm()
                .map(|uw| (uw - pad).max(1.0))
                .unwrap_or(10_000.0)
        } else {
            (object.frame.width_mm - pad).max(0.5)
        };
        let available_h = if free {
            (state.printable_height_mm() - pad).max(0.5)
        } else {
            (object.frame.height_mm - pad).max(0.5)
        };
        let ratio = (available_w / w).min(available_h / h).clamp(0.01, 50.0);
        c.width_mm *= ratio;
        c.height_mm *= ratio;
        c.offset_x_mm = 0.0;
        c.offset_y_mm = 0.0;
        if let ObjectContent::Text {
            content,
            font_size,
            styles,
            ..
        } = &mut object.content
            && let Some(size) = *font_size
        {
            if !styles.is_empty() {
                *styles = ptouch_render::styled_text::style_regions(content, styles)
                    .into_iter()
                    .map(|(range, mut style)| {
                        style.font_size = Some(style.font_size.unwrap_or(size) * ratio as f32);
                        ptouch_render::styled_text::StyleSpan {
                            start: range.start,
                            end: range.end,
                            style,
                        }
                    })
                    .collect();
            }
            *font_size = None;
        }
        changed = true;
    }
    changed
}

/// Objects have independent content geometry and a fixed template slot.
fn show_object_properties(
    ui: &mut egui::Ui,
    object: &mut LabelObject,
    state: &mut AppState,
    alignment: &mut Option<ContentAlignment>,
    positioning: &mut Option<Positioning>,
) -> bool {
    // Resolve this before drawing any controls: the first transform of an old
    // auto-fit object must use the geometry from its previous angle.
    let resolved = state
        .selected_element
        .and_then(|index| state.resolved_content_box(index))
        .unwrap_or(ContentBox {
            width_mm: object.frame.width_mm,
            height_mm: object.frame.height_mm,
            offset_x_mm: 0.0,
            offset_y_mm: 0.0,
        });
    let attached = object
        .scene
        .as_ref()
        .is_some_and(|scene| scene.anchor.is_some());
    let layout = state.canvas_edit_target == CanvasEditTarget::Slot;
    if !attached && layout && ui.button("Done adjusting layout").clicked() {
        state.select_canvas_target(state.selected_element.map(|element| CanvasTarget {
            element,
            edit: CanvasEditTarget::Content,
        }));
    }
    let mut changed = match state.canvas_edit_target {
        CanvasEditTarget::Content => {
            let mut changed = show_content_box(ui, object, &resolved, state, alignment);
            if !matches!(
                object.content,
                ObjectContent::Text { .. }
                    | ObjectContent::Line { .. }
                    | ObjectContent::Shape { .. }
                    | ObjectContent::Frame { .. }
                    | ObjectContent::Table { .. }
                    | ObjectContent::Barcode { .. }
            ) {
                let before_v = object.frame.vertical_align;
                if show_vertical_alignment(ui, &mut object.frame.vertical_align)
                    || object.frame.vertical_align != before_v
                {
                    let va = object.frame.vertical_align;
                    changed |= crate::alignment::align_free_vertical(
                        object,
                        state.printable_height_mm(),
                        va,
                    );
                }
            }
            changed
        }
        CanvasEditTarget::Slot => {
            ui.label("Position and spacing");
            let changed = show_layout_properties(ui, object, &resolved, state, positioning);
            ui.small("Allocation width and gap affect following objects. Rotation changes only this object's content.");
            changed
        }
    };
    if state.canvas_edit_target == CanvasEditTarget::Slot {
        return changed;
    }
    ui.separator();
    let mut sync_table_box: Option<(f64, f64)> = None;
    let is_text = matches!(object.content, ObjectContent::Text { .. });
    let resolved_auto_pt = if is_text {
        let target_dpi = state.target_dpi();
        let font_name = state.font_name.clone();
        let font_margin = state.font_margin;
        let renderer = state
            .scene_measurement_renderer
            .get_or_insert_with(ptouch_render::text::TextRenderer::new);
        ptouch_render::object_layout::resolved_auto_font_size_pt(
            object,
            target_dpi,
            &font_name,
            font_margin,
            renderer,
        )
    } else {
        None
    };
    if is_text {
        ui.label("Text Content:");
        show_text_object_wysiwyg_preview(ui, object, state);
        ui.add_space(4.0);
    }
    let is_free = object
        .layout
        .as_ref()
        .is_some_and(|p| p.placement == ptouch_render::object_layout::Placement::Free);
    let mut free_v_align_clicked: Option<VerticalAlign> = None;
    let mut free_h_align_clicked: Option<TextAlign> = None;
    match &mut object.content {
        ObjectContent::Text {
            content,
            font_size,
            align,
            line_spacing,
            styles,
            vertical,
            effect,
        } => {
            let editor_id = egui::Id::new((
                "inline_editor",
                state.editor_generation,
                state.selected_element,
            ));
            let old_base_size = *font_size;
            let base_size_for_editor = font_size.or(resolved_auto_pt).unwrap_or(12.0);
            let mut cursor_pos: Option<(usize, usize)> = None;
            let mut picked_font: Option<String> = None;
            changed |= crate::rich_text_editor::show_with_base_size(
                ui,
                content,
                styles,
                editor_id,
                &state.font_name,
                base_size_for_editor,
                &state.available_fonts,
                Some(font_size),
                Some(&mut state.font_library),
                crate::font_preview::FontPickerTarget::RichText,
                Some(&mut state.format_apply_all),
                resolved_auto_pt,
                Some(&mut state.focus_text_editor),
                Some(&mut cursor_pos),
                Some(&mut picked_font),
            );
            if let Some(sel_idx) = state.selected_element {
                state.active_text_cursor = cursor_pos.map(|(a, b)| (sel_idx, a, b));
            }
            if let Some(font) = picked_font {
                state.remember_last_used_font(&font);
            }
            // Warn clearly if an icon-only / non-Latin font (e.g. FontAwesome) is applied to ASCII text.
            let active_font = styles
                .first()
                .and_then(|s| s.style.font_name.as_deref())
                .unwrap_or(state.font_name.as_str());
            if content.chars().any(|c| c.is_ascii_alphanumeric())
                && !ptouch_render::font::font_supports_latin(active_font)
            {
                ui.colored_label(
                    crate::theme::WARNING,
                    format!(
                        "{active_font} has no A–Z glyphs (icons/special script only); Latin letters fall back to Sans. Use Symbols & Icons… to insert icons."
                    ),
                );
            }
            if content.contains("{{") {
                ui.small("Fixed allocations keep template positions unchanged.");
            }
            ui.add_space(4.0);
            let before_va = object.frame.vertical_align;
            let before_ha = *align;
            let flow_align_opt = (!is_free).then_some(alignment);
            if show_unified_alignment_icons(
                ui,
                Some(align),
                &mut object.frame.vertical_align,
                flow_align_opt,
            ) {
                changed = true;
                if is_free {
                    if object.frame.vertical_align != before_va {
                        free_v_align_clicked = Some(object.frame.vertical_align);
                    }
                    if *align != before_ha {
                        free_h_align_clicked = Some(*align);
                    } else if object.frame.vertical_align == before_va {
                        // Even if the user clicked the already-active Left/Center/Right
                        // button, snap the free object horizontally on the label!
                        free_h_align_clicked = Some(*align);
                    }
                }
            }
            ui.add_space(4.0);
            changed |= show_font_properties(
                ui,
                font_size,
                align,
                true,
                false,
                false,
                false,
                resolved_auto_pt,
                state,
            );
            if let Some(old) = old_base_size
                && font_size.is_none()
                && !styles.is_empty()
            {
                // Freeze inherited point sizes before auto-fitting the whole block.
                *styles = ptouch_render::styled_text::style_regions(content, styles)
                    .into_iter()
                    .map(|(range, mut style)| {
                        style.font_size = Some(style.font_size.unwrap_or(old));
                        ptouch_render::styled_text::StyleSpan {
                            start: range.start,
                            end: range.end,
                            style,
                        }
                    })
                    .collect();
                changed = true;
            }
            ui.horizontal(|ui| {
                ui.label("Line spacing:");
                changed |= ui.add(crate::widgets::decimal_drag(line_spacing)
                    .range(ptouch_render::text::LINE_SPACING_RANGE)
                    .speed(0.05).min_decimals(2).max_decimals(2).suffix(" ×"))
                    .on_hover_text("Baseline distance as a multiple of font size. 1.20 keeps the original spacing.")
                    .changed();
            });
            changed |= ui
                .checkbox(vertical, "Vertical text (top-to-bottom)")
                .on_hover_text("Stack glyphs vertically in right-to-left columns.")
                .changed();
            ui.add_space(2.0);
            changed |= show_text_effect_buttons(ui, effect);
        }
        ObjectContent::Image {
            path,
            image_data,
            bitmap,
            preserve_alpha,
            coverage,
            tone,
        } => {
            ui.label(egui::RichText::new("Image").strong());
            let filename = path.as_ref().and_then(|path| path.file_name()).map_or_else(
                || "embedded".to_string(),
                |name| name.to_string_lossy().into_owned(),
            );
            ui.label(format!("File: {filename}"));
            if let Some(bitmap) = bitmap {
                ui.small(format!(
                    "Original: {} x {} px",
                    bitmap.width(),
                    bitmap.height()
                ));
            }
            ui.add_space(4.0);
            ui.label(egui::RichText::new("Shading & Binarization").strong());
            let before_tone = *tone;
            ui.horizontal(|ui| {
                ui.label("Mode:");
                egui::ComboBox::from_id_salt("image_binarize_mode")
                    .selected_text(tone.binarize.label())
                    .width((ui.available_width() - 8.0).max(110.0))
                    .show_ui(ui, |ui| {
                        for &mode in ptouch_render::image_loader::BinarizeMode::ALL {
                            let tip = match mode {
                                ptouch_render::image_loader::BinarizeMode::Auto => {
                                    "Automatically pick Otsu threshold or Floyd-Steinberg dither"
                                }
                                ptouch_render::image_loader::BinarizeMode::Threshold => {
                                    "Crisp black/white cutoff — best for line art, logos, and silhouettes"
                                }
                                ptouch_render::image_loader::BinarizeMode::Dither => {
                                    "Floyd-Steinberg error diffusion — smooth grayscale photo gradients"
                                }
                                ptouch_render::image_loader::BinarizeMode::Atkinson => {
                                    "Atkinson dithering — higher contrast & cleaner highlights on thermal tape"
                                }
                                ptouch_render::image_loader::BinarizeMode::Halftone => {
                                    "45° clustered-dot halftone screen — classic printed dot shading"
                                }
                                ptouch_render::image_loader::BinarizeMode::Bayer => {
                                    "4×4 Bayer ordered dither — crisp geometric crosshatch shading"
                                }
                                ptouch_render::image_loader::BinarizeMode::Hybrid => {
                                    "Dual-zone shading: keeps dark stripes/outlines solid black and light regions pure white while shading midtones with a separate dithering or halftone mode"
                                }
                            };
                            ui.selectable_value(&mut tone.binarize, mode, mode.label())
                                .on_hover_text(tip);
                        }
                    })
                    .response
                    .on_hover_text("Choose how grayscale/color pixels convert into 1-bit thermal ink");
            });

            if tone.binarize == ptouch_render::image_loader::BinarizeMode::Hybrid {
                ui.horizontal(|ui| {
                    ui.label("Midtone shade:");
                    egui::ComboBox::from_id_salt("image_hybrid_midtone_mode")
                        .selected_text(tone.midtone_shade.label())
                        .width((ui.available_width() - 8.0).max(100.0))
                        .show_ui(ui, |ui| {
                            for &m in ptouch_render::image_loader::MidtoneShadeMode::ALL {
                                ui.selectable_value(&mut tone.midtone_shade, m, m.label());
                            }
                        })
                        .response
                        .on_hover_text("Dithering or halftone shading applied only to midtone interior areas between Black clip and White clip");
                });
                ui.horizontal(|ui| {
                    ui.label("Solid black ≤");
                    if ui
                        .add(
                            egui::Slider::new(&mut tone.black_clip, 0..=250)
                                .show_value(true)
                                .clamping(egui::SliderClamping::Always),
                        )
                        .on_hover_text("Pixels this dark or darker stay 100% solid black ink (stripes, eyes, outlines)")
                        .changed()
                        && tone.black_clip >= tone.white_clip
                    {
                        tone.white_clip = tone.black_clip.saturating_add(5);
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Pure white ≥");
                    if ui
                        .add(
                            egui::Slider::new(&mut tone.white_clip, 5..=255)
                                .show_value(true)
                                .clamping(egui::SliderClamping::Always),
                        )
                        .on_hover_text("Pixels this bright or brighter stay 100% pure white paper (highlights & background)")
                        .changed()
                        && tone.white_clip <= tone.black_clip
                    {
                        tone.black_clip = tone.white_clip.saturating_sub(5);
                    }
                });
            }

            // Adjustable Blackpoint / Clip Threshold / Midtone Exposure slider (0..=255)
            ui.horizontal(|ui| {
                let mut thresh_val = tone.threshold.unwrap_or(128);
                let label = match tone.binarize {
                    ptouch_render::image_loader::BinarizeMode::Threshold => "Blackpoint:",
                    ptouch_render::image_loader::BinarizeMode::Hybrid => "Midtone exp:",
                    _ => "Exposure:",
                };
                ui.label(label);
                let slider_resp = ui
                    .add(
                        egui::Slider::new(&mut thresh_val, 0..=255)
                            .show_value(true)
                            .clamping(egui::SliderClamping::Always),
                    )
                    .on_hover_text(
                        "Adjust blackpoint / midtone exposure (higher = darker ink, lower = lighter ink)",
                    );
                if slider_resp.changed() {
                    tone.threshold = Some(thresh_val);
                    if tone.binarize == ptouch_render::image_loader::BinarizeMode::Auto {
                        tone.binarize = ptouch_render::image_loader::BinarizeMode::Threshold;
                    }
                }
                if tone.threshold.is_some()
                    && ui
                        .small_button("Auto")
                        .on_hover_text("Reset back to neutral default")
                        .clicked()
                {
                    tone.threshold = None;
                }
            });

            let uses_halftone = tone.binarize
                == ptouch_render::image_loader::BinarizeMode::Halftone
                || (tone.binarize == ptouch_render::image_loader::BinarizeMode::Hybrid
                    && tone.midtone_shade
                        == ptouch_render::image_loader::MidtoneShadeMode::Halftone);
            if uses_halftone {
                ui.horizontal(|ui| {
                    ui.label("Dot size:");
                    ui.add(
                        egui::Slider::new(&mut tone.halftone_cell, 3..=10)
                            .suffix(" px")
                            .clamping(egui::SliderClamping::Always),
                    )
                    .on_hover_text("Halftone dot cell pitch in pixels (smaller = finer dots, larger = bolder comic dots)");
                });
            }

            ui.checkbox(&mut tone.clean_background, "Keep clean white/black background")
                .on_hover_text(
                    "Detect solid white or black backgrounds (and pure white/black areas) so dithering and halftone shading never speckle them",
                );
            ui.checkbox(&mut tone.invert, "Invert black / white")
                .on_hover_text("Swap printed ink and white tape background for this image");

            if *tone != before_tone {
                *bitmap = None;
                *coverage = None;
                changed = true;
            }

            ui.add_space(4.0);
            if ui.add_enabled(state.is_free_layout(), egui::Checkbox::new(preserve_alpha, "Use image transparency"))
                .on_hover_text("Transparent pixels pass through; opaque white covers lower layers. Partial alpha becomes monochrome coverage.")
                .changed() {
                *bitmap = None; *coverage = None; changed = true;
            }
            ui.horizontal(|ui| {
                if let Some(path) = path.clone()
                    && ui
                        .button("Reload")
                        .on_hover_text("Reload image bytes from disk")
                        .clicked()
                {
                    if load_image_into(&path, image_data, bitmap) {
                        *coverage = None;
                        *bitmap = None;
                        changed = true;
                    } else {
                        state.status_message = format!("Image load error: {}", path.display());
                    }
                }
                if ui
                    .button("Change File...")
                    .on_hover_text("Replace this image with another file")
                    .clicked()
                    && let Some(new_path) = crate::widgets::image_file_dialog().pick_file()
                {
                    if load_image_into(&new_path, image_data, bitmap) {
                        *path = Some(new_path);
                        *coverage = None;
                        *bitmap = None;
                        changed = true;
                    } else {
                        state.status_message = format!("Image load error: {}", new_path.display());
                    }
                }
            });
        }
        ObjectContent::Line { pattern } => {
            ui.label("Printed line");
            changed |= show_stroke_pattern(ui, pattern);
            ui.small("Printed guide only; does not operate the cutter.");
        }
        ObjectContent::Shape { style } => {
            ui.label("Shape");
            egui::ComboBox::from_id_salt("shape_kind")
                .selected_text(match style.kind {
                    ptouch_render::shape::ShapeKind::Rectangle => "Rectangle",
                    ptouch_render::shape::ShapeKind::Ellipse => "Ellipse",
                    ptouch_render::shape::ShapeKind::Triangle => "Triangle",
                })
                .show_ui(ui, |ui| {
                    for (kind, label) in [
                        (ptouch_render::shape::ShapeKind::Rectangle, "Rectangle"),
                        (ptouch_render::shape::ShapeKind::Ellipse, "Ellipse"),
                        (ptouch_render::shape::ShapeKind::Triangle, "Triangle"),
                    ] {
                        changed |= ui.selectable_value(&mut style.kind, kind, label).changed();
                    }
                });
            if style.kind == ptouch_render::shape::ShapeKind::Ellipse
                && ui.button("Make circle").clicked()
                && let Some(c) = &mut object.content_box
            {
                let side = c.width_mm.min(c.height_mm);
                c.width_mm = side;
                c.height_mm = side;
                changed = true;
            }
            ui.horizontal(|ui| {
                ui.label("Fill:");
                for (fill, label) in [
                    (ptouch_render::shape::ShapeFill::None, "None"),
                    (ptouch_render::shape::ShapeFill::Ink, "Ink"),
                    (ptouch_render::shape::ShapeFill::Paper, "Tape"),
                ] {
                    changed |= ui.selectable_value(&mut style.fill, fill, label).changed();
                }
            });
            ui.horizontal(|ui| {
                ui.label("Stroke:");
                changed |= ui
                    .add(
                        crate::widgets::decimal_drag(&mut style.stroke_width_mm)
                            .range(0.0..=1000.0)
                            .speed(0.1)
                            .min_decimals(2)
                            .suffix(" mm"),
                    )
                    .changed();
            });
            changed |= show_stroke_pattern(ui, &mut style.pattern);
            ui.small("Tape fill covers lower layers. None keeps the inside transparent.");
        }
        ObjectContent::Frame { style } => {
            ui.label("Frame");
            egui::ComboBox::from_id_salt("frame_kind")
                .selected_text(style.kind.label())
                .show_ui(ui, |ui| {
                    ui.weak("Geometric");
                    for &kind in ptouch_render::frame::FrameKind::GEOMETRIC {
                        changed |= ui
                            .selectable_value(&mut style.kind, kind, kind.label())
                            .changed();
                    }
                    ui.separator();
                    ui.weak("Decorative");
                    for &kind in ptouch_render::frame::FrameKind::DECORATIVE {
                        changed |= ui
                            .selectable_value(&mut style.kind, kind, kind.label())
                            .changed();
                    }
                });
            ui.horizontal(|ui| {
                ui.label("Fill:");
                for (fill, label) in [
                    (ptouch_render::frame::FrameFill::None, "Transparent"),
                    (ptouch_render::frame::FrameFill::Paper, "Tape"),
                ] {
                    changed |= ui.selectable_value(&mut style.fill, fill, label).changed();
                }
            });
            ui.horizontal(|ui| {
                ui.label("Stroke:");
                changed |= ui
                    .add(
                        crate::widgets::decimal_drag(&mut style.stroke_width_mm)
                            .range(0.05..=20.0)
                            .speed(0.05)
                            .min_decimals(2)
                            .suffix(" mm"),
                    )
                    .changed();
            });
            ui.horizontal(|ui| {
                ui.label("Corner:");
                changed |= ui
                    .add(
                        crate::widgets::decimal_drag(&mut style.corner_size_mm)
                            .range(0.5..=50.0)
                            .speed(0.1)
                            .min_decimals(2)
                            .suffix(" mm"),
                    )
                    .changed();
            });
            ui.small("Tape fill covers lower layers inside the frame silhouette.");
        }
        ObjectContent::Table { table } => {
            let (table_changed, new_box) = show_table_properties(ui, table, state);
            changed |= table_changed;
            sync_table_box = new_box;
        }
        ObjectContent::Barcode { spec } => {
            changed |= show_barcode_properties(ui, spec);
        }
        ObjectContent::CutMark => {
            ui.label("Cut mark");
            ui.small("A printed guide only; it does not trigger the cutter.");
        }
        ObjectContent::Padding => {
            ui.label("Blank allocation (converted padding)");
            ui.small("Keeps its extent and can anchor relative objects. Use positions or gaps for new spacing.");
        }
    }
    if let Some(va) = free_v_align_clicked {
        changed |= crate::alignment::align_free_vertical(object, state.printable_height_mm(), va);
    }
    if let Some(ha) = free_h_align_clicked {
        changed |=
            crate::alignment::align_free_horizontal(object, state.active_usable_width_mm(), ha);
    }
    if let Some((width_mm, height_mm)) = sync_table_box
        && let Some(content_box) = &mut object.content_box
    {
        content_box.width_mm = width_mm;
        content_box.height_mm = height_mm;
    }
    if matches!(
        object.content,
        ObjectContent::Text { .. } | ObjectContent::Image { .. }
    ) {
        ui.separator();
        changed |= show_object_border_buttons(ui, object, &resolved);
        if let Some(border) = &mut object.border {
            let before = border.clone();
            for (label, value, min) in [
                ("Border width", &mut border.width_mm, 0.01),
                ("Border spacing", &mut border.padding_mm, 0.0),
            ] {
                ui.horizontal(|ui| {
                    ui.label(label);
                    ui.add(
                        crate::widgets::decimal_drag(value)
                            .range(min..=1000.0)
                            .clamp_existing_to_range(false)
                            .speed(0.1)
                            .suffix(" mm"),
                    );
                });
            }
            for (name, value, visible) in [
                (
                    "Dash length",
                    &mut border.pattern.dash_mm,
                    border.pattern.kind == ptouch_render::stroke::PatternKind::Dashed,
                ),
                (
                    "Gap",
                    &mut border.pattern.gap_mm,
                    border.pattern.kind != ptouch_render::stroke::PatternKind::Solid,
                ),
            ] {
                if visible {
                    ui.horizontal(|ui| {
                        ui.label(name);
                        ui.add(
                            crate::widgets::decimal_drag(value)
                                .range(0.01..=1000.0)
                                .speed(0.1)
                                .suffix(" mm"),
                        );
                    });
                }
            }
            changed |= *border != before;
            ui.small("Follows this object. Spacing is inside the printed border.");
            if let (Some(c), Ok(inset)) = (&object.content_box, border.inset_mm(state.target_dpi()))
                && (c.width_mm <= 2.0 * inset || c.height_mm <= 2.0 * inset)
            {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "Enlarge the object or reduce border spacing.",
                );
            }
        }
    }
    ui.separator();
    ui.label("Object rotation:");
    let mut rotation = object.rotation;
    let mut rotation_changed = ui
        .add(
            crate::widgets::decimal_drag(&mut rotation)
                .speed(1.0)
                .clamp_existing_to_range(false)
                .range(-360.0..=360.0)
                .suffix(" deg"),
        )
        .changed();
    ui.horizontal(|ui| {
        for degrees in [0.0_f32, 45.0, 90.0, 180.0, 270.0] {
            rotation_changed |= ui
                .selectable_value(&mut rotation, degrees, format!("{}", degrees as i32))
                .changed();
        }
    });
    if rotation_changed {
        let pad = object.layout.as_ref().map_or(0.0, |p| p.padding_mm) * 2.0;
        let avail_h = if object
            .layout
            .as_ref()
            .is_some_and(|p| p.placement == ptouch_render::object_layout::Placement::Free)
        {
            (state.printable_height_mm() - pad).max(1.0)
        } else {
            (object.frame.height_mm - pad).max(1.0)
        };
        changed |= set_object_rotation_autofit(object, rotation, &resolved, avail_h);
    }
    changed |= show_flip_controls(ui, &mut object.flip_h, &mut object.flip_v);
    changed
}

fn show_stroke_pattern(
    ui: &mut egui::Ui,
    pattern: &mut ptouch_render::stroke::StrokePattern,
) -> bool {
    use ptouch_render::stroke::PatternKind;
    let before = pattern.clone();
    egui::ComboBox::from_id_salt("stroke_pattern")
        .selected_text(match pattern.kind {
            PatternKind::Solid => "Solid",
            PatternKind::Dashed => "Dashed",
            PatternKind::Dotted => "Dotted",
        })
        .show_ui(ui, |ui| {
            for (kind, label) in [
                (PatternKind::Solid, "Solid"),
                (PatternKind::Dashed, "Dashed"),
                (PatternKind::Dotted, "Dotted"),
            ] {
                ui.selectable_value(&mut pattern.kind, kind, label);
            }
        });
    for (name, value, visible) in [
        (
            "Dash length",
            &mut pattern.dash_mm,
            pattern.kind == PatternKind::Dashed,
        ),
        (
            "Gap",
            &mut pattern.gap_mm,
            pattern.kind != PatternKind::Solid,
        ),
    ] {
        if visible {
            ui.horizontal(|ui| {
                ui.label(name);
                ui.add(
                    crate::widgets::decimal_drag(value)
                        .range(0.01..=1000.0)
                        .speed(0.1)
                        .suffix(" mm"),
                );
            });
        }
    }
    *pattern != before
}

/// Inspector UI for a native table object.
///
/// Returns `(changed, new_box_mm)` where `new_box_mm` asks the caller to sync
/// `content_box` width and height when tracks were added, removed, or resized.
fn show_table_properties(
    ui: &mut egui::Ui,
    table: &mut ptouch_render::table::TableData,
    state: &mut AppState,
) -> (bool, Option<(f64, f64)>) {
    let mut changed = false;
    let mut sync_box = false;

    ui.label("Table");
    ui.horizontal(|ui| {
        ui.label(format!("Rows: {}", table.rows_mm.len()));
        if ui
            .add_enabled(table.rows_mm.len() > 1, egui::Button::new("-"))
            .clicked()
            && table.remove_row()
        {
            changed = true;
            sync_box = true;
        }
        if ui
            .add_enabled(table.rows_mm.len() < 64, egui::Button::new("+"))
            .clicked()
            && table.add_row()
        {
            changed = true;
            sync_box = true;
        }
        if ui.button("Equalize").clicked() {
            table.equalize_rows();
            changed = true;
        }
    });
    ui.horizontal(|ui| {
        ui.label(format!("Cols: {}", table.columns_mm.len()));
        if ui
            .add_enabled(table.columns_mm.len() > 1, egui::Button::new("-"))
            .clicked()
            && table.remove_column()
        {
            changed = true;
            sync_box = true;
        }
        if ui
            .add_enabled(table.columns_mm.len() < 64, egui::Button::new("+"))
            .clicked()
            && table.add_column()
        {
            changed = true;
            sync_box = true;
        }
        if ui.button("Equalize").clicked() {
            table.equalize_columns();
            changed = true;
        }
    });

    ui.horizontal(|ui| {
        ui.label("Fill:");
        for (fill, label) in [
            (ptouch_render::frame::FrameFill::None, "Transparent"),
            (ptouch_render::frame::FrameFill::Paper, "Tape"),
        ] {
            changed |= ui.selectable_value(&mut table.fill, fill, label).changed();
        }
    });
    ui.horizontal(|ui| {
        ui.label("Outer border:");
        changed |= ui
            .add(
                crate::widgets::decimal_drag(&mut table.outer_border_mm)
                    .range(0.0..=20.0)
                    .speed(0.05)
                    .min_decimals(2)
                    .suffix(" mm"),
            )
            .changed();
    });
    changed |= ui
        .push_id("table_outer_pattern", |ui| {
            show_stroke_pattern(ui, &mut table.outer_pattern)
        })
        .inner;
    ui.horizontal(|ui| {
        ui.label("Inner grid:");
        changed |= ui
            .add(
                crate::widgets::decimal_drag(&mut table.inner_grid_mm)
                    .range(0.0..=20.0)
                    .speed(0.05)
                    .min_decimals(2)
                    .suffix(" mm"),
            )
            .changed();
    });
    changed |= ui
        .push_id("table_inner_pattern", |ui| {
            show_stroke_pattern(ui, &mut table.inner_pattern)
        })
        .inner;
    ui.horizontal(|ui| {
        ui.label("Cell padding:");
        changed |= ui
            .add(
                crate::widgets::decimal_drag(&mut table.cell_padding_mm)
                    .range(0.0..=50.0)
                    .speed(0.05)
                    .min_decimals(2)
                    .suffix(" mm"),
            )
            .changed();
    });

    ui.separator();
    let rows = table.rows_mm.len();
    let cols = table.columns_mm.len();
    let clamped = (
        state.selected_table_cell.0.min(rows.saturating_sub(1)),
        state.selected_table_cell.1.min(cols.saturating_sub(1)),
    );
    let active = table.owner_of(clamped.0, clamped.1).unwrap_or(clamped);
    state.selected_table_cell = active;

    ui.label("Cells:");
    egui::ScrollArea::horizontal()
        .id_salt(("table_cell_picker", state.selected_element))
        .show(ui, |ui| {
            egui::Grid::new(("table_cell_grid", state.selected_element))
                .spacing(egui::vec2(2.0, 2.0))
                .show(ui, |ui| {
                    for r in 0..rows {
                        for c in 0..cols {
                            let owner = table.owner_of(r, c).unwrap_or((r, c));
                            let is_selected = owner == active;
                            let caption = if owner != (r, c) {
                                format!("=R{}C{}", owner.0 + 1, owner.1 + 1)
                            } else {
                                let preview = table
                                    .cells
                                    .iter()
                                    .find(|cell| cell.row == r && cell.col == c)
                                    .map(|cell| cell.content.trim())
                                    .unwrap_or("");
                                if preview.is_empty() {
                                    format!("R{}C{}", r + 1, c + 1)
                                } else {
                                    let short: String = preview.chars().take(6).collect();
                                    short
                                }
                            };
                            if ui
                                .add_sized(
                                    [46.0, 22.0],
                                    egui::Button::selectable(is_selected, caption).truncate(),
                                )
                                .on_hover_text(format!("Row {}, Column {}", r + 1, c + 1))
                                .clicked()
                            {
                                state.selected_table_cell = owner;
                            }
                        }
                        ui.end_row();
                    }
                });
        });

    let active = state.selected_table_cell;
    let (row_span, col_span) = table
        .cells
        .iter()
        .find(|cell| cell.row == active.0 && cell.col == active.1)
        .map_or((1, 1), |cell| (cell.row_span, cell.col_span));

    ui.horizontal(|ui| {
        if ui
            .add_enabled(active.1 + col_span < cols, egui::Button::new("Merge right"))
            .clicked()
            && table.merge_right(active.0, active.1)
        {
            changed = true;
        }
        if ui
            .add_enabled(active.0 + row_span < rows, egui::Button::new("Merge down"))
            .clicked()
            && table.merge_down(active.0, active.1)
        {
            changed = true;
        }
        if ui
            .add_enabled(row_span > 1 || col_span > 1, egui::Button::new("Unmerge"))
            .clicked()
            && table.unmerge(active.0, active.1)
        {
            changed = true;
        }
    });

    ui.horizontal(|ui| {
        ui.label(format!("Col {} width:", active.1 + 1));
        if ui
            .add(
                crate::widgets::decimal_drag(&mut table.columns_mm[active.1])
                    .range(0.5..=1000.0)
                    .speed(0.2)
                    .min_decimals(2)
                    .suffix(" mm"),
            )
            .changed()
        {
            changed = true;
            sync_box = true;
        }
    });
    ui.horizontal(|ui| {
        ui.label(format!("Row {} height:", active.0 + 1));
        if ui
            .add(
                crate::widgets::decimal_drag(&mut table.rows_mm[active.0])
                    .range(0.5..=1000.0)
                    .speed(0.2)
                    .min_decimals(2)
                    .suffix(" mm"),
            )
            .changed()
        {
            changed = true;
            sync_box = true;
        }
    });

    ui.separator();
    ui.label(format!(
        "Cell R{}C{} ({}x{}):",
        active.0 + 1,
        active.1 + 1,
        row_span,
        col_span
    ));
    let cell = table.cell_mut(active.0, active.1);
    let editor_id = egui::Id::new((
        "table_cell_editor",
        state.editor_generation,
        state.selected_element,
        active,
    ));
    let mut cell_picked_font: Option<String> = None;
    changed |= crate::rich_text_editor::show_with_base_size(
        ui,
        &mut cell.content,
        &mut cell.styles,
        editor_id,
        &state.font_name,
        cell.font_size.unwrap_or(10.0),
        &state.available_fonts,
        Some(&mut cell.font_size),
        Some(&mut state.font_library),
        crate::font_preview::FontPickerTarget::TableCell,
        Some(&mut state.format_apply_all),
        None,
        None,
        None,
        Some(&mut cell_picked_font),
    );
    if let Some(font) = cell_picked_font {
        state.remember_last_used_font(&font);
    }
    changed |=
        show_unified_alignment_icons(ui, Some(&mut cell.align), &mut cell.vertical_align, None);
    changed |= show_font_properties(
        ui,
        &mut cell.font_size,
        &mut cell.align,
        true,
        false,
        false,
        true,
        None,
        state,
    );
    changed |= ui
        .checkbox(&mut cell.vertical, "Vertical text (top-to-bottom)")
        .changed();
    changed |= show_text_effect_buttons(ui, &mut cell.effect);

    let new_box = sync_box.then(|| (table.total_width_mm(), table.total_height_mm()));
    (changed, new_box)
}

/// Inspector UI for a native 1D/2D barcode object.
fn show_barcode_properties(
    ui: &mut egui::Ui,
    spec: &mut ptouch_render::barcode::BarcodeSpec,
) -> bool {
    use ptouch_render::barcode::{BarcodeSymbology, QrEccLevel};
    let mut changed = false;

    ui.label("Barcode");
    let prev_sym = spec.symbology;
    egui::ComboBox::from_id_salt("barcode_symbology")
        .selected_text(spec.symbology.label())
        .show_ui(ui, |ui| {
            ui.weak("2D Matrix");
            for &sym in BarcodeSymbology::TWO_D {
                changed |= ui
                    .selectable_value(&mut spec.symbology, sym, sym.label())
                    .changed();
            }
            ui.separator();
            ui.weak("1D Linear");
            for &sym in BarcodeSymbology::ONE_D {
                changed |= ui
                    .selectable_value(&mut spec.symbology, sym, sym.label())
                    .changed();
            }
        });
    if spec.symbology != prev_sym {
        spec.human_readable = !spec.symbology.is_2d();
        if spec.validate().is_err() {
            spec.data = spec.symbology.default_sample().into();
        }
    }

    ui.label("Data:");
    let data_edit = ui.add(
        egui::TextEdit::singleline(&mut spec.data).desired_width(ui.available_width().max(80.0)),
    );
    changed |= data_edit.changed();
    if let Err(err) = spec.validate() {
        ui.colored_label(ui.visuals().warn_fg_color, err.to_string());
    } else if spec.data.contains("{{") {
        ui.small("Supports {{var}} template substitution with CLI --set / --csv.");
    }

    changed |= ui.checkbox(&mut spec.quiet_zone, "Quiet zone").changed();
    if !spec.symbology.is_2d() {
        changed |= ui
            .checkbox(&mut spec.human_readable, "Human-readable text")
            .changed();
    }
    if spec.symbology == BarcodeSymbology::Code39 {
        changed |= ui
            .checkbox(&mut spec.check_digit, "Include Mod-43 check digit")
            .changed();
    }
    if spec.symbology == BarcodeSymbology::Itf {
        changed |= ui.checkbox(&mut spec.bearer_bar, "Bearer bars").changed();
    }
    if spec.symbology == BarcodeSymbology::QrCode {
        ui.horizontal_wrapped(|ui| {
            ui.weak("Quick format:");
            if ui
                .small_button("Wi-Fi")
                .on_hover_text("Fill a standard WIFI:T:WPA;S:...;P:...;; template payload")
                .clicked()
            {
                spec.data = ptouch_render::templates::wifi_qr_payload(
                    "MyNetwork",
                    "MyPassword",
                    "WPA",
                    false,
                );
                changed = true;
            }
            if ui
                .small_button("URL")
                .on_hover_text("Fill an https:// URL payload")
                .clicked()
            {
                spec.data = "https://example.com".into();
                changed = true;
            }
            if ui
                .small_button("vCard")
                .on_hover_text("Fill a standard vCard 3.0 contact QR payload")
                .clicked()
            {
                spec.data = ptouch_render::templates::vcard_qr_payload(
                    "Mike",
                    Some("Workshop"),
                    Some("+1-555-0100"),
                    None,
                    None,
                );
                changed = true;
            }
        });
        ui.horizontal(|ui| {
            ui.label("Error correction:");
            egui::ComboBox::from_id_salt("qr_ecc_level")
                .selected_text(spec.ecc_level.label())
                .show_ui(ui, |ui| {
                    for &ecc in QrEccLevel::ALL {
                        changed |= ui
                            .selectable_value(&mut spec.ecc_level, ecc, ecc.label())
                            .changed();
                    }
                });
        });
    }
    ui.horizontal(|ui| {
        ui.label("Background:");
        for (fill, label) in [
            (ptouch_render::frame::FrameFill::Paper, "Tape"),
            (ptouch_render::frame::FrameFill::None, "Transparent"),
        ] {
            changed |= ui.selectable_value(&mut spec.fill, fill, label).changed();
        }
    });
    ui.small("Tape background covers lower layers to preserve scanner contrast.");
    changed
}

/// Read and decode an image file, updating the embedded bytes and render cache.
/// Returns true on success.
fn load_image_into(
    path: &Path,
    image_data: &mut Vec<u8>,
    bitmap: &mut Option<ptouch_render::bitmap::LabelBitmap>,
) -> bool {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) => {
            error!("Image read failed: {}", e);
            return false;
        }
    };
    match image_loader::load_image_from_reader(
        Cursor::new(&bytes),
        &image_loader::ImageLoadOptions::default(),
    ) {
        Ok(bmp) => {
            *image_data = bytes;
            *bitmap = Some(bmp);
            true
        }
        Err(e) => {
            error!("Image decode failed: {}", e);
            false
        }
    }
}

/// Show properties for an image element. Returns true if changed.
fn show_image_properties(ui: &mut egui::Ui, props: ImageProps, state: &mut AppState) -> bool {
    let ImageProps {
        path,
        image_data,
        bitmap,
        rotation,
        target_height,
        flip_h,
        flip_v,
    } = props;
    let mut changed = false;

    ui.label("Image");
    ui.add_space(4.0);

    let file_label = path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "embedded".to_string());
    ui.label(format!("File: {}", file_label));

    if let &mut Some(ref bmp) = bitmap {
        ui.label(format!("Original: {} x {} px", bmp.width(), bmp.height()));
    }

    ui.add_space(4.0);

    // Reload re-reads the original file when its path is still known.
    if let Some(p) = path.clone()
        && ui.button("Reload").clicked()
        && load_image_into(&p, image_data, bitmap)
    {
        info!("Reloaded image: {}", p.display());
        changed = true;
    }

    if ui.button("Change File...").clicked()
        && let Some(new_path) = crate::widgets::image_file_dialog().pick_file()
        && load_image_into(&new_path, image_data, bitmap)
    {
        info!("Changed image to: {}", new_path.display());
        *path = Some(new_path);
        changed = true;
    }

    ui.add_space(8.0);

    // Height sizing (auto = fit to tape, manual = user-specified)
    let mut use_auto = target_height.is_none();
    if ui.checkbox(&mut use_auto, "Auto height").changed() {
        if use_auto {
            *target_height = None;
        } else {
            *target_height = Some(state.tape_width_px);
        }
        changed = true;
    }

    if let Some(h) = target_height {
        ui.horizontal(|ui| {
            ui.label("Height:");
            if ui
                .add(
                    crate::widgets::decimal_drag(h)
                        .speed(1.0)
                        .clamp_existing_to_range(false)
                        .range(1..=1000),
                )
                .changed()
            {
                changed = true;
            }
            ui.label("px");
        });
    }

    ui.add_space(4.0);

    // Rotation
    ui.label("Rotation:");
    ui.horizontal(|ui| {
        if ui
            .add(
                crate::widgets::decimal_drag(rotation)
                    .speed(1.0)
                    .clamp_existing_to_range(false)
                    .range(-360.0..=360.0)
                    .suffix(" deg"),
            )
            .changed()
        {
            state.rotation_input = format!("{}", *rotation as i32);
            changed = true;
        }
    });
    ui.horizontal(|ui| {
        for &deg in &[0.0_f32, 45.0, 90.0, 135.0, 180.0, 270.0] {
            if ui
                .selectable_label((*rotation - deg).abs() < 0.5, format!("{}", deg as i32))
                .clicked()
            {
                *rotation = deg;
                state.rotation_input = format!("{}", deg as i32);
                changed = true;
            }
        }
    });

    // Manual angle input field
    ui.horizontal(|ui| {
        ui.label("Angle:");
        let resp = ui.add(
            egui::TextEdit::singleline(&mut state.rotation_input)
                .desired_width(60.0)
                .hint_text("deg"),
        );
        if resp.lost_focus()
            && ui.input(|i| i.key_pressed(egui::Key::Enter))
            && let Ok(val) = state.rotation_input.parse::<f32>()
        {
            let clamped = val.clamp(-360.0, 360.0);
            *rotation = clamped;
            state.rotation_input = format!("{}", clamped);
            changed = true;
        }
    });

    ui.add_space(4.0);
    changed |= show_flip_controls(ui, flip_h, flip_v);

    changed
}

/// Show properties for a padding element. Returns true if changed.
fn show_padding_properties(ui: &mut egui::Ui, pixels: &mut u32) -> bool {
    let mut changed = false;

    ui.label("Padding");
    ui.add_space(4.0);

    ui.horizontal(|ui| {
        ui.label("Pixels:");
        if ui
            .add(
                crate::widgets::decimal_drag(pixels)
                    .speed(1.0)
                    .clamp_existing_to_range(false)
                    .range(1..=500),
            )
            .changed()
        {
            changed = true;
        }
    });

    ui.add_space(4.0);

    // Quick preset buttons
    ui.horizontal(|ui| {
        for &preset in &[5, 10, 20, 50, 100] {
            if ui.button(format!("{}", preset)).clicked() {
                *pixels = preset;
                changed = true;
            }
        }
    });

    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_width_then_clicking_center_does_not_replay_the_blurred_value() {
        use ptouch_render::object_layout::{self, LayoutOptions, Placement, WidthSizing};

        fn frame(
            context: &egui::Context,
            state: &mut AppState,
            events: Vec<egui::Event>,
        ) -> Vec<(String, egui::Rect)> {
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(280.0, 1200.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| show_properties(ui, state),
            );
            output.textures_delta.clear();
            let mut resolved = state.document();
            object_layout::resolve(
                &mut resolved,
                state.scene_measurement_renderer.as_mut().unwrap(),
            )
            .unwrap();
            state.elements = resolved.elements;
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some((
                        text.galley.text().to_owned(),
                        text.galley.rect.translate(text.pos.to_vec2()),
                    )),
                    _ => None,
                })
                .collect()
        }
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
        for scene in [false, true] {
            let mut state = AppState {
                document_version: if scene { 12 } else { 7 },
                selected_element: Some(0),
                ..Default::default()
            };
            let mut object = LabelObject::text(
                "PORT 01",
                TextBox {
                    x_mm: 1.0,
                    height_mm: 10.0,
                    ..Default::default()
                },
            );
            object.layout = Some(LayoutOptions {
                placement: Placement::Flow,
                width: WidthSizing::Content,
                constrain: false,
                padding_mm: 0.0,
            });
            object.content_box = Some(ContentBox {
                width_mm: 13.8,
                height_mm: 4.0,
                offset_x_mm: 0.0,
                offset_y_mm: 0.0,
            });
            if scene {
                object.scene = Some(Box::new(ptouch_render::scene::SceneOptions {
                    id: 1,
                    layer: 0,
                    anchor: None,
                }));
            }
            object_layout::resolve_object(
                &mut object,
                state.document_version,
                state.design_dpi,
                &state.font_name,
                state
                    .scene_measurement_renderer
                    .get_or_insert_with(ptouch_render::text::TextRenderer::new),
            )
            .unwrap();
            state.elements = vec![LabelElement::Object(object.clone())];
            let context = egui::Context::default();
            let shapes = frame(&context, &mut state, vec![]);
            let width_label = shapes
                .iter()
                .find(|(text, _)| text == "Object width")
                .unwrap()
                .1;
            let width = shapes
                .iter()
                .find(|(text, rect)| {
                    text.ends_with(" mm")
                        && rect.min.x > width_label.max.x
                        && (rect.center().y - width_label.center().y).abs() < 3.0
                })
                .unwrap()
                .1;
            let align_label = shapes.iter().find(|(text, _)| text == "Align:").unwrap().1;
            // Second Word-style justification icon right of "Align:" is Center.
            let center_pos = egui::pos2(
                align_label.max.x + 3.0 + 26.0 + 3.0 + 13.0,
                align_label.center().y,
            );
            frame(&context, &mut state, click(width.center()));
            frame(&context, &mut state, vec![]);
            frame(&context, &mut state, vec![egui::Event::Text("12.0".into())]);
            assert_eq!(
                state.elements[0].as_object().unwrap().content_box,
                object.content_box
            );
            frame(&context, &mut state, click(center_pos));
            for _ in 0..4 {
                frame(&context, &mut state, vec![]);
            }
            let result = state.elements[0].as_object().unwrap();
            let content = result.content_box.as_ref().unwrap();
            assert_eq!(content.offset_x_mm, 0.0);
            assert_eq!(result.frame.width_mm, content.width_mm);
            // One proportional edit, with no second shrink from a stale buffer.
            assert!((content.height_mm - 4.0 * 12.0 / object.frame.width_mm).abs() < 1e-9);
        }
    }

    #[test]
    fn attached_properties_normalize_a_stale_layout_target_without_editing_the_document() {
        let mut state = AppState::default();
        state.add_text();
        assert!(state.add_overlay_text(0));
        state.canvas_edit_target = CanvasEditTarget::Slot;
        state.needs_rerender = false;
        let before = state.document();
        let context = egui::Context::default();
        let mut output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(360.0, 1600.0),
                )),
                ..Default::default()
            },
            |ui| show_properties(ui, &mut state),
        );
        output.textures_delta.clear();
        assert_eq!(state.canvas_edit_target, CanvasEditTarget::Content);
        assert_eq!(state.document(), before);
        assert!(!state.needs_rerender);
        assert!(!output.shapes.iter().any(|shape| matches!(
            &shape.shape,
            egui::Shape::Text(text)
                if text.galley.text() == "Adjust layout…"
                    || text.galley.text() == "Done adjusting layout"
        )));
    }

    #[test]
    fn viewing_properties_does_not_clamp_an_existing_design() {
        let frame = TextBox {
            width_mm: 0.08,
            height_mm: 20.0,
            y_mm: 3.0,
            ..TextBox::default()
        };
        let mut object = LabelObject::text("Text", frame.clone());
        object.rotation = 370.0;
        if let ObjectContent::Text { font_size, .. } = &mut object.content {
            *font_size = Some(300.0);
        }
        let mut independent = object.clone();
        independent.content_box = Some(ContentBox {
            width_mm: 0.08,
            height_mm: 20.0,
            offset_x_mm: -12_000.0,
            offset_y_mm: 15_000.0,
        });
        for (version, element) in [
            (4, LabelElement::Object(independent)),
            (3, LabelElement::Object(object)),
            (
                2,
                LabelElement::Text {
                    content: "Legacy".into(),
                    font_size: Some(300.0),
                    align: TextAlign::Left,
                    rotation: 370.0,
                    flip_h: false,
                    flip_v: false,
                    text_box: Some(frame),
                },
            ),
            (
                1,
                LabelElement::Text {
                    content: "Legacy natural".into(),
                    font_size: Some(300.0),
                    align: TextAlign::Left,
                    rotation: 370.0,
                    flip_h: false,
                    flip_v: false,
                    text_box: None,
                },
            ),
        ] {
            for target in [CanvasEditTarget::Content, CanvasEditTarget::Slot] {
                let mut state = AppState {
                    document_version: version,
                    elements: vec![element.clone()],
                    selected_element: Some(0),
                    canvas_edit_target: target,
                    needs_rerender: false,
                    ..AppState::default()
                };
                let before = state.document().to_toml_string().unwrap();
                let context = egui::Context::default();
                let mut output = context.run_ui(egui::RawInput::default(), |ui| {
                    show_properties(ui, &mut state);
                });
                output.textures_delta.clear();
                assert_eq!(state.document().to_toml_string().unwrap(), before);
                assert_eq!(state.document_version, version);
                assert!(!state.needs_rerender);
            }
        }
    }

    #[test]
    fn rotating_auto_fit_pins_previous_geometry_then_preserves_it() {
        let mut object = LabelObject::text("PORT1", TextBox::default());
        let old_slot = object.frame.clone();
        let previous = ContentBox {
            width_mm: 8.7,
            height_mm: 3.9,
            offset_x_mm: 0.5,
            offset_y_mm: -0.2,
        };
        assert!(!set_object_rotation(&mut object, 0.0, &previous));
        assert!(object.content_box.is_none());
        assert!(set_object_rotation(&mut object, 45.0, &previous));
        assert_eq!(object.content_box, Some(previous.clone()));
        let stale_preview = ContentBox {
            width_mm: 1.0,
            ..previous.clone()
        };
        assert!(set_object_rotation(&mut object, 90.0, &stale_preview));
        assert_eq!(object.content_box, Some(previous));
        assert_eq!(object.frame, old_slot);
    }

    #[test]
    fn changing_position_modes_keeps_exact_physical_position() {
        let mut frame = TextBox {
            x_mm: 18.0,
            ..TextBox::default()
        };
        assert!(switch_position_mode(&mut frame, PositionMode::Relative, 15.0).unwrap());
        assert_eq!(frame.gap_mm, 3.0);
        assert!(switch_position_mode(&mut frame, PositionMode::Absolute, 15.0).unwrap());
        assert_eq!(frame.x_mm, 18.0);
    }

    #[test]
    fn overlapping_frame_cannot_silently_jump_when_made_relative() {
        let mut frame = TextBox {
            x_mm: 12.0,
            ..TextBox::default()
        };
        let original = frame.clone();
        assert!(switch_position_mode(&mut frame, PositionMode::Relative, 15.0).is_err());
        assert_eq!(frame, original);
    }
}

#[cfg(test)]
mod multiple_selection_panel_tests {
    use super::*;
    fn frame(
        ctx: &egui::Context,
        state: &mut AppState,
        events: Vec<egui::Event>,
    ) -> Vec<(String, egui::Rect)> {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 900.0),
                )),
                events,
                ..Default::default()
            },
            |ui| show_properties(ui, state),
        );
        output.textures_delta.clear();
        output
            .shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Text(text) => Some((
                    text.galley.text().into(),
                    text.galley.rect.translate(text.pos.to_vec2()),
                )),
                _ => None,
            })
            .collect()
    }
    #[test]
    fn common_dimensions_stay_open_when_history_changes_selection_revision() {
        let ctx = egui::Context::default();
        ctx.style_mut_of(egui::Theme::Dark, |style| style.animation_time = 0.0);
        ctx.style_mut_of(egui::Theme::Light, |style| style.animation_time = 0.0);
        let mut state = AppState::default();
        state.add_text();
        state.add_text();
        state.set_selected_indices(&[0, 1], Some(0));
        let text = frame(&ctx, &mut state, Vec::new());
        let pos = text
            .iter()
            .find(|(text, _)| text == "Content dimensions")
            .unwrap()
            .1
            .center();
        frame(
            &ctx,
            &mut state,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                },
            ],
        );
        let text = frame(&ctx, &mut state, Vec::new());
        assert!(text.iter().any(|(text, _)| text == "Width"));
        let document = state.document();
        state.restore_document(document);
        state.set_selected_indices(&[0, 1], Some(0));
        let text = frame(&ctx, &mut state, Vec::new());
        assert!(text.iter().any(|(text, _)| text == "Width"));
    }

    #[test]
    fn rotating_auto_width_text_resizes_to_fit_printable_height() {
        use ptouch_render::document::{LabelObject, ObjectContent};
        use ptouch_render::object_layout::{LayoutOptions, Placement, WidthSizing};

        let mut object = LabelObject {
            frame: TextBox::default(),
            content_box: None,
            layout: Some(LayoutOptions {
                placement: Placement::Free,
                width: WidthSizing::Content,
                padding_mm: 0.0,
                ..LayoutOptions::default()
            }),
            sequence: None,
            scene: None,
            rotation: 0.0,
            flip_h: false,
            flip_v: false,
            border: None,
            content: ObjectContent::Text {
                content: "LONG TEXT".into(),
                font_size: None,
                align: TextAlign::Left,
                styles: Vec::new(),
                line_spacing: ptouch_render::text::DEFAULT_LINE_SPACING,
                vertical: false,
                effect: ptouch_render::text::TextEffect::default(),
            },
        };
        let resolved = ContentBox {
            width_mm: 40.0,
            height_mm: 16.0,
            offset_x_mm: 0.0,
            offset_y_mm: 0.0,
        };
        assert!(set_object_rotation_autofit(
            &mut object,
            90.0,
            &resolved,
            18.0
        ));
        let c = object.content_box.as_ref().unwrap();
        assert!(
            c.width_mm <= 18.01,
            "expected rotated auto-width text to shrink to <=18mm, got {}",
            c.width_mm
        );
        assert!(((c.width_mm / c.height_mm) - 2.5).abs() < 0.02);

        assert!(set_object_rotation_autofit(
            &mut object,
            0.0,
            &resolved,
            18.0
        ));
        let c2 = object.content_box.as_ref().unwrap();
        assert!((c2.height_mm - 18.0).abs() < 0.05);
    }
}
