// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Extensive P-Touch symbol, signage, electrical diagram, and Unicode library.
//!
//! Combines crisp monochrome vector SVG icons (electrical/wiring, ISO safety
//! warnings, prohibited/mandatory signage, electronics/IT/AV, hardware/tools)
//! rendered via `ptouch-render`'s built-in SVG loader (so they are razor-sharp
//! at 180 and 360 DPI with zero missing-font tofu) with categorized Unicode
//! sets (large arrows, math, Greek, superscript/subscript, currency, marks)
//! and an arbitrary Unicode / `U+XXXX` codepoint inserter.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub use ptouch_render::icons::{
    SymbolCategory, UNICODE_SYMBOLS, UnicodeSymbol, VECTOR_ICONS, VectorIcon,
};

use crate::state::AppState;

/// Persistent UI state for the Symbol & Icon Library picker.
#[derive(Debug, Default)]
pub struct SymbolPickerState {
    pub open: bool,
    pub category: SymbolCategory,
    pub search: String,
    pub custom_input: String,
    pub custom_error: Option<String>,
}

#[derive(Default)]
struct IconThumbCache {
    textures: HashMap<&'static str, Option<egui::TextureHandle>>,
}

fn icon_cache(ctx: &egui::Context) -> Arc<Mutex<IconThumbCache>> {
    let id = egui::Id::new("ptouch_vector_icon_thumbs");
    ctx.data_mut(|d| {
        d.get_temp_mut_or_insert_with(id, || Arc::new(Mutex::new(IconThumbCache::default())))
            .clone()
    })
}

fn get_or_render_icon_thumb(
    ctx: &egui::Context,
    icon: &'static VectorIcon,
    budget: &mut usize,
) -> Option<egui::TextureHandle> {
    let arc = icon_cache(ctx);
    let mut guard = arc.lock().ok()?;
    if let Some(existing) = guard.textures.get(icon.id) {
        return existing.clone();
    }
    if *budget == 0 {
        ctx.request_repaint();
        return None;
    }
    *budget -= 1;

    let svg = icon.to_svg();
    let opts = ptouch_render::image_loader::ImageLoadOptions {
        target_height: Some(40),
        ..Default::default()
    };
    let handle = match ptouch_render::image_loader::load_image_from_reader(svg.as_bytes(), &opts) {
        Ok(loaded) => {
            let w = loaded.width() as usize;
            let h = loaded.height() as usize;
            let mut rgba = vec![0u8; w * h * 4];
            for y in 0..h {
                for x in 0..w {
                    if loaded.get_pixel(x as u32, y as u32) {
                        let off = (y * w + x) * 4;
                        rgba[off] = 0xe9;
                        rgba[off + 1] = 0xeb;
                        rgba[off + 2] = 0xf1;
                        rgba[off + 3] = 0xff;
                    }
                }
            }
            let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
            Some(ctx.load_texture(
                format!("vec_icon_{}", icon.id),
                img,
                egui::TextureOptions::LINEAR,
            ))
        }
        Err(_) => None,
    };
    guard.textures.insert(icon.id, handle.clone());
    handle
}

/// Parse either raw Unicode text (`"Ω"`, `"⚡"`) or hex codepoint notation
/// (`"U+2126"`, `"0x2126"`, `"u+1f50c"`).
pub fn parse_custom_unicode(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Enter a character or U+XXXX codepoint".into());
    }
    if let Some(hex) = trimmed
        .strip_prefix("U+")
        .or_else(|| trimmed.strip_prefix("u+"))
        .or_else(|| trimmed.strip_prefix("0x"))
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        let cp = u32::from_str_radix(hex.trim(), 16)
            .map_err(|_| format!("Invalid hex codepoint: {trimmed}"))?;
        let ch = char::from_u32(cp)
            .ok_or_else(|| format!("Codepoint U+{cp:04X} is not a valid Unicode character"))?;
        return Ok(ch.to_string());
    }
    Ok(trimmed.to_string())
}

/// Render the searchable, categorized Symbol & Icon Library window.
pub fn show_symbol_picker(ctx: &egui::Context, state: &mut AppState) {
    if !state.symbol_picker.open {
        return;
    }

    let mut open = true;
    let mut insert_icon: Option<&'static VectorIcon> = None;
    let mut insert_glyph: Option<String> = None;

    let frame = egui::Frame::window(&ctx.global_style())
        .fill(crate::theme::PANEL_BG)
        .stroke(egui::Stroke::new(1.0, crate::theme::BORDER_STRONG))
        .inner_margin(egui::Margin::same(14));

    let max_win =
        (ctx.content_rect().size() - egui::vec2(24.0, 24.0)).max(egui::vec2(380.0, 320.0));

    egui::Window::new("Symbols, Signage & Icons")
        .open(&mut open)
        .frame(frame)
        .fade_in(false)
        .order(egui::Order::Foreground)
        .default_size((640.0_f32.min(max_win.x), 500.0_f32.min(max_win.y)))
        .min_size((380.0, 320.0))
        .max_size(max_win)
        .resizable(true)
        .show(ctx, |ui| {
            // Search bar (elastic full-width — never overlaps the hint text)
            ui.horizontal(|ui| {
                ui.label("Search:");
                let has_query = !state.symbol_picker.search.is_empty();
                let reserve = if has_query { 30.0 } else { 4.0 };
                let input_w = (ui.available_width() - reserve).max(120.0);
                ui.add(
                    egui::TextEdit::singleline(&mut state.symbol_picker.search)
                        .desired_width(input_w)
                        .hint_text("e.g. ground, voltage, wifi, omega, arrow…"),
                );
                if has_query
                    && ui
                        .small_button("×")
                        .on_hover_text("Clear search")
                        .clicked()
                {
                    state.symbol_picker.search.clear();
                }
            });
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(
                        "Click any icon or symbol to insert onto the active label",
                    )
                    .small()
                    .color(crate::theme::TEXT_MUTED),
                )
                .wrap(),
            );

            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                for cat in SymbolCategory::ALL {
                    ui.selectable_value(&mut state.symbol_picker.category, cat, cat.label());
                }
            });

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);

            let query = state.symbol_picker.search.trim().to_lowercase();
            let active_cat = state.symbol_picker.category;

            let matching_icons: Vec<&'static VectorIcon> = VECTOR_ICONS
                .iter()
                .filter(|ic| {
                    (active_cat == SymbolCategory::All || ic.category == active_cat)
                        && (query.is_empty()
                            || ic.name.to_lowercase().contains(&query)
                            || ic.keywords.contains(&query))
                })
                .collect();

            let matching_glyphs: Vec<&'static UnicodeSymbol> = UNICODE_SYMBOLS
                .iter()
                .filter(|sym| {
                    (active_cat == SymbolCategory::All || sym.category == active_cat)
                        && (query.is_empty()
                            || sym.name.to_lowercase().contains(&query)
                            || sym.keywords.contains(&query)
                            || sym.glyph.contains(&query))
                })
                .collect();

            let mut budget = 18usize;
            let footer_reserve = if state.symbol_picker.custom_error.is_some() {
                72.0
            } else {
                50.0
            };
            let scroll_h = (ui.available_height() - footer_reserve).max(110.0);
            egui::ScrollArea::vertical()
                .max_height(scroll_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // Leave room for the vertical scrollbar so rows never clip on the right.
                    let content_w = (ui.available_width() - 10.0).max(200.0);

                    if !matching_icons.is_empty() {
                        ui.label(
                            egui::RichText::new(format!(
                                "Vector Icons ({} crisp SVG graphics — razor-sharp at 180 & 360 DPI)",
                                matching_icons.len()
                            ))
                            .small()
                            .strong()
                            .color(crate::theme::TEXT_SECONDARY),
                        );
                        ui.add_space(4.0);
                        let gap = 6.0_f32;
                        let cols = ((content_w + gap) / (92.0 + gap)).floor().max(2.0) as usize;
                        let tile_w = ((content_w - gap * (cols as f32 - 1.0)) / cols as f32)
                            .floor()
                            .max(74.0);
                        let tile_size = egui::vec2(tile_w, 74.0);
                        for row in matching_icons.chunks(cols) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
                                for icon in row {
                                    let (rect, resp) =
                                        ui.allocate_exact_size(tile_size, egui::Sense::click());
                                    let fill = if resp.hovered() {
                                        crate::theme::ACCENT_SUBTLE
                                    } else {
                                        crate::theme::CARD_BG
                                    };
                                    let stroke = if resp.hovered() {
                                        egui::Stroke::new(1.5, crate::theme::ACCENT)
                                    } else {
                                        egui::Stroke::new(1.0, crate::theme::BORDER)
                                    };
                                    ui.painter().rect(
                                        rect,
                                        egui::CornerRadius::same(6),
                                        fill,
                                        stroke,
                                        egui::StrokeKind::Inside,
                                    );
                                    if let Some(tex) =
                                        get_or_render_icon_thumb(ctx, icon, &mut budget)
                                    {
                                        let img_rect = egui::Rect::from_center_size(
                                            egui::pos2(rect.center().x, rect.top() + 26.0),
                                            egui::vec2(36.0, 36.0),
                                        );
                                        ui.painter().image(
                                            tex.id(),
                                            img_rect,
                                            egui::Rect::from_min_max(
                                                egui::Pos2::ZERO,
                                                egui::pos2(1.0, 1.0),
                                            ),
                                            egui::Color32::WHITE,
                                        );
                                    }
                                    let caption_rect = egui::Rect::from_min_max(
                                        egui::pos2(rect.left() + 3.0, rect.bottom() - 21.0),
                                        egui::pos2(rect.right() - 3.0, rect.bottom() - 2.0),
                                    );
                                    ui.painter().with_clip_rect(caption_rect).text(
                                        caption_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        icon.name,
                                        egui::FontId::proportional(10.0),
                                        crate::theme::TEXT_SECONDARY,
                                    );
                                    if resp
                                        .on_hover_text(format!(
                                            "{} (Vector SVG)\nClick to insert onto active label",
                                            icon.name
                                        ))
                                        .clicked()
                                    {
                                        insert_icon = Some(icon);
                                    }
                                }
                            });
                            ui.add_space(gap);
                        }
                        ui.add_space(6.0);
                    }

                    if !matching_glyphs.is_empty() {
                        ui.label(
                            egui::RichText::new(format!(
                                "Unicode Symbols & Characters ({})",
                                matching_glyphs.len()
                            ))
                            .small()
                            .strong()
                            .color(crate::theme::TEXT_SECONDARY),
                        );
                        ui.add_space(4.0);
                        let gap = 4.0_f32;
                        let cols = ((content_w + gap) / (42.0 + gap)).floor().max(4.0) as usize;
                        let btn_w = ((content_w - gap * (cols as f32 - 1.0)) / cols as f32)
                            .floor()
                            .max(36.0);
                        let btn_size = egui::vec2(btn_w, 36.0);
                        for row in matching_glyphs.chunks(cols) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
                                for sym in row {
                                    let btn = egui::Button::new(
                                        egui::RichText::new(sym.glyph).size(18.0),
                                    )
                                    .min_size(btn_size);
                                    if ui
                                        .add(btn)
                                        .on_hover_text(format!(
                                            "{} ({})\nClick to insert",
                                            sym.name, sym.glyph
                                        ))
                                        .clicked()
                                    {
                                        insert_glyph = Some(sym.glyph.to_string());
                                    }
                                }
                            });
                            ui.add_space(gap);
                        }
                    }

                    if matching_icons.is_empty() && matching_glyphs.is_empty() {
                        ui.add_space(20.0);
                        ui.vertical_centered(|ui| {
                            ui.label("No built-in icons matched your search.");
                            ui.small("You can still insert any Unicode character or U+XXXX codepoint below.");
                        });
                    }
                });

            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);

            // Custom Unicode / codepoint inserter (wraps cleanly at narrow widths)
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new("Any Unicode / U+XXXX:")
                        .small()
                        .color(crate::theme::TEXT_SECONDARY),
                );
                let resp = ui
                    .add(
                        egui::TextEdit::singleline(&mut state.symbol_picker.custom_input)
                            .desired_width(140.0)
                            .hint_text("e.g. U+2126 or ⚡"),
                    )
                    .on_hover_text(
                        "Paste any Unicode character(s) or enter a hex codepoint like U+2126 (Ω) or U+2300 (⌀)",
                    );
                let submit = ui
                    .button("Insert")
                    .on_hover_text("Insert this custom Unicode character onto the active label")
                    .clicked()
                    || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                if submit {
                    match parse_custom_unicode(&state.symbol_picker.custom_input) {
                        Ok(ch) => {
                            state.symbol_picker.custom_error = None;
                            insert_glyph = Some(ch);
                        }
                        Err(err) => state.symbol_picker.custom_error = Some(err),
                    }
                }
            });
            if let Some(err) = &state.symbol_picker.custom_error {
                ui.colored_label(crate::theme::DANGER, err);
            }
        });

    state.symbol_picker.open = open;

    if let Some(icon) = insert_icon {
        let svg_bytes = icon.to_svg().into_bytes();
        let path = PathBuf::from(format!("{}.svg", icon.id));
        if state.add_image_bytes(Some(path), svg_bytes) {
            state.status_message = format!("Inserted {} icon", icon.name);
        } else {
            state.status_message = format!("Failed to insert {} icon", icon.name);
        }
    }
    if let Some(glyph) = insert_glyph {
        state.add_symbol(&glyph);
        state.status_message = format!("Inserted symbol {glyph}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_vector_icon_renders_valid_nonempty_svg() {
        let opts = ptouch_render::image_loader::ImageLoadOptions {
            target_height: Some(64),
            ..Default::default()
        };
        assert!(
            VECTOR_ICONS.len() >= 55,
            "expected a rich built-in vector icon library"
        );
        for icon in VECTOR_ICONS {
            let svg = icon.to_svg();
            let bm = ptouch_render::image_loader::load_image_from_reader(svg.as_bytes(), &opts)
                .unwrap_or_else(|e| panic!("icon {} failed SVG load: {e}", icon.id));
            let mut ink = 0usize;
            for y in 0..bm.height() {
                for x in 0..bm.width() {
                    if bm.get_pixel(x, y) {
                        ink += 1;
                    }
                }
            }
            assert!(
                ink > 10,
                "icon {} rendered blank or nearly blank ({ink} ink px)",
                icon.id
            );
        }
    }

    #[test]
    fn parse_custom_unicode_supports_codepoints_and_direct_glyphs() {
        assert_eq!(parse_custom_unicode("U+2126").unwrap(), "Ω");
        assert_eq!(parse_custom_unicode("u+03a9").unwrap(), "Ω");
        assert_eq!(parse_custom_unicode("0x2300").unwrap(), "⌀");
        assert_eq!(parse_custom_unicode("⚡").unwrap(), "⚡");
        assert!(parse_custom_unicode("U+ZZZZ").is_err());
        assert!(parse_custom_unicode("   ").is_err());
    }
}
