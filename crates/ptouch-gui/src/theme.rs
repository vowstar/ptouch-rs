// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Visual design tokens and theme application.
#![allow(dead_code)]
//!
//! One dark, layered palette with a single accent hue and semantic status
//! colors, applied through egui's `Visuals`/`Style` so every panel inherits
//! the same system instead of raw default-widget styling. Call [`apply`] once
//! at startup; panels then only need layout changes, not color ones.

use egui::{Color32, CornerRadius, Stroke, Visuals};

// ---------------------------------------------------------------------------
// Palette tokens
// ---------------------------------------------------------------------------

/// Deepest layer: window background and canvas wells.
pub const WINDOW_BG: Color32 = Color32::from_rgb(0x16, 0x17, 0x1b);
/// Panel/sidebar background, one step above the window.
pub const PANEL_BG: Color32 = Color32::from_rgb(0x1e, 0x20, 0x26);
/// Raised surfaces: buttons, combos and text edits at rest.
pub const FIELD_BG: Color32 = Color32::from_rgb(0x27, 0x2a, 0x32);
pub const SURFACE: Color32 = FIELD_BG;
/// Hovered raised surface.
pub const FIELD_BG_HOVER: Color32 = Color32::from_rgb(0x2f, 0x33, 0x3d);
pub const SURFACE_HOVER: Color32 = FIELD_BG_HOVER;
/// Pressed / active raised surface.
pub const FIELD_BG_ACTIVE: Color32 = Color32::from_rgb(0x38, 0x3d, 0x49);
/// Subtle separators and outlines.
pub const BORDER: Color32 = Color32::from_rgb(0x2b, 0x2e, 0x37);
/// Stronger outlines for interactive controls at rest. Also the checkbox-box
/// border (egui sources it from `inactive.bg_stroke`), so it must clear the
/// panel background by a visible margin.
pub const BORDER_STRONG: Color32 = Color32::from_rgb(0x4d, 0x55, 0x66);
/// Toolbar group dividers — brighter than borders so grouping reads at a glance.
pub const DIVIDER: Color32 = Color32::from_rgb(0x62, 0x6a, 0x7a);
/// Primary text.
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xe9, 0xeb, 0xf1);
/// Secondary text: captions, hints and disabled-but-legible states.
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0xb4, 0xba, 0xc6);
/// Muted metadata text.
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x82, 0x89, 0x97);
/// The single accent hue: selection, toggles-on and primary actions.
pub const ACCENT: Color32 = Color32::from_rgb(0x4f, 0x8c, 0xff);
/// Accent hover tint.
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0x6d, 0xa2, 0xff);
/// Subtle accent surface tint for badges and active chips.
pub const ACCENT_SUBTLE: Color32 = Color32::from_rgb(0x25, 0x37, 0x5c);
/// Semantic status colors (status bar, printer states).
pub const SUCCESS: Color32 = Color32::from_rgb(0x4a, 0xc2, 0x77);
pub const WARNING: Color32 = Color32::from_rgb(0xe3, 0xa8, 0x3f);
pub const DANGER: Color32 = Color32::from_rgb(0xe8, 0x5d, 0x52);
/// Accent-tinted surface for open menus and combos.
pub const OPEN_BG: Color32 = Color32::from_rgb(0x25, 0x37, 0x5c);
/// Solid knob color for toggle switches.
pub const KNOB: Color32 = Color32::from_rgb(0xf2, 0xf4, 0xf8);
/// Canvas drafting-mat well behind the physical tape preview.
pub const CANVAS_BG: Color32 = Color32::from_rgb(0x24, 0x27, 0x30);
/// Subtle card surface inside elevated dialogs (e.g. Batch Review rows).
pub const CARD_BG: Color32 = Color32::from_rgb(0x1a, 0x1c, 0x22);
/// Ruler gutter surface along the top/left edges of the canvas.
pub const RULER_BG: Color32 = Color32::from_rgb(0x1b, 0x1d, 0x23);
/// Non-printable tape margin tint on the canvas schematic.
pub const TAPE_MARGIN_BG: Color32 = Color32::from_rgb(0x47, 0x4c, 0x59);
/// Printable-band highlight in the Y ruler gutter.
pub const RULER_PRINTABLE_BG: Color32 = Color32::from_rgb(0x31, 0x36, 0x43);
/// Full-tape band highlight in the Y ruler gutter.
pub const RULER_TAPE_BG: Color32 = Color32::from_rgb(0x26, 0x2a, 0x34);

/// Apply the application theme to `ctx`. Idempotent; call once at startup.
pub fn apply(ctx: &egui::Context) {
    let mut v = Visuals::dark();

    // --- layered surfaces ---------------------------------------------------
    v.window_fill = WINDOW_BG;
    v.panel_fill = PANEL_BG;
    v.faint_bg_color = Color32::from_rgb(0x23, 0x26, 0x2d);
    v.extreme_bg_color = WINDOW_BG;
    v.text_edit_bg_color = Some(FIELD_BG);
    v.code_bg_color = WINDOW_BG;

    // --- text hierarchy ------------------------------------------------------
    // Captions and hints use the weak color; keep it legible on dark surfaces.
    v.weak_text_color = Some(TEXT_SECONDARY);
    v.hyperlink_color = ACCENT_HOVER;
    v.warn_fg_color = WARNING;
    v.error_fg_color = DANGER;

    // --- widget states -------------------------------------------------------
    let radius = CornerRadius::same(6);
    {
        let w = &mut v.widgets.noninteractive;
        w.bg_fill = FIELD_BG;
        w.weak_bg_fill = FIELD_BG;
        w.bg_stroke = Stroke::new(1.0, BORDER);
        w.corner_radius = radius;
        w.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    }
    {
        let w = &mut v.widgets.inactive;
        w.bg_fill = FIELD_BG;
        w.weak_bg_fill = FIELD_BG;
        w.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
        w.corner_radius = radius;
        w.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    }
    {
        let w = &mut v.widgets.hovered;
        w.bg_fill = FIELD_BG_HOVER;
        w.weak_bg_fill = FIELD_BG_HOVER;
        w.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
        w.corner_radius = radius;
        w.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    }
    {
        let w = &mut v.widgets.active;
        w.bg_fill = FIELD_BG_ACTIVE;
        w.weak_bg_fill = FIELD_BG_ACTIVE;
        w.bg_stroke = Stroke::new(1.0, ACCENT);
        w.corner_radius = radius;
        w.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    }
    {
        let w = &mut v.widgets.open;
        w.bg_fill = OPEN_BG;
        w.weak_bg_fill = OPEN_BG;
        w.bg_stroke = Stroke::new(1.0, ACCENT);
        w.corner_radius = radius;
        w.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    }

    // --- selection / accent ----------------------------------------------------
    // `selection.stroke` supplies the foreground text color of selected
    // `selectable_label` / `selectable_value` chips; white ensures crisp contrast
    // against `ACCENT`.
    v.selection.bg_fill = ACCENT;
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);

    // --- chrome ------------------------------------------------------------------
    v.window_corner_radius = CornerRadius::same(8);
    v.menu_corner_radius = CornerRadius::same(6);
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.button_frame = true;
    v.collapsing_header_frame = false;

    ctx.set_visuals(v);

    // --- rhythm & type scale -----------------------------------------------------
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 5.0);
        style.spacing.window_margin = egui::Margin::same(10);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.menu_margin = egui::Margin::same(8);
        // Captions rendered around 9 px and were illegible; 11 px keeps the
        // hierarchy without shouting.
        style
            .text_styles
            .insert(egui::TextStyle::Small, egui::FontId::proportional(11.0));
    });
}
