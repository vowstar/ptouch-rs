// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Anti-aliased font previews, categorized Font Manager popup, style filters,
//! right-click category assignment, and persistent pinned favorite fonts.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use ptouch_render::font::{FontMeta, FontPreviewRenderer};
use serde::{Deserialize, Serialize};

const DROPDOWN_PREVIEW_HEIGHT: u32 = 24;
const DROPDOWN_PREVIEW_FONT_SIZE: f32 = 17.5;
const DROPDOWN_PREVIEW_MAX_W: u32 = 136;

const MANAGER_PREVIEW_HEIGHT: u32 = 28;
const MANAGER_PREVIEW_FONT_SIZE: f32 = 20.5;
const MANAGER_PREVIEW_MAX_W: u32 = 185;

const MAX_CACHED_TEXTURES: usize = 400;
const MAX_RENDERS_PER_FRAME: usize = 10;

/// Style category assigned automatically or manually via right-click.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum FontCategory {
    SansSerif,
    Serif,
    Monospace,
    Display,
    Handwriting,
    SymbolIcon,
    NonLatin,
    Uncategorized,
}

impl FontCategory {
    pub const ALL: &'static [FontCategory] = &[
        FontCategory::SansSerif,
        FontCategory::Serif,
        FontCategory::Monospace,
        FontCategory::Display,
        FontCategory::Handwriting,
        FontCategory::SymbolIcon,
        FontCategory::NonLatin,
        FontCategory::Uncategorized,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::SansSerif => "Sans-Serif",
            Self::Serif => "Serif",
            Self::Monospace => "Monospace",
            Self::Display => "Display & Heavy",
            Self::Handwriting => "Script & Handwriting",
            Self::SymbolIcon => "Symbols & Icons",
            Self::NonLatin => "Non-Latin Scripts",
            Self::Uncategorized => "Uncategorized",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::SansSerif => "Sans",
            Self::Serif => "Serif",
            Self::Monospace => "Mono",
            Self::Display => "Display",
            Self::Handwriting => "Script",
            Self::SymbolIcon => "Icons",
            Self::NonLatin => "Non-Latin",
            Self::Uncategorized => "Uncat",
        }
    }
}

/// Which font picker opened the floating Font Manager popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FontPickerTarget {
    #[default]
    LabelDefault,
    RichText,
    TableCell,
    MultiSelect,
}

/// Persistent user font organization: pinned favorites + custom category overrides.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FontLibraryState {
    #[serde(default)]
    pub pinned_fonts: Vec<String>,
    #[serde(default)]
    pub category_overrides: BTreeMap<String, FontCategory>,
    #[serde(skip)]
    pub manager_open: bool,
    #[serde(skip)]
    pub manager_target: FontPickerTarget,
    #[serde(skip)]
    pub manager_current: Option<String>,
    #[serde(skip)]
    pub manager_filter: Option<FontCategory>,
    #[serde(skip)]
    pub manager_pinned_only: bool,
    #[serde(skip)]
    pub manager_search: String,
    #[serde(skip)]
    pub dropdown_filter: Option<FontCategory>,
    #[serde(skip)]
    pub pending_pick: Option<(FontPickerTarget, Option<String>)>,
}

impl FontLibraryState {
    pub fn is_pinned(&self, family: &str) -> bool {
        self.pinned_fonts.iter().any(|f| f == family)
    }

    pub fn pin(&mut self, family: &str) {
        if !self.is_pinned(family) {
            self.pinned_fonts.push(family.to_string());
        }
    }

    pub fn unpin(&mut self, family: &str) {
        self.pinned_fonts.retain(|f| f != family);
    }

    pub fn toggle_pin(&mut self, family: &str) {
        if self.is_pinned(family) {
            self.unpin(family);
        } else {
            self.pin(family);
        }
    }

    pub fn category_of(&self, family: &str) -> FontCategory {
        if let Some(&cat) = self.category_overrides.get(family) {
            return cat;
        }
        auto_category_for_name(family)
    }

    pub fn has_category_override(&self, family: &str) -> bool {
        self.category_overrides.contains_key(family)
    }

    pub fn set_category(&mut self, family: &str, category: FontCategory) {
        self.category_overrides.insert(family.to_string(), category);
    }

    pub fn clear_category_override(&mut self, family: &str) {
        self.category_overrides.remove(family);
    }

    pub fn open_manager(&mut self, target: FontPickerTarget, current: Option<&str>) {
        self.manager_target = target;
        self.manager_current = current.map(str::to_string);
        self.manager_open = true;
    }

    pub fn take_pick_for(&mut self, target: FontPickerTarget) -> Option<Option<String>> {
        if self
            .pending_pick
            .as_ref()
            .is_some_and(|(t, _)| *t == target)
        {
            self.pending_pick.take().map(|(_, pick)| pick)
        } else {
            None
        }
    }
}

fn meta_map() -> &'static HashMap<String, FontMeta> {
    static MAP: OnceLock<HashMap<String, FontMeta>> = OnceLock::new();
    MAP.get_or_init(|| {
        ptouch_render::font::list_font_metadata()
            .into_iter()
            .map(|m| (m.family.clone(), m))
            .collect()
    })
}

pub fn auto_category(meta: &FontMeta) -> FontCategory {
    let lower = meta.family.to_lowercase();

    let is_symbol_name = [
        "emoji",
        "symbol",
        "awesome",
        "icon",
        "dingbat",
        "wingding",
        "webding",
        "opensymbol",
        "nerd",
        "codicon",
        "material",
        "feather",
        "math",
        "stix",
        "esstix",
        "marvosym",
        "cmsy",
        "cmex",
        "d050000l",
        "standard symbols",
    ]
    .iter()
    .any(|kw| lower.contains(kw));

    if !meta.supports_latin {
        return if is_symbol_name {
            FontCategory::SymbolIcon
        } else {
            FontCategory::NonLatin
        };
    }

    if is_symbol_name {
        return FontCategory::SymbolIcon;
    }

    if meta.monospace
        || [
            "mono",
            "code",
            "console",
            "terminal",
            "courier",
            "inconsolata",
            "jetbrains",
            "hack",
            "cascadia",
            "menlo",
            "consolas",
            "iosevka",
            "fixed",
            "typewriter",
        ]
        .iter()
        .any(|kw| lower.contains(kw))
    {
        return FontCategory::Monospace;
    }

    if [
        "script",
        "hand",
        "cursive",
        "brush",
        "callig",
        "comic",
        "chancery",
        "caveat",
        "pacifico",
        "lobster",
        "dancing",
        "kalam",
        "amatic",
        "sacramento",
        "satisfy",
        "purisa",
        "z003",
        "urw chancery",
        "architects",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        return FontCategory::Handwriting;
    }

    if [
        "display",
        "poster",
        "headline",
        "banner",
        "impact",
        "stencil",
        "ultra",
        "heavy",
        "condensed",
        "compressed",
        "narrow",
        "anton",
        "bangers",
        "bebas",
        "oswald",
        "righteous",
        "fredoka",
        "cinzel",
        "copperplate",
        "blackletter",
        "fraktur",
        "arcade",
        "pixel",
        "retro",
        "slab",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        return FontCategory::Display;
    }

    let mentions_sans = lower.contains("sans");
    if (!mentions_sans && lower.contains("serif"))
        || [
            "times",
            "georgia",
            "garamond",
            "palatino",
            "bookman",
            "century",
            "baskerville",
            "cambria",
            "didot",
            "bodoni",
            "caslon",
            "merriweather",
            "lora",
            "crimson",
            "charter",
            "utopia",
            "nimbus roman",
            "c059",
            "p052",
            "tinos",
            "caladea",
            "gelasio",
            "vollkorn",
            "bitter",
            "arvo",
            "rokkitt",
            "spectral",
            "domine",
            "cormorant",
            "cardo",
            "gentium",
            "kinnari",
            "norasi",
            "laksaman",
            "roman",
            "antique",
            "book",
        ]
        .iter()
        .any(|kw| lower.contains(kw))
    {
        return FontCategory::Serif;
    }

    if mentions_sans
        || [
            "arial",
            "helvetica",
            "verdana",
            "tahoma",
            "trebuchet",
            "calibri",
            "segoe",
            "roboto",
            "inter",
            "lato",
            "ubuntu",
            "noto",
            "dejavu",
            "liberation",
            "cantarell",
            "carlito",
            "arimo",
            "fira",
            "source",
            "ibm plex",
            "manrope",
            "nunito",
            "poppins",
            "montserrat",
            "raleway",
            "quicksand",
            "rubik",
            "barlow",
            "mulish",
            "karla",
            "cabin",
            "exo",
            "titillium",
            "oxygen",
            "asap",
            "hind",
            "heebo",
            "outfit",
            "lexend",
            "figtree",
            "geist",
            "droid",
            "loma",
            "garuda",
            "waree",
            "umpush",
            "sawasdee",
            "tlwg",
            "gothic",
            "grotesk",
            "grotesque",
            "freesans",
            "nimbus sans",
        ]
        .iter()
        .any(|kw| lower.contains(kw))
    {
        return FontCategory::SansSerif;
    }

    FontCategory::Uncategorized
}

pub fn auto_category_for_name(family: &str) -> FontCategory {
    if let Some(meta) = meta_map().get(family) {
        auto_category(meta)
    } else {
        auto_category(&FontMeta {
            family: family.to_string(),
            monospace: false,
            supports_latin: true,
            sample_text: "AaBb 123".to_string(),
        })
    }
}

fn sample_text_for(family: &str, custom_preview: Option<&str>) -> (String, bool) {
    let custom = custom_preview.map(str::trim).filter(|s| !s.is_empty());
    if let Some(meta) = meta_map().get(family) {
        if let Some(live) = custom
            && (meta.supports_latin || !live.is_ascii())
        {
            return (live.to_string(), meta.supports_latin);
        }
        if meta.sample_text.is_empty() {
            (String::new(), meta.supports_latin)
        } else {
            (meta.sample_text.clone(), meta.supports_latin)
        }
    } else if let Some(live) = custom {
        (live.to_string(), true)
    } else {
        ("AaBb 123".to_string(), true)
    }
}

#[derive(Default)]
struct FontPreviewCache {
    textures: HashMap<(String, u32, String), Option<egui::TextureHandle>>,
    renderer: Option<FontPreviewRenderer>,
}

fn cache_for(ctx: &egui::Context) -> Arc<Mutex<FontPreviewCache>> {
    let id = egui::Id::new("ptouch_font_preview_cache_v3");
    ctx.data_mut(|d| {
        d.get_temp_mut_or_insert_with(id, || Arc::new(Mutex::new(FontPreviewCache::default())))
            .clone()
    })
}

fn get_or_render_preview(
    ctx: &egui::Context,
    font_name: &str,
    custom_preview: Option<&str>,
    height_px: u32,
    font_size: f32,
    max_width: u32,
    budget: &mut usize,
) -> Option<egui::TextureHandle> {
    let (sample, _latin) = sample_text_for(font_name, custom_preview);
    let key = (font_name.to_string(), height_px, sample.clone());
    let arc = cache_for(ctx);
    let mut guard = arc.lock().ok()?;
    if let Some(existing) = guard.textures.get(&key) {
        return existing.clone();
    }
    if sample.is_empty() {
        guard.textures.insert(key, None);
        return None;
    }
    if *budget == 0 {
        ctx.request_repaint();
        return None;
    }
    *budget -= 1;

    if guard.textures.len() >= MAX_CACHED_TEXTURES {
        guard.textures.clear();
    }
    let renderer = guard.renderer.get_or_insert_with(FontPreviewRenderer::new);
    let handle = renderer
        .render_preview_rgba(font_name, &sample, font_size, max_width, height_px)
        .map(|(w, h, rgba)| {
            let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
            ctx.load_texture(
                format!("font_prev_aa_{height_px}_{font_name}_{sample}"),
                img,
                egui::TextureOptions::LINEAR,
            )
        });
    guard.textures.insert(key, handle.clone());
    handle
}

/// Draw a crisp vector pushpin icon at `center` (never relies on emoji font coverage).
pub fn paint_pin_icon(
    painter: &egui::Painter,
    center: egui::Pos2,
    size: f32,
    color: egui::Color32,
    filled: bool,
) {
    let s = size * 0.5;
    let head = [
        egui::pos2(center.x - s * 0.35, center.y - s * 0.85),
        egui::pos2(center.x + s * 0.65, center.y - s * 0.15),
        egui::pos2(center.x + s * 0.25, center.y + s * 0.25),
        egui::pos2(center.x - s * 0.55, center.y - s * 0.35),
    ];
    if filled {
        painter.add(egui::Shape::convex_polygon(
            head.to_vec(),
            color,
            egui::Stroke::new(1.0, color),
        ));
    } else {
        painter.add(egui::Shape::closed_line(
            head.to_vec(),
            egui::Stroke::new(1.15, color),
        ));
    }
    painter.line_segment(
        [
            egui::pos2(center.x - s * 0.15, center.y + s * 0.05),
            egui::pos2(center.x - s * 0.72, center.y + s * 0.78),
        ],
        egui::Stroke::new(1.3, color),
    );
}

/// Prominent "Font Manager…" trigger button placed next to font dropdowns.
fn paint_font_tool_button(ui: &mut egui::Ui) -> egui::Response {
    ui.add(
        egui::Button::new(egui::RichText::new("Font Manager…").small().strong())
            .fill(crate::theme::FIELD_BG)
            .stroke(egui::Stroke::new(1.0, crate::theme::ACCENT_SUBTLE))
            .min_size(egui::vec2(96.0, 22.0)),
    )
    .on_hover_text(
        "Open categorized Font Manager — browse by style, filter, pin favorites, or right-click to assign categories",
    )
}

fn font_row_context_menu(response: &egui::Response, font: &str, library: &mut FontLibraryState) {
    let pinned = library.is_pinned(font);
    let current_cat = library.category_of(font);
    let has_override = library.has_category_override(font);
    response.context_menu(|ui| {
        if pinned {
            if ui.button("Remove pinned font").clicked() {
                library.unpin(font);
                ui.close();
            }
        } else if ui.button("Pin as favorite").clicked() {
            library.pin(font);
            ui.close();
        }
        ui.separator();
        ui.menu_button(format!("Category: {}", current_cat.label()), |ui| {
            for &cat in FontCategory::ALL {
                let is_cur = cat == current_cat;
                let text = if is_cur {
                    format!("✓ {}", cat.label())
                } else {
                    cat.label().to_string()
                };
                if ui.selectable_label(is_cur, text).clicked() {
                    library.set_category(font, cat);
                    ui.close();
                }
            }
            if has_override {
                ui.separator();
                if ui.button("Reset to auto category").clicked() {
                    library.clear_category_override(font);
                    ui.close();
                }
            }
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_sample_preview(
    painter: &egui::Painter,
    ctx: &egui::Context,
    font: &str,
    custom_preview: Option<&str>,
    category: FontCategory,
    sample_box: egui::Rect,
    height_px: u32,
    font_size: f32,
    max_width: u32,
    render_budget: &mut usize,
) {
    if let Some(tex) = get_or_render_preview(
        ctx,
        font,
        custom_preview,
        height_px,
        font_size,
        max_width,
        render_budget,
    ) {
        let [tw, th] = tex.size();
        let scale = (sample_box.width() / tw as f32)
            .min(sample_box.height() / th as f32)
            .min(1.0);
        let draw_size = egui::vec2(tw as f32 * scale, th as f32 * scale);
        let draw_rect = egui::Rect::from_min_size(
            egui::pos2(
                sample_box.right() - draw_size.x,
                sample_box.center().y - draw_size.y * 0.5,
            ),
            draw_size,
        );
        painter.image(
            tex.id(),
            draw_rect,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
    } else {
        let badge = match category {
            FontCategory::SymbolIcon => "[Symbols / Icons]",
            FontCategory::NonLatin => "[Non-Latin]",
            _ => "AaBb 123",
        };
        painter.text(
            egui::pos2(sample_box.right(), sample_box.center().y),
            egui::Align2::RIGHT_CENTER,
            badge,
            egui::FontId::proportional(10.5),
            crate::theme::TEXT_MUTED,
        );
    }
}

/// Show a unified font dropdown WITH pinned favorites at top (with pin icons +
/// right-click "Remove pinned font"), anti-aliased live previews, category filter
/// chips, AND the small adjacent Font Tool button that opens the categorized
/// Font Manager popup.
///
/// Returns `Some(Some(font))` when a font is selected, `Some(None)` when
/// `"Inherit label font"` is chosen, or `None` if unchanged.
#[allow(clippy::too_many_arguments)]
pub fn show_font_picker_row(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug + Copy,
    fonts: &[String],
    library: &mut FontLibraryState,
    target: FontPickerTarget,
    current: Option<&str>,
    display_label: &str,
    search: &mut String,
    allow_inherit: bool,
    preview_text: Option<&str>,
) -> Option<Option<String>> {
    if let Some(picked) = library.take_pick_for(target) {
        return Some(picked);
    }

    let mut chosen: Option<Option<String>> = None;
    ui.horizontal(|ui| {
        let spacing = ui.spacing().item_spacing.x;
        // Strictly leave room for spacing + the "Font Manager…" button so the
        // resizable right panel can never enter a frame-by-frame width growth loop.
        let combo_width = (ui.available_width() - 96.0 - spacing - 6.0).max(90.0);
        egui::ComboBox::from_id_salt(id_salt)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .selected_text(display_label)
            .width(combo_width)
            .truncate()
            .height(360.0)
            .show_ui(ui, |ui| {
                ui.set_min_width(310.0);
                ui.set_min_height(330.0);
                ui.horizontal(|ui| {
                    let hint = if allow_inherit {
                        "Search selection font..."
                    } else {
                        "Search fonts..."
                    };
                    ui.add(
                        egui::TextEdit::singleline(search)
                            .desired_width(185.0)
                            .hint_text(hint),
                    );
                    if !search.is_empty()
                        && ui.small_button("×").on_hover_text("Clear search").clicked()
                    {
                        search.clear();
                    }
                    if ui
                        .small_button("Font Manager…")
                        .on_hover_text("Open the categorized Font Manager popup")
                        .clicked()
                    {
                        library.open_manager(target, current);
                        ui.close();
                    }
                });
                // Compact style filter row inside the dropdown.
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(3.0, 3.0);
                    if ui
                        .selectable_label(library.dropdown_filter.is_none(), "All")
                        .clicked()
                    {
                        library.dropdown_filter = None;
                    }
                    for &cat in FontCategory::ALL {
                        let sel = library.dropdown_filter == Some(cat);
                        if ui
                            .selectable_label(sel, cat.short_label())
                            .on_hover_text(format!("Filter: {}", cat.label()))
                            .clicked()
                        {
                            library.dropdown_filter = if sel { None } else { Some(cat) };
                        }
                    }
                });
                ui.separator();

                if let Some(pick) = show_font_list_with_library(
                    ui,
                    (id_salt, "list"),
                    fonts,
                    library,
                    current,
                    search,
                    allow_inherit,
                    preview_text,
                ) {
                    chosen = Some(pick);
                    ui.close();
                }
            })
            .response
            .on_hover_text(
                "Select font family (right-click any font in the list to pin or categorize)",
            );

        if paint_font_tool_button(ui).clicked() {
            library.open_manager(target, current);
        }
    });

    chosen
}

/// Show a dedicated "Favorites" font picker dropdown populated from fonts
/// pinned in the Font Manager.
#[allow(clippy::too_many_arguments)]
pub fn show_favorites_picker_row(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug + Copy,
    fonts: &[String],
    library: &mut FontLibraryState,
    target: FontPickerTarget,
    current: Option<&str>,
    preview_text: Option<&str>,
) -> Option<String> {
    let pinned: Vec<String> = library
        .pinned_fonts
        .iter()
        .filter(|f| fonts.is_empty() || fonts.iter().any(|avail| avail == *f))
        .cloned()
        .collect();
    let mut chosen: Option<String> = None;
    let selected_label = if pinned.is_empty() {
        "No favorites pinned yet…".to_string()
    } else if let Some(cur) = current
        && pinned.iter().any(|f| f == cur)
    {
        cur.to_string()
    } else {
        format!("Choose favorite ({})…", pinned.len())
    };
    let combo_width = (ui.available_width() - 4.0).max(120.0);
    let ctx = ui.ctx().clone();
    let mut render_budget = MAX_RENDERS_PER_FRAME;
    let row_height = 29.0_f32;
    egui::ComboBox::from_id_salt(id_salt)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .selected_text(selected_label)
        .width(combo_width)
        .truncate()
        .height(280.0)
        .show_ui(ui, |ui| {
            ui.set_min_width(300.0);
            if pinned.is_empty() {
                ui.label(
                    egui::RichText::new("Pin fonts in Font Manager to list them here.")
                        .small()
                        .color(crate::theme::TEXT_MUTED),
                );
                ui.add_space(4.0);
                if ui.button("Open Font Manager…").clicked() {
                    library.open_manager(target, current);
                    ui.close();
                }
                return;
            }
            for font in &pinned {
                let selected = current == Some(font.as_str());
                let cat = library.category_of(font);
                let (rect, response) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width().max(288.0), row_height),
                    egui::Sense::click(),
                );
                let fill = if selected {
                    crate::theme::ACCENT
                } else if response.hovered() {
                    crate::theme::FIELD_BG_HOVER
                } else {
                    egui::Color32::TRANSPARENT
                };
                ui.painter()
                    .rect_filled(rect, egui::CornerRadius::same(4), fill);
                let pin_color = if selected {
                    egui::Color32::WHITE
                } else {
                    crate::theme::ACCENT
                };
                paint_pin_icon(
                    ui.painter(),
                    egui::pos2(rect.left() + 11.0, rect.center().y),
                    11.0,
                    pin_color,
                    true,
                );
                let text_color = if selected {
                    egui::Color32::WHITE
                } else {
                    crate::theme::TEXT_PRIMARY
                };
                let name_rect = egui::Rect::from_min_max(
                    egui::pos2(rect.left() + 22.0, rect.top()),
                    egui::pos2(
                        (rect.right() - 130.0).max(rect.left() + 90.0),
                        rect.bottom(),
                    ),
                );
                ui.painter().with_clip_rect(name_rect).text(
                    egui::pos2(name_rect.left(), name_rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    font,
                    egui::FontId::proportional(12.5),
                    text_color,
                );
                let sample_box = egui::Rect::from_min_max(
                    egui::pos2(
                        (rect.right() - 126.0).max(name_rect.right() + 4.0),
                        rect.top() + 2.0,
                    ),
                    egui::pos2(rect.right() - 6.0, rect.bottom() - 2.0),
                );
                draw_sample_preview(
                    ui.painter(),
                    &ctx,
                    font,
                    preview_text,
                    cat,
                    sample_box,
                    DROPDOWN_PREVIEW_HEIGHT,
                    DROPDOWN_PREVIEW_FONT_SIZE,
                    DROPDOWN_PREVIEW_MAX_W,
                    &mut render_budget,
                );
                font_row_context_menu(&response, font, library);
                if response
                    .on_hover_text(format!(
                        "{font} — click to apply, right-click to remove pin"
                    ))
                    .clicked()
                {
                    chosen = Some(font.clone());
                    ui.close();
                }
            }
        })
        .response
        .on_hover_text("Quickly pick from your pinned favorite fonts (pin fonts in Font Manager…)");
    chosen
}

/// Backward-compatible font list helper (used when no persistent `FontLibraryState`
/// is provided, e.g. in standalone unit tests).
#[allow(dead_code)]
pub fn show_font_list(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    fonts: &[String],
    current: Option<&str>,
    query: &str,
    allow_inherit: bool,
) -> Option<Option<String>> {
    let mut temp = FontLibraryState::default();
    show_font_list_with_library(
        ui,
        id_salt,
        fonts,
        &mut temp,
        current,
        query,
        allow_inherit,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn show_font_list_with_library(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    fonts: &[String],
    library: &mut FontLibraryState,
    current: Option<&str>,
    query: &str,
    allow_inherit: bool,
    preview_text: Option<&str>,
) -> Option<Option<String>> {
    let q = query.trim().to_lowercase();
    let filter_cat = library.dropdown_filter;

    let matches = |font: &str, lib: &FontLibraryState| -> bool {
        if !q.is_empty() && !font.to_lowercase().contains(&q) {
            return false;
        }
        if let Some(cat) = filter_cat
            && lib.category_of(font) != cat
        {
            return false;
        }
        true
    };

    let pinned: Vec<String> = library
        .pinned_fonts
        .iter()
        .filter(|f| fonts.iter().any(|avail| avail == *f) && matches(f, library))
        .cloned()
        .collect();
    let others: Vec<&String> = fonts
        .iter()
        .filter(|f| !library.is_pinned(f) && matches(f, library))
        .collect();

    let mut chosen: Option<Option<String>> = None;
    if allow_inherit
        && ui
            .selectable_label(current.is_none(), "Inherit label font")
            .on_hover_text("Use the label's default font family for this text")
            .clicked()
    {
        chosen = Some(None);
    }

    const DROPDOWN_LIST_HEIGHT: f32 = 230.0;
    if pinned.is_empty() && others.is_empty() {
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width().max(296.0), DROPDOWN_LIST_HEIGHT),
            egui::Sense::hover(),
        );
        ui.painter().text(
            egui::pos2(rect.left() + 6.0, rect.top() + 18.0),
            egui::Align2::LEFT_CENTER,
            "No matching fonts",
            egui::FontId::proportional(12.0),
            crate::theme::TEXT_MUTED,
        );
        return chosen;
    }

    let row_height = 29.0_f32;
    let mut render_budget = MAX_RENDERS_PER_FRAME;
    let ctx = ui.ctx().clone();

    // Pinned favorites live right at the top of the dropdown list with pin icons
    // and direct right-click "Remove pinned font".
    if !pinned.is_empty() {
        ui.label(
            egui::RichText::new("Pinned favorites (right-click to remove)")
                .small()
                .color(crate::theme::TEXT_MUTED),
        );
        for font in &pinned {
            let selected = current == Some(font.as_str());
            let cat = library.category_of(font);
            let (rect, response) = ui.allocate_exact_size(
                egui::vec2(ui.available_width().max(296.0), row_height),
                egui::Sense::click(),
            );
            let fill = if selected {
                crate::theme::ACCENT
            } else if response.hovered() {
                crate::theme::FIELD_BG_HOVER
            } else {
                crate::theme::FIELD_BG
            };
            ui.painter()
                .rect_filled(rect, egui::CornerRadius::same(4), fill);

            let pin_color = if selected {
                egui::Color32::WHITE
            } else {
                crate::theme::ACCENT
            };
            paint_pin_icon(
                ui.painter(),
                egui::pos2(rect.left() + 11.0, rect.center().y),
                11.0,
                pin_color,
                true,
            );

            let text_color = if selected {
                egui::Color32::WHITE
            } else {
                crate::theme::TEXT_PRIMARY
            };
            let name_rect = egui::Rect::from_min_max(
                egui::pos2(rect.left() + 22.0, rect.top()),
                egui::pos2(
                    (rect.right() - 130.0).max(rect.left() + 90.0),
                    rect.bottom(),
                ),
            );
            ui.painter().with_clip_rect(name_rect).text(
                egui::pos2(name_rect.left(), name_rect.center().y),
                egui::Align2::LEFT_CENTER,
                font,
                egui::FontId::proportional(12.5),
                text_color,
            );

            let sample_box = egui::Rect::from_min_max(
                egui::pos2(
                    (rect.right() - 126.0).max(name_rect.right() + 4.0),
                    rect.top() + 2.0,
                ),
                egui::pos2(rect.right() - 6.0, rect.bottom() - 2.0),
            );
            draw_sample_preview(
                ui.painter(),
                &ctx,
                font,
                preview_text,
                cat,
                sample_box,
                DROPDOWN_PREVIEW_HEIGHT,
                DROPDOWN_PREVIEW_FONT_SIZE,
                DROPDOWN_PREVIEW_MAX_W,
                &mut render_budget,
            );

            font_row_context_menu(&response, font, library);
            if response
                .on_hover_text(format!(
                    "{font} ({}) — right-click to remove pin",
                    cat.label()
                ))
                .clicked()
            {
                chosen = Some(Some(font.clone()));
            }
        }
        if !others.is_empty() {
            ui.separator();
        }
    }

    if !others.is_empty() {
        let list_h = if pinned.is_empty() {
            DROPDOWN_LIST_HEIGHT
        } else {
            (DROPDOWN_LIST_HEIGHT - (pinned.len() as f32 * row_height + 24.0))
                .clamp(120.0, DROPDOWN_LIST_HEIGHT)
        };
        egui::ScrollArea::vertical()
            .id_salt(id_salt)
            .min_scrolled_height(list_h)
            .max_height(list_h)
            .auto_shrink([false, false])
            .show_rows(ui, row_height, others.len(), |ui, range| {
                ui.set_min_width(296.0);
                for idx in range {
                    let font = others[idx];
                    let selected = current == Some(font.as_str());
                    let cat = library.category_of(font);
                    let (rect, response) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width().max(296.0), row_height),
                        egui::Sense::click(),
                    );
                    let fill = if selected {
                        crate::theme::ACCENT
                    } else if response.hovered() {
                        crate::theme::FIELD_BG_HOVER
                    } else {
                        egui::Color32::TRANSPARENT
                    };
                    ui.painter()
                        .rect_filled(rect, egui::CornerRadius::same(4), fill);

                    let text_color = if selected {
                        egui::Color32::WHITE
                    } else {
                        crate::theme::TEXT_PRIMARY
                    };
                    let name_rect = egui::Rect::from_min_max(
                        egui::pos2(rect.left() + 6.0, rect.top()),
                        egui::pos2(
                            (rect.right() - 130.0).max(rect.left() + 90.0),
                            rect.bottom(),
                        ),
                    );
                    ui.painter().with_clip_rect(name_rect).text(
                        egui::pos2(name_rect.left(), name_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        font,
                        egui::FontId::proportional(12.5),
                        text_color,
                    );

                    let sample_box = egui::Rect::from_min_max(
                        egui::pos2(
                            (rect.right() - 126.0).max(name_rect.right() + 4.0),
                            rect.top() + 2.0,
                        ),
                        egui::pos2(rect.right() - 6.0, rect.bottom() - 2.0),
                    );
                    draw_sample_preview(
                        ui.painter(),
                        &ctx,
                        font,
                        preview_text,
                        cat,
                        sample_box,
                        DROPDOWN_PREVIEW_HEIGHT,
                        DROPDOWN_PREVIEW_FONT_SIZE,
                        DROPDOWN_PREVIEW_MAX_W,
                        &mut render_budget,
                    );

                    font_row_context_menu(&response, font, library);
                    if response
                        .on_hover_text(format!(
                            "{font} ({}) — right-click to pin or categorize",
                            cat.label()
                        ))
                        .clicked()
                    {
                        chosen = Some(Some(font.clone()));
                    }
                }
            });
    }

    chosen
}

/// Floating categorized Font Manager window: groups fonts by style category,
/// filters by category or pinned favorites, supports pinning/unpinning, and
/// right-click category assignment (including moving fonts out of Uncategorized).
pub fn show_font_manager(ctx: &egui::Context, state: &mut crate::state::AppState) {
    if !state.font_library.manager_open {
        return;
    }

    let mut open = state.font_library.manager_open;
    let target = state.font_library.manager_target;
    let target_label = match target {
        FontPickerTarget::LabelDefault => "Label Default Font",
        FontPickerTarget::RichText => "Selected Text Font",
        FontPickerTarget::TableCell => "Table Cell Font",
        FontPickerTarget::MultiSelect => "Multi-Selection Font",
    };

    let preview_text = state.active_preview_sample_text();

    egui::Window::new(format!("Font Manager — {target_label}"))
        .id(egui::Id::new("ptouch_font_manager_window"))
        .open(&mut open)
        .resizable(true)
        .default_size(egui::vec2(560.0, 520.0))
        .min_size(egui::vec2(420.0, 340.0))
        .show(ctx, |ui| {
            ui.set_min_width(ui.available_width());
            // Search bar
            ui.horizontal(|ui| {
                ui.label("Search:");
                ui.add(
                    egui::TextEdit::singleline(&mut state.font_library.manager_search)
                        .desired_width((ui.available_width() - 90.0).max(160.0))
                        .hint_text("Filter by font family name..."),
                );
                if !state.font_library.manager_search.is_empty()
                    && ui.button("Clear").clicked()
                {
                    state.font_library.manager_search.clear();
                }
            });

            // Style filter pills
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                let all_active =
                    state.font_library.manager_filter.is_none() && !state.font_library.manager_pinned_only;
                if ui.selectable_label(all_active, "All").clicked() {
                    state.font_library.manager_filter = None;
                    state.font_library.manager_pinned_only = false;
                }
                let pin_label = format!("Pinned ({})", state.font_library.pinned_fonts.len());
                if ui
                    .selectable_label(state.font_library.manager_pinned_only, pin_label)
                    .on_hover_text("Show only pinned favorite fonts")
                    .clicked()
                {
                    state.font_library.manager_pinned_only = !state.font_library.manager_pinned_only;
                    if state.font_library.manager_pinned_only {
                        state.font_library.manager_filter = None;
                    }
                }
                for &cat in FontCategory::ALL {
                    let active = state.font_library.manager_filter == Some(cat)
                        && !state.font_library.manager_pinned_only;
                    if ui
                        .selectable_label(active, cat.label())
                        .on_hover_text(format!("Show only {} fonts", cat.label()))
                        .clicked()
                    {
                        state.font_library.manager_pinned_only = false;
                        state.font_library.manager_filter = if active { None } else { Some(cat) };
                    }
                }
            });
            ui.small(
                "Click a font to apply it. Click the pin icon to favorite it, or right-click any font to assign its category.",
            );
            ui.separator();

            let q = state.font_library.manager_search.trim().to_lowercase();
            let filter_cat = state.font_library.manager_filter;
            let pinned_only = state.font_library.manager_pinned_only;
            let current = state.font_library.manager_current.clone();

            // Build categorized groups
            let mut groups: BTreeMap<FontCategory, Vec<String>> = BTreeMap::new();
            let mut pinned_list: Vec<String> = Vec::new();

            for font in &state.available_fonts {
                if !q.is_empty() && !font.to_lowercase().contains(&q) {
                    continue;
                }
                let is_pinned = state.font_library.is_pinned(font);
                let cat = state.font_library.category_of(font);
                if pinned_only && !is_pinned {
                    continue;
                }
                if let Some(fc) = filter_cat
                    && cat != fc
                {
                    continue;
                }
                if is_pinned {
                    pinned_list.push(font.clone());
                }
                groups.entry(cat).or_default().push(font.clone());
            }

            let mut render_budget = MAX_RENDERS_PER_FRAME + 6;
            let mut picked_font: Option<String> = None;

            egui::ScrollArea::vertical()
                .id_salt("font_manager_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if !pinned_list.is_empty() && filter_cat.is_none() {
                        let header = format!("Pinned Favorites ({})", pinned_list.len());
                        egui::CollapsingHeader::new(egui::RichText::new(header).strong())
                            .id_salt("fm_group_pinned")
                            .default_open(true)
                            .show(ui, |ui| {
                                for font in &pinned_list {
                                    if draw_manager_font_row(
                                        ui,
                                        ctx,
                                        font,
                                        preview_text.as_deref(),
                                        current.as_deref() == Some(font.as_str()),
                                        &mut state.font_library,
                                        &mut render_budget,
                                    ) {
                                        picked_font = Some(font.clone());
                                    }
                                }
                            });
                        ui.add_space(4.0);
                    }

                    if !pinned_only {
                        for &cat in FontCategory::ALL {
                            let Some(list) = groups.get(&cat) else {
                                continue;
                            };
                            if list.is_empty() {
                                continue;
                            }
                            let header = format!("{} ({})", cat.label(), list.len());
                            let default_open = !q.is_empty()
                                || filter_cat.is_some()
                                || matches!(
                                    cat,
                                    FontCategory::SansSerif
                                        | FontCategory::Serif
                                        | FontCategory::Monospace
                                        | FontCategory::Uncategorized
                                );
                            egui::CollapsingHeader::new(egui::RichText::new(header).strong())
                                .id_salt(("fm_group", cat))
                                .default_open(default_open)
                                .show(ui, |ui| {
                                    for font in list {
                                        if draw_manager_font_row(
                                            ui,
                                            ctx,
                                            font,
                                            preview_text.as_deref(),
                                            current.as_deref() == Some(font.as_str()),
                                            &mut state.font_library,
                                            &mut render_budget,
                                        ) {
                                            picked_font = Some(font.clone());
                                        }
                                    }
                                });
                        }
                    }

                    if pinned_list.is_empty() && groups.is_empty() {
                        ui.add_space(16.0);
                        ui.centered_and_justified(|ui| {
                            ui.label(
                                egui::RichText::new("No fonts match your filter.")
                                    .color(crate::theme::TEXT_MUTED),
                            );
                        });
                    }
                });

            if let Some(font) = picked_font {
                state.font_library.manager_current = Some(font.clone());
                state.font_library.pending_pick = Some((target, Some(font)));
            }
        });

    state.font_library.manager_open = open;
}

fn draw_manager_font_row(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    font: &str,
    preview_text: Option<&str>,
    selected: bool,
    library: &mut FontLibraryState,
    render_budget: &mut usize,
) -> bool {
    let row_height = 34.0_f32;
    let pinned = library.is_pinned(font);
    let cat = library.category_of(font);

    let (full_rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(360.0), row_height),
        egui::Sense::hover(),
    );

    let pin_rect = egui::Rect::from_min_size(
        egui::pos2(full_rect.left() + 2.0, full_rect.top() + 3.0),
        egui::vec2(26.0, row_height - 6.0),
    );
    let main_rect = egui::Rect::from_min_max(
        egui::pos2(pin_rect.right() + 2.0, full_rect.top()),
        full_rect.max,
    );

    let pin_resp = ui.interact(
        pin_rect,
        ui.id().with(("fm_pin", font)),
        egui::Sense::click(),
    );
    let main_resp = ui.interact(
        main_rect,
        ui.id().with(("fm_row", font)),
        egui::Sense::click(),
    );

    let bg = if selected {
        crate::theme::ACCENT
    } else if main_resp.hovered() || pin_resp.hovered() {
        crate::theme::FIELD_BG_HOVER
    } else {
        egui::Color32::TRANSPARENT
    };
    ui.painter()
        .rect_filled(full_rect, egui::CornerRadius::same(4), bg);

    let pin_color = if pinned {
        if selected {
            egui::Color32::WHITE
        } else {
            crate::theme::ACCENT
        }
    } else if pin_resp.hovered() {
        crate::theme::TEXT_PRIMARY
    } else {
        crate::theme::TEXT_MUTED
    };
    paint_pin_icon(ui.painter(), pin_rect.center(), 12.0, pin_color, pinned);
    if pin_resp
        .on_hover_text(if pinned {
            "Remove pinned font"
        } else {
            "Pin as favorite (shows at top of font dropdown)"
        })
        .clicked()
    {
        library.toggle_pin(font);
    }

    let fg = if selected {
        egui::Color32::WHITE
    } else {
        crate::theme::TEXT_PRIMARY
    };
    let name_rect = egui::Rect::from_min_max(
        egui::pos2(main_rect.left() + 4.0, main_rect.top()),
        egui::pos2(
            (main_rect.right() - 192.0).max(main_rect.left() + 120.0),
            main_rect.bottom(),
        ),
    );
    let latin_ok = ptouch_render::font::font_supports_latin(font);
    let display_name = if latin_ok {
        font.to_string()
    } else if cat == FontCategory::SymbolIcon {
        format!("{font}  (icons only, no A–Z)")
    } else {
        format!("{font}  (non-Latin)")
    };
    ui.painter().with_clip_rect(name_rect).text(
        egui::pos2(name_rect.left(), name_rect.center().y),
        egui::Align2::LEFT_CENTER,
        display_name,
        egui::FontId::proportional(13.0),
        fg,
    );

    let sample_box = egui::Rect::from_min_max(
        egui::pos2(
            (main_rect.right() - 188.0).max(name_rect.right() + 6.0),
            main_rect.top() + 3.0,
        ),
        egui::pos2(main_rect.right() - 8.0, main_rect.bottom() - 3.0),
    );
    draw_sample_preview(
        ui.painter(),
        ctx,
        font,
        preview_text,
        cat,
        sample_box,
        MANAGER_PREVIEW_HEIGHT,
        MANAGER_PREVIEW_FONT_SIZE,
        MANAGER_PREVIEW_MAX_W,
        render_budget,
    );

    font_row_context_menu(&main_resp, font, library);
    main_resp
        .on_hover_text(format!(
            "{font} ({}) — click to apply, right-click to assign category or pin",
            cat.label()
        ))
        .clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_categorization_classifies_common_styles_and_leaves_unknown_uncategorized() {
        let meta = |family: &str, monospace: bool, supports_latin: bool| FontMeta {
            family: family.into(),
            monospace,
            supports_latin,
            sample_text: if supports_latin {
                "AaBb 123".into()
            } else {
                String::new()
            },
        };
        assert_eq!(
            auto_category(&meta("DejaVu Sans", false, true)),
            FontCategory::SansSerif
        );
        assert_eq!(
            auto_category(&meta("DejaVu Serif", false, true)),
            FontCategory::Serif
        );
        assert_eq!(
            auto_category(&meta("Liberation Mono", true, true)),
            FontCategory::Monospace
        );
        assert_eq!(
            auto_category(&meta("FontAwesome", false, false)),
            FontCategory::SymbolIcon
        );
        assert_eq!(
            auto_category(&meta("Droid Sans Fallback", false, false)),
            FontCategory::NonLatin
        );
        assert_eq!(
            auto_category(&meta("MyCustomBrandXYZ", false, true)),
            FontCategory::Uncategorized
        );
    }

    #[test]
    fn font_library_pin_and_category_override_round_trip() {
        let mut lib = FontLibraryState::default();
        lib.pin("Lato");
        lib.pin("Lato"); // idempotent
        assert_eq!(lib.pinned_fonts, vec!["Lato"]);
        assert!(lib.is_pinned("Lato"));
        lib.unpin("Lato");
        assert!(!lib.is_pinned("Lato"));

        assert_eq!(
            lib.category_of("MyCustomBrandXYZ"),
            FontCategory::Uncategorized
        );
        lib.set_category("MyCustomBrandXYZ", FontCategory::Display);
        assert_eq!(lib.category_of("MyCustomBrandXYZ"), FontCategory::Display);
        lib.clear_category_override("MyCustomBrandXYZ");
        assert_eq!(
            lib.category_of("MyCustomBrandXYZ"),
            FontCategory::Uncategorized
        );
    }

    #[test]
    fn empty_category_filter_does_not_collapse_font_list_height() {
        let ctx = egui::Context::default();
        let fonts = vec![
            "DejaVuSans".to_string(),
            "DejaVuSerif".to_string(),
            "LiberationMono".to_string(),
        ];
        let mut lib = FontLibraryState::default();
        let mut heights = Vec::new();
        for filter in [None, Some(FontCategory::Uncategorized), None] {
            lib.dropdown_filter = filter;
            let mut measured = 0.0_f32;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let resp = ui.vertical(|ui| {
                        show_font_list_with_library(
                            ui,
                            "test_font_list",
                            &fonts,
                            &mut lib,
                            Some("DejaVuSans"),
                            "",
                            false,
                            None,
                        );
                    });
                    measured = resp.response.rect.height();
                });
            });
            out.textures_delta.clear();
            heights.push(measured);
        }
        for (idx, h) in heights.iter().enumerate() {
            assert!(
                *h >= 220.0,
                "frame {idx} collapsed to {h:.1}px (expected >= 220px)"
            );
        }
    }
}
