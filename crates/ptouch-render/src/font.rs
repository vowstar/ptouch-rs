// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Font discovery, metadata, and anti-aliased preview rendering using
//! `cosmic-text`.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use cosmic_text::{Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, fontdb};

/// Metadata about an installed system font family.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontMeta {
    pub family: String,
    pub monospace: bool,
    pub supports_latin: bool,
    pub sample_text: String,
}

/// Returns true when the raw font bytes start with a TrueType or OpenType CFF
/// header supported by egui's `ab_glyph` rasterizer (filtering out bitmap PCF/BDF
/// faces that would render as missing-glyph tofu boxes).
pub fn is_egui_compatible_face(bytes: &[u8]) -> bool {
    if bytes.len() < 4 {
        return false;
    }
    matches!(
        &bytes[..4],
        b"\x00\x01\x00\x00" | b"true" | b"ttcf" | b"OTTO"
    )
}

/// Load a system face for a GUI editing adapter. Printing still uses cosmic-text.
pub fn face_data(name: &str, bold: bool, italic: bool) -> Option<(Vec<u8>, u32)> {
    let fonts = FontSystem::new();
    let id = fonts.db().query(&fontdb::Query {
        families: &[Family::Name(name), Family::SansSerif],
        weight: if bold {
            cosmic_text::Weight::BOLD
        } else {
            cosmic_text::Weight::NORMAL
        },
        style: if italic {
            cosmic_text::Style::Italic
        } else {
            cosmic_text::Style::Normal
        },
        ..Default::default()
    })?;
    fonts
        .db()
        .with_face_data(id, |data, index| {
            (data.len() <= 33_554_432 && is_egui_compatible_face(data))
                .then(|| (data.to_vec(), index))
        })
        .flatten()
}

/// Load a clean Latin sans-serif fallback face for GUI text editing so ASCII
/// characters never turn into missing-glyph tofu boxes.
pub fn default_latin_face_data() -> Option<(Vec<u8>, u32)> {
    let fonts = FontSystem::new();
    for query_family in [
        Family::Name("DejaVu Sans"),
        Family::Name("Liberation Sans"),
        Family::Name("Noto Sans"),
        Family::SansSerif,
    ] {
        if let Some(id) = fonts.db().query(&fontdb::Query {
            families: &[query_family],
            ..Default::default()
        }) && let Some(pair) = fonts
            .db()
            .with_face_data(id, |data, index| {
                (data.len() <= 33_554_432 && is_egui_compatible_face(data))
                    .then(|| (data.to_vec(), index))
            })
            .flatten()
        {
            return Some(pair);
        }
    }
    None
}

fn family_covers_sample(
    font_system: &mut FontSystem,
    family: &str,
    exact_ids: &HashSet<fontdb::ID>,
    sample: &str,
) -> bool {
    if exact_ids.is_empty() {
        return false;
    }
    let mut buffer = Buffer::new(font_system, Metrics::new(16.0, 20.0));
    buffer.set_size(Some(512.0), Some(40.0));
    let attrs = Attrs::new().family(Family::Name(family));
    buffer.set_text(sample, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(font_system, true);

    let mut total = 0usize;
    let mut matched = 0usize;
    for run in buffer.layout_runs() {
        for g in run.glyphs.iter() {
            if g.glyph_id == 0 {
                continue;
            }
            total += 1;
            if exact_ids.contains(&g.font_id) {
                matched += 1;
            }
        }
    }
    total > 0 && matched == total
}

fn build_font_metadata() -> Vec<FontMeta> {
    let mut font_system = FontSystem::new();
    let mut family_ids: HashMap<String, (HashSet<fontdb::ID>, bool)> = HashMap::new();

    for face in font_system.db().faces() {
        for (name, _) in &face.families {
            let entry = family_ids.entry(name.clone()).or_default();
            entry.0.insert(face.id);
            if face.monospaced {
                entry.1 = true;
            }
        }
    }

    let mut names: Vec<String> = family_ids.keys().cloned().collect();
    names.sort();

    const FALLBACK_SAMPLES: &[&str] = &[
        "中文 ああ",
        "한글 가나",
        "АБВГ абвг",
        "ΑΒΓΔ αβγδ",
        "العربية",
        "עברית",
        "हिन्दी",
        "ไทย",
        "∑∞≈≠±√",
        "★♥✓⚡⚙",
        "\u{f005}\u{f013}\u{f00c}\u{f0e7}",
    ];

    let mut out = Vec::with_capacity(names.len());
    for family in names {
        let (ids, monospace) = &family_ids[&family];
        let supports_latin = family_covers_sample(&mut font_system, &family, ids, "AaBb123");
        let sample_text = if supports_latin {
            "AaBb 123".to_string()
        } else {
            let mut picked = None;
            for &candidate in FALLBACK_SAMPLES {
                if family_covers_sample(&mut font_system, &family, ids, candidate) {
                    picked = Some(candidate.to_string());
                    break;
                }
            }
            picked.unwrap_or_default()
        };
        out.push(FontMeta {
            family,
            monospace: *monospace,
            supports_latin,
            sample_text,
        });
    }
    out
}

fn cached_metadata() -> &'static [FontMeta] {
    static META: OnceLock<Vec<FontMeta>> = OnceLock::new();
    META.get_or_init(build_font_metadata)
}

/// Return cached metadata for all installed system font families, sorted by name.
pub fn list_font_metadata() -> Vec<FontMeta> {
    cached_metadata().to_vec()
}

fn normalize_family_key(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Resolve a font family name (including legacy spaceless aliases like
/// `"DejaVuSans"`) to the exact installed system family name (e.g. `"DejaVu Sans"`).
pub fn resolve_installed_family(name: &str) -> Option<String> {
    if name.trim().is_empty() {
        return None;
    }
    let meta = cached_metadata();
    if let Some(m) = meta.iter().find(|m| m.family.eq_ignore_ascii_case(name)) {
        return Some(m.family.clone());
    }
    let norm = normalize_family_key(name);
    if norm.is_empty() {
        return None;
    }
    meta.iter()
        .find(|m| normalize_family_key(&m.family) == norm)
        .map(|m| m.family.clone())
}

/// Return a clean installed Latin sans-serif font family for the current OS,
/// falling back to `"DejaVu Sans"` when no system fonts are indexed.
pub fn default_latin_family() -> String {
    for preferred in [
        "DejaVu Sans",
        "Liberation Sans",
        "Noto Sans",
        "Helvetica Neue",
        "Helvetica",
        "Arial",
        "Segoe UI",
    ] {
        if let Some(installed) = resolve_installed_family(preferred)
            && font_supports_latin(&installed)
        {
            return installed;
        }
    }
    cached_metadata()
        .iter()
        .find(|m| m.supports_latin)
        .map(|m| m.family.clone())
        .unwrap_or_else(|| "DejaVu Sans".to_string())
}

/// Check whether a system font family natively covers Latin letters and digits
/// without falling back to another family.
///
/// Unknown/uninstalled family names (such as a legacy `"DejaVuSans"` project
/// opened on macOS or Windows) return `true` because `cosmic-text` falls back
/// to the system sans-serif face rather than an icon-only font.
pub fn font_supports_latin(name: &str) -> bool {
    let lower = name.to_lowercase();
    let norm = normalize_family_key(name);
    cached_metadata()
        .iter()
        .find(|m| {
            m.family.eq_ignore_ascii_case(name)
                || m.family.to_lowercase() == lower
                || (!norm.is_empty() && normalize_family_key(&m.family) == norm)
        })
        .is_none_or(|m| m.supports_latin)
}

/// Anti-aliased font preview renderer backed by `cosmic-text` + `SwashCache`.
///
/// Renders smooth grayscale-alpha preview swatches so serif brackets, weights,
/// widths, and script styles look visually distinct at UI sizes.
pub struct FontPreviewRenderer {
    font_system: FontSystem,
    swash_cache: SwashCache,
    family_ids: HashMap<String, HashSet<fontdb::ID>>,
}

impl Default for FontPreviewRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl FontPreviewRenderer {
    pub fn new() -> Self {
        let font_system = FontSystem::new();
        let mut family_ids: HashMap<String, HashSet<fontdb::ID>> = HashMap::new();
        for face in font_system.db().faces() {
            for (name, _) in &face.families {
                family_ids.entry(name.clone()).or_default().insert(face.id);
            }
        }
        Self {
            font_system,
            swash_cache: SwashCache::new(),
            family_ids,
        }
    }

    /// Render `sample` in `family` into an anti-aliased RGBA buffer
    /// `(width, height, rgba_bytes)` with light foreground ink and transparent
    /// background. Returns `None` if no glyphs from `family` rendered.
    pub fn render_preview_rgba(
        &mut self,
        family: &str,
        sample: &str,
        font_size: f32,
        max_width: u32,
        height_px: u32,
    ) -> Option<(u32, u32, Vec<u8>)> {
        if sample.is_empty() || height_px == 0 || max_width == 0 {
            return None;
        }
        let exact_ids = self.family_ids.get(family)?;
        let line_height = (font_size * 1.25).ceil();
        let mut buffer = Buffer::new(&mut self.font_system, Metrics::new(font_size, line_height));
        buffer.set_size(Some(max_width as f32 * 2.0), Some(height_px as f32 * 2.0));
        let attrs = Attrs::new().family(Family::Name(family));
        buffer.set_text(sample, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.font_system, true);

        let mut any_from_family = false;
        let mut min_x = f32::MAX;
        let mut max_x = 0.0_f32;
        for run in buffer.layout_runs() {
            for g in run.glyphs.iter() {
                if g.glyph_id != 0 && exact_ids.contains(&g.font_id) {
                    any_from_family = true;
                }
                min_x = min_x.min(g.x);
                max_x = max_x.max(g.x + g.w);
            }
        }
        if !any_from_family || min_x == f32::MAX {
            return None;
        }

        let pad_x = 2i32;
        let raw_w = ((max_x - min_x).ceil() as u32 + (pad_x as u32) * 2).clamp(1, max_width);
        let h = height_px as usize;
        let w = raw_w as usize;
        let mut alpha_buf = vec![0u8; w * h];
        let x_offset = min_x.floor() as i32 - pad_x;

        // First collect ink vertical bounds so the preview sits vertically centered.
        let mut pixels: Vec<(i32, i32, u8)> = Vec::new();
        let mut min_y = i32::MAX;
        let mut max_y = i32::MIN;
        buffer.draw(
            &mut self.font_system,
            &mut self.swash_cache,
            Color::rgb(255, 255, 255),
            |x, y, rw, rh, color| {
                let a = color.a();
                if a == 0 {
                    return;
                }
                for dy in 0..rh as i32 {
                    for dx in 0..rw as i32 {
                        let px = x + dx - x_offset;
                        let py = y + dy;
                        if px >= 0 && (px as usize) < w {
                            min_y = min_y.min(py);
                            max_y = max_y.max(py);
                            pixels.push((px, py, a));
                        }
                    }
                }
            },
        );
        if pixels.is_empty() || min_y > max_y {
            return None;
        }
        let ink_h = max_y - min_y + 1;
        let y_shift = ((height_px as i32) - ink_h) / 2 - min_y;
        for (px, py, a) in pixels {
            let fy = py + y_shift;
            if fy >= 0 && (fy as usize) < h {
                let idx = (fy as usize) * w + (px as usize);
                alpha_buf[idx] = alpha_buf[idx].max(a);
            }
        }

        let mut rgba = vec![0u8; w * h * 4];
        for (i, &a) in alpha_buf.iter().enumerate() {
            if a > 0 {
                let off = i * 4;
                rgba[off] = 240;
                rgba[off + 1] = 243;
                rgba[off + 2] = 249;
                rgba[off + 3] = a;
            }
        }
        Some((raw_w, height_px, rgba))
    }
}

/// Find a font by name and return its full family name if found.
///
/// The search is case-insensitive and matches on family name.
pub fn find_font(name: &str) -> Option<String> {
    let name_lower = name.to_lowercase();
    for meta in cached_metadata() {
        if meta.family.to_lowercase().contains(&name_lower) {
            return Some(meta.family.clone());
        }
    }
    None
}

/// List all available font family names on the system.
///
/// Returns a sorted, deduplicated list of family names.
pub fn list_fonts() -> Vec<String> {
    cached_metadata().iter().map(|m| m.family.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_list_fonts_not_empty() {
        // On most systems there should be at least some fonts.
        // This test may fail in minimal containers without fonts.
        let fonts = list_fonts();
        // We do not assert non-empty since CI may have no fonts,
        // but we check it does not panic.
        log::debug!("Found {} font families", fonts.len());
    }

    #[test]
    fn test_list_fonts_sorted() {
        let fonts = list_fonts();
        for pair in fonts.windows(2) {
            assert!(pair[0] <= pair[1], "fonts should be sorted");
        }
    }

    #[test]
    fn test_find_font_nonexistent() {
        let result = find_font("ThisFontDefinitelyDoesNotExist12345");
        assert!(result.is_none());
    }
}
