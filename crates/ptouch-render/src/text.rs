// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Text rendering using cosmic-text.
//!
//! Renders multi-line text into a [`LabelBitmap`] using system fonts.
//! Supports auto-sizing, alignment, and font selection.

use cosmic_text::{
    Align, Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Wrap,
};
use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

use crate::RenderError;
use crate::Result;
use crate::bitmap::LabelBitmap;
use crate::surface::RasterLayer;

/// Historical baseline distance, as a multiple of the font size.
pub const DEFAULT_LINE_SPACING: f32 = 1.2;
pub const LINE_SPACING_RANGE: std::ops::RangeInclusive<f32> = 0.5..=3.0;

pub(crate) fn default_line_spacing() -> f32 {
    DEFAULT_LINE_SPACING
}
pub(crate) fn is_default_line_spacing(value: &f32) -> bool {
    *value == DEFAULT_LINE_SPACING
}
pub(crate) fn validate_line_spacing(value: f32) -> Result<()> {
    if !value.is_finite() || !LINE_SPACING_RANGE.contains(&value) {
        return Err(RenderError::Layout(
            "line spacing must be between 0.5 and 3.0 times the font size".into(),
        ));
    }
    Ok(())
}

/// Text alignment within the label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    /// Align text to the left edge.
    Left,
    /// Center text horizontally.
    Center,
    /// Align text to the right edge.
    Right,
}

impl TextAlign {
    /// Convert to cosmic-text's alignment type.
    fn to_cosmic(self) -> Align {
        match self {
            TextAlign::Left => Align::Left,
            TextAlign::Center => Align::Center,
            TextAlign::Right => Align::Right,
        }
    }
}

/// Monochrome text decoration effects for 1-bit thermal printing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextEffect {
    /// Plain solid ink glyphs.
    #[default]
    None,
    /// Hollow outlined glyphs.
    Outline,
    /// Solid glyphs with a separated drop shadow.
    Shadow,
    /// Outlined glyphs with a separated drop shadow.
    OutlineShadow,
    /// White knockout text inside a solid ink plaque.
    Invert,
}

impl TextEffect {
    /// All supported text effect variants in display order.
    pub const ALL: &'static [Self] = &[
        Self::None,
        Self::Outline,
        Self::Shadow,
        Self::OutlineShadow,
        Self::Invert,
    ];

    /// True when no decoration effect is active (default serialized state).
    pub fn is_none(&self) -> bool {
        *self == Self::None
    }

    /// Human-readable label shown in the GUI.
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Outline => "Outline",
            Self::Shadow => "Shadow",
            Self::OutlineShadow => "Outline + Shadow",
            Self::Invert => "Invert",
        }
    }
}

/// Text renderer backed by cosmic-text.
pub struct TextRenderer {
    font_system: FontSystem,
    swash_cache: SwashCache,
}

impl Default for TextRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl TextRenderer {
    /// Create a new text renderer with system fonts loaded.
    pub fn new() -> Self {
        Self {
            font_system: FontSystem::new(),
            swash_cache: SwashCache::new(),
        }
    }

    /// Render a complete, unwrapped text block without tape-height clipping.
    /// The tight ink bounds include glyph bearings and preserve the alignment
    /// of explicit newline-separated lines. Used before box rotation/fitting.
    pub(crate) fn render_unbounded(
        &mut self,
        text: &str,
        font_name: &str,
        font_size_px: f32,
        align: TextAlign,
        line_spacing: f32,
    ) -> Result<LabelBitmap> {
        self.render_unbounded_styled(
            text,
            font_name,
            font_size_px,
            align,
            line_spacing,
            &[],
            12.0,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_unbounded_styled(
        &mut self,
        text: &str,
        font_name: &str,
        font_size_px: f32,
        align: TextAlign,
        line_spacing: f32,
        styles: &[crate::styled_text::StyleSpan],
        base_size_pt: f32,
    ) -> Result<LabelBitmap> {
        self.render_with_line_box(
            text,
            font_name,
            font_size_px,
            align,
            line_spacing,
            styles,
            base_size_pt,
            None,
        )
    }

    /// Keep a shared typographic line box for fixed-size, centered table labels.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_with_line_box(
        &mut self,
        text: &str,
        font_name: &str,
        font_size_px: f32,
        align: TextAlign,
        line_spacing: f32,
        styles: &[crate::styled_text::StyleSpan],
        base_size_pt: f32,
        cell_height: Option<u32>,
    ) -> Result<LabelBitmap> {
        validate_line_spacing(line_spacing)?;
        crate::styled_text::validate_spans(text, styles)?;
        if !font_size_px.is_finite() || font_size_px <= 0.0 || font_size_px > 4096.0 {
            return Err(RenderError::Text(
                "font size must be in (0, 4096] pixels".into(),
            ));
        }
        if text.trim().is_empty() {
            return Ok(LabelBitmap::new(1, 1));
        }
        let family = if font_name.is_empty() {
            Family::SansSerif
        } else {
            Family::Name(font_name)
        };
        let attrs = Attrs::new().family(family);
        let mut buffer = Buffer::new(
            &mut self.font_system,
            Metrics::new(font_size_px, (font_size_px * line_spacing).ceil()),
        );
        buffer.set_wrap(Wrap::None);
        buffer.set_size(None, None);
        if styles.is_empty() {
            buffer.set_text(text, &attrs, Shaping::Advanced, Some(align.to_cosmic()));
        } else {
            let mut boundaries: Vec<usize> = text.char_indices().map(|(byte, _)| byte).collect();
            boundaries.push(text.len());
            let regions = crate::styled_text::style_regions(text, styles);
            let mut spans = Vec::with_capacity(regions.len());
            for (range, style) in &regions {
                let mut attr = attrs.clone();
                if let Some(name) = &style.font_name {
                    attr = attr.family(Family::Name(name));
                }
                attr = attr
                    .weight(if style.bold {
                        cosmic_text::Weight::BOLD
                    } else {
                        cosmic_text::Weight::NORMAL
                    })
                    .style(if style.italic {
                        cosmic_text::Style::Italic
                    } else {
                        cosmic_text::Style::Normal
                    });
                if style.underline {
                    attr = attr.underline(cosmic_text::UnderlineStyle::Single);
                }
                if style.strikethrough {
                    attr = attr.strikethrough();
                }
                let size = font_size_px * style.font_size.unwrap_or(base_size_pt) / base_size_pt;
                if !size.is_finite() || size > 4096.0 {
                    return Err(RenderError::DimensionMismatch(
                        "inline font raster is too large".into(),
                    ));
                }
                attr = attr.metrics(Metrics::new(size, (size * line_spacing).ceil()));
                spans.push((&text[boundaries[range.start]..boundaries[range.end]], attr));
            }
            buffer.set_rich_text(spans, &attrs, Shaping::Advanced, Some(align.to_cosmic()));
        }
        buffer.shape_until_scroll(&mut self.font_system, true);
        let width = buffer
            .layout_runs()
            .map(|run| run.line_w)
            .fold(0.0_f32, f32::max);
        let height = if styles.is_empty() {
            text.split('\n').count() as f32 * (font_size_px * line_spacing).ceil()
        } else {
            buffer
                .layout_runs()
                .map(|r| r.line_top + r.line_height)
                .fold(0.0_f32, f32::max)
        };
        if !width.is_finite() || width > 1_000_000.0 || width * height > 16_777_216.0 {
            return Err(RenderError::DimensionMismatch(
                "text raster is too large".into(),
            ));
        }
        // Reflow alignment within the actual longest line instead of an
        // arbitrary large measurement surface. Never wrap long port names.
        buffer.set_size(Some(width.ceil().max(1.0)), None);
        buffer.shape_until_scroll(&mut self.font_system, true);
        let mut bounds: Option<(i32, i32, i32, i32)> = None;
        buffer.draw(
            &mut self.font_system,
            &mut self.swash_cache,
            Color::rgb(0, 0, 0),
            |x, y, w, h, color| {
                if color.a() >= 128 {
                    let right = x + w as i32;
                    let bottom = y + h as i32;
                    bounds = Some(match bounds {
                        Some((left, top, r, b)) => {
                            (left.min(x), top.min(y), r.max(right), b.max(bottom))
                        }
                        None => (x, y, right, bottom),
                    });
                }
            },
        );
        let Some((left, top, right, bottom)) = bounds else {
            if font_size_px < 4.0 {
                return Ok(LabelBitmap::new(1, 1));
            }
            return Err(RenderError::Text(
                "no visible glyphs; select an installed font".into(),
            ));
        };
        // Ink bounds depend on descenders. Retain the line's original y origin
        // whenever it fits. Never clip accents or change tight auto-sizing.
        let (top, bottom) = if let Some(limit) = cell_height {
            let line = height.ceil() as i32;
            // At 360 dpi an accent or descender can overhang by a dot.
            // Symmetric padding preserves the baseline after centering.
            let pad = (-top).max(bottom - line).max(0);
            if line > 0 && line + 2 * pad <= limit as i32 {
                (-pad, line + pad)
            } else {
                (top, bottom)
            }
        } else {
            (top, bottom)
        };
        let width = (right - left) as u32;
        let height = (bottom - top) as u32;
        if u64::from(width) * u64::from(height) > 16_777_216 {
            return Err(RenderError::DimensionMismatch(
                "text raster is too large".into(),
            ));
        }
        let mut bitmap = LabelBitmap::new(width, height);
        buffer.draw(
            &mut self.font_system,
            &mut self.swash_cache,
            Color::rgb(0, 0, 0),
            |x, y, w, h, color| {
                if color.a() >= 128 {
                    for dy in 0..h {
                        for dx in 0..w {
                            bitmap.set_pixel((x - left) as u32 + dx, (y - top) as u32 + dy, true);
                        }
                    }
                }
            },
        );
        Ok(bitmap)
    }

    /// Measure the normalized caret position `(x_frac, y_top_frac, y_bot_frac)`
    /// inside a rendered text block's tight ink bounds for `char_index`.
    ///
    /// Returns fractions in `[0.0, 1.0]` relative to the ink bounding box so a
    /// GUI canvas can paint a live text caret directly on the rendered label.
    #[allow(clippy::too_many_arguments)]
    pub fn measure_cursor_fraction(
        &mut self,
        text: &str,
        font_name: &str,
        align: TextAlign,
        line_spacing: f32,
        styles: &[crate::styled_text::StyleSpan],
        base_size_pt: f32,
        char_index: usize,
    ) -> Option<(f32, f32, f32)> {
        if text.is_empty() {
            let x = match align {
                TextAlign::Left => 0.0,
                TextAlign::Center => 0.5,
                TextAlign::Right => 1.0,
            };
            return Some((x, 0.1, 0.9));
        }
        let line_spacing = if line_spacing.is_finite() && line_spacing > 0.1 {
            line_spacing
        } else {
            1.2
        };
        let font_size_px = 64.0_f32;
        let base_pt = if base_size_pt.is_finite() && base_size_pt > 0.0 {
            base_size_pt
        } else {
            12.0
        };
        let family = if font_name.is_empty() {
            Family::SansSerif
        } else {
            Family::Name(font_name)
        };
        let attrs = Attrs::new().family(family);
        let mut buffer = Buffer::new(
            &mut self.font_system,
            Metrics::new(font_size_px, (font_size_px * line_spacing).ceil()),
        );
        buffer.set_wrap(Wrap::None);
        buffer.set_size(None, None);
        if styles.is_empty() {
            buffer.set_text(text, &attrs, Shaping::Advanced, Some(align.to_cosmic()));
        } else {
            let mut boundaries: Vec<usize> = text.char_indices().map(|(byte, _)| byte).collect();
            boundaries.push(text.len());
            let regions = crate::styled_text::style_regions(text, styles);
            let mut spans = Vec::with_capacity(regions.len());
            for (range, style) in &regions {
                let mut attr = attrs.clone();
                if let Some(name) = &style.font_name {
                    attr = attr.family(Family::Name(name));
                }
                attr = attr
                    .weight(if style.bold {
                        cosmic_text::Weight::BOLD
                    } else {
                        cosmic_text::Weight::NORMAL
                    })
                    .style(if style.italic {
                        cosmic_text::Style::Italic
                    } else {
                        cosmic_text::Style::Normal
                    });
                let size =
                    (font_size_px * style.font_size.unwrap_or(base_pt) / base_pt).clamp(4.0, 512.0);
                attr = attr.metrics(Metrics::new(size, (size * line_spacing).ceil()));
                spans.push((&text[boundaries[range.start]..boundaries[range.end]], attr));
            }
            buffer.set_rich_text(spans, &attrs, Shaping::Advanced, Some(align.to_cosmic()));
        }
        buffer.shape_until_scroll(&mut self.font_system, true);
        let max_line_w = buffer
            .layout_runs()
            .map(|run| run.line_w)
            .fold(0.0_f32, f32::max);
        buffer.set_size(Some(max_line_w.ceil().max(1.0)), None);
        buffer.shape_until_scroll(&mut self.font_system, true);

        let mut bounds: Option<(f32, f32, f32, f32)> = None;
        buffer.draw(
            &mut self.font_system,
            &mut self.swash_cache,
            Color::rgb(0, 0, 0),
            |x, y, w, h, color| {
                if color.a() >= 128 {
                    let l = x as f32;
                    let t = y as f32;
                    let r = (x + w as i32) as f32;
                    let b = (y + h as i32) as f32;
                    bounds = Some(match bounds {
                        Some((bl, bt, br, bb)) => (bl.min(l), bt.min(t), br.max(r), bb.max(b)),
                        None => (l, t, r, b),
                    });
                }
            },
        );
        let (ink_l, ink_t, ink_r, ink_b) = bounds.unwrap_or_else(|| {
            let total_h = buffer
                .layout_runs()
                .map(|r| r.line_top + r.line_height)
                .fold(font_size_px, f32::max);
            (0.0, 0.0, max_line_w.max(1.0), total_h.max(1.0))
        });
        let ink_w = (ink_r - ink_l).max(1.0);
        let ink_h = (ink_b - ink_t).max(1.0);

        let char_count = text.chars().count();
        let clamped_char = char_index.min(char_count);
        let target_global_byte = text
            .char_indices()
            .nth(clamped_char)
            .map_or(text.len(), |(b, _)| b);
        let prefix = &text[..target_global_byte];
        let target_line = prefix.bytes().filter(|&b| b == b'\n').count();
        let line_start_byte = prefix.rfind('\n').map_or(0, |p| p + 1);
        let byte_in_line = target_global_byte - line_start_byte;

        let mut cursor_x = None;
        let mut cursor_top = ink_t;
        let mut cursor_bot = ink_b;
        let line_count = text.split('\n').count().max(1);
        for run in buffer.layout_runs() {
            if run.line_i != target_line {
                continue;
            }
            cursor_top = run.line_top;
            cursor_bot = run.line_top + run.line_height;
            let align_offset = match align {
                TextAlign::Left => 0.0,
                TextAlign::Center => ((max_line_w - run.line_w) * 0.5).max(0.0),
                TextAlign::Right => (max_line_w - run.line_w).max(0.0),
            };
            if run.glyphs.is_empty() {
                cursor_x = Some(align_offset);
                break;
            }
            let mut found = None;
            let mut max_end_x = align_offset;
            for g in run.glyphs.iter() {
                max_end_x = max_end_x.max(g.x + g.w);
                if byte_in_line <= g.start {
                    found = Some(g.x);
                    break;
                }
                if byte_in_line < g.end {
                    let frac = (byte_in_line - g.start) as f32 / (g.end - g.start).max(1) as f32;
                    found = Some(g.x + g.w * frac);
                    break;
                }
            }
            cursor_x = Some(found.unwrap_or(max_end_x));
            break;
        }
        let cx = cursor_x.unwrap_or(match align {
            TextAlign::Left => ink_l,
            TextAlign::Center => (ink_l + ink_r) * 0.5,
            TextAlign::Right => ink_r,
        });
        let x_frac = ((cx - ink_l) / ink_w).clamp(0.0, 1.0);
        let (y_top_frac, y_bot_frac) = if line_count == 1 {
            (0.0, 1.0)
        } else {
            (
                ((cursor_top - ink_t) / ink_h).clamp(0.0, 1.0),
                ((cursor_bot - ink_t) / ink_h).clamp(0.0, 1.0),
            )
        };
        Some((
            x_frac,
            y_top_frac,
            y_bot_frac.max(y_top_frac + 0.08).min(1.0),
        ))
    }

    /// Render styled text with optional upright vertical column layout and
    /// monochrome text decoration effects.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_unbounded_styled_with_options(
        &mut self,
        text: &str,
        font_name: &str,
        font_size_px: f32,
        align: TextAlign,
        line_spacing: f32,
        styles: &[crate::styled_text::StyleSpan],
        base_size_pt: f32,
        vertical: bool,
        effect: TextEffect,
    ) -> Result<RasterLayer> {
        let base = if vertical {
            self.render_unbounded_vertical(
                text,
                font_name,
                font_size_px,
                align,
                line_spacing,
                styles,
                base_size_pt,
            )?
        } else if styles.is_empty() {
            self.render_unbounded(text, font_name, font_size_px, align, line_spacing)?
        } else {
            self.render_unbounded_styled(
                text,
                font_name,
                font_size_px,
                align,
                line_spacing,
                styles,
                base_size_pt,
            )?
        };
        apply_text_effect(base, font_size_px, effect)
    }

    /// Render upright vertical text: characters flow top-to-bottom within each
    /// column, and newline-separated columns flow right-to-left (`vertical-rl`).
    #[allow(clippy::too_many_arguments)]
    fn render_unbounded_vertical(
        &mut self,
        text: &str,
        font_name: &str,
        font_size_px: f32,
        align: TextAlign,
        line_spacing: f32,
        styles: &[crate::styled_text::StyleSpan],
        base_size_pt: f32,
    ) -> Result<LabelBitmap> {
        validate_line_spacing(line_spacing)?;
        crate::styled_text::validate_spans(text, styles)?;
        if !font_size_px.is_finite() || font_size_px <= 0.0 || font_size_px > 4096.0 {
            return Err(RenderError::Text(
                "font size must be in (0, 4096] pixels".into(),
            ));
        }
        if text.trim().is_empty() {
            return Ok(LabelBitmap::new(1, 1));
        }

        let regions = crate::styled_text::style_regions(text, styles);
        let style_at = |char_idx: usize| -> crate::styled_text::TextStyle {
            regions
                .iter()
                .find(|(range, _)| range.contains(&char_idx))
                .map(|(_, style)| style.clone())
                .unwrap_or_default()
        };

        let glyph_gap = (font_size_px * 0.12).round().max(1.0) as u32;
        let col_gap = (font_size_px * (line_spacing - 1.0).max(0.15))
            .round()
            .max(2.0) as u32;

        // Build each column from newline-separated lines while tracking char indices.
        struct VerticalColumn {
            glyphs: Vec<Option<LabelBitmap>>,
            advances: Vec<u32>,
            width: u32,
            height: u32,
        }

        let mut columns = Vec::new();
        let mut char_offset = 0usize;
        for line in text.split('\n') {
            let mut glyphs = Vec::new();
            let mut advances = Vec::new();
            let mut col_w = 1u32;
            let mut col_h = 0u32;
            let mut line_char_pos = char_offset;
            for grapheme in line.graphemes(true) {
                let g_chars = grapheme.chars().count();
                let style = style_at(line_char_pos);
                line_char_pos += g_chars;
                let g_size = font_size_px * style.font_size.unwrap_or(base_size_pt) / base_size_pt;
                if !g_size.is_finite() || g_size <= 0.0 || g_size > 4096.0 {
                    return Err(RenderError::DimensionMismatch(
                        "inline font raster is too large".into(),
                    ));
                }
                if grapheme.trim().is_empty() {
                    let space = (g_size * 0.45).round().max(2.0) as u32;
                    glyphs.push(None);
                    advances.push(space);
                    col_h = col_h.saturating_add(space);
                    continue;
                }
                let single_style = if style.is_default() {
                    Vec::new()
                } else {
                    vec![crate::styled_text::StyleSpan {
                        start: 0,
                        end: g_chars,
                        style,
                    }]
                };
                let mut bmp = self.render_unbounded_styled(
                    grapheme,
                    font_name,
                    font_size_px,
                    TextAlign::Center,
                    1.0,
                    &single_style,
                    base_size_pt,
                )?;
                if should_rotate_vertical_punctuation(grapheme) {
                    bmp = bmp.rotate(90.0);
                }
                col_w = col_w.max(bmp.width());
                let adv = bmp.height().saturating_add(glyph_gap);
                col_h = col_h.saturating_add(adv);
                glyphs.push(Some(bmp));
                advances.push(adv);
            }
            if col_h >= glyph_gap && glyphs.last().is_some_and(Option::is_some) {
                col_h -= glyph_gap;
            }
            columns.push(VerticalColumn {
                glyphs,
                advances,
                width: col_w.max((font_size_px * 0.5).round().max(1.0) as u32),
                height: col_h.max(1),
            });
            char_offset += line.chars().count() + 1;
        }

        let total_w = columns
            .iter()
            .map(|c| c.width)
            .fold(0u32, |acc, w| acc.saturating_add(w))
            .saturating_add(col_gap.saturating_mul(columns.len().saturating_sub(1) as u32))
            .max(1);
        let total_h = columns.iter().map(|c| c.height).max().unwrap_or(1).max(1);
        if total_w > 1_000_000 || u64::from(total_w) * u64::from(total_h) > 16_777_216 {
            return Err(RenderError::DimensionMismatch(
                "vertical text raster is too large".into(),
            ));
        }

        let mut out = LabelBitmap::new(total_w, total_h);
        // Right-to-left column progression (standard vertical-rl layout).
        let mut col_x = total_w;
        for col in &columns {
            col_x = col_x.saturating_sub(col.width);
            let mut y = match align {
                TextAlign::Left => 0,
                TextAlign::Center => (total_h.saturating_sub(col.height)) / 2,
                TextAlign::Right => total_h.saturating_sub(col.height),
            };
            for (glyph, adv) in col.glyphs.iter().zip(&col.advances) {
                if let Some(bmp) = glyph {
                    let gx = col_x + (col.width.saturating_sub(bmp.width())) / 2;
                    blit_or(&mut out, bmp, gx, y);
                }
                y = y.saturating_add(*adv);
            }
            col_x = col_x.saturating_sub(col_gap);
        }
        Ok(out)
    }

    #[cfg(test)]
    pub(crate) fn with_test_font() -> Self {
        let mut db = cosmic_text::fontdb::Database::new();
        db.load_font_data(
            include_bytes!("../../ptouch-gui/assets/fonts/DroidSansFallback.ttf").to_vec(),
        );
        db.set_sans_serif_family("Droid Sans Fallback");
        let font_system = FontSystem::new_with_locale_and_db("en-US".into(), db);
        Self {
            font_system,
            swash_cache: SwashCache::new(),
        }
    }

    /// Render one or more lines of text into a [`LabelBitmap`].
    ///
    /// - `lines`: text lines to render (joined with newlines)
    /// - `print_width`: height of the tape in pixels (this becomes the bitmap
    ///   height; called "print_width" for compatibility with the C API where
    ///   the tape width is the printable width)
    /// - `font_name`: font family name to use (e.g. "DejaVu Sans")
    /// - `font_size`: explicit font size in raster pixels (legacy behavior),
    ///   or `None` for auto-detect; physical boxes convert points separately
    /// - `font_margin`: margin in pixels on each side (top and bottom)
    /// - `align`: horizontal text alignment
    ///
    /// The renderer will:
    /// 1. If font_size is None, auto-detect the largest size that fits
    /// 2. Render the text into a buffer
    /// 3. Convert the rendered glyphs to a 1-bit bitmap
    pub fn render_text(
        &mut self,
        lines: &[&str],
        print_width: u32,
        font_name: &str,
        font_size: Option<f32>,
        font_margin: u32,
        align: TextAlign,
    ) -> Result<LabelBitmap> {
        if print_width == 0 {
            return Err(RenderError::Text("print_width must be > 0".into()));
        }

        let text = lines.join("\n");
        if text.is_empty() {
            return Err(RenderError::Text("no text to render".into()));
        }

        let num_lines = lines.len() as f32;
        let available_height = print_width.saturating_sub(font_margin * 2) as f32;

        if available_height <= 0.0 {
            return Err(RenderError::Text(
                "font_margin too large for tape width".into(),
            ));
        }

        // Determine font size
        let font_size = font_size.unwrap_or_else(|| {
            // Auto-detect: largest size where all lines fit vertically.
            // Line height ~ font_size * 1.2, total ~ line_height * num_lines
            let size = available_height / (num_lines * 1.2);
            size.max(4.0)
        });

        let line_height = (font_size * 1.2).ceil();
        let metrics = Metrics::new(font_size, line_height);

        let family = if font_name.is_empty() {
            Family::SansSerif
        } else {
            Family::Name(font_name)
        };
        let attrs = Attrs::new().family(family);
        let cosmic_align = Some(align.to_cosmic());

        // We do not know the final horizontal width yet. Use a large initial
        // width so cosmic-text does not wrap, then we measure the actual
        // extent and create a tight bitmap.
        let layout_width = 16384.0f32;

        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        buffer.set_size(Some(layout_width), Some(available_height));
        buffer.set_text(&text, &attrs, Shaping::Advanced, cosmic_align);
        buffer.shape_until_scroll(&mut self.font_system, true);

        // Measure tight horizontal extent (min_x..max_x) from layout runs.
        // With Center/Right alignment, cosmic-text offsets glyphs within the
        // large layout_width. We subtract min_x so the bitmap is tight.
        let mut min_x: f32 = f32::MAX;
        let mut max_x: f32 = 0.0;
        for run in buffer.layout_runs() {
            for g in run.glyphs.iter() {
                min_x = min_x.min(g.x);
                max_x = max_x.max(g.x + g.w);
            }
        }
        if min_x == f32::MAX {
            min_x = 0.0;
        }

        let bitmap_width = ((max_x - min_x).ceil() as u32).max(1);
        let bitmap_height = print_width;
        let x_offset = min_x.floor() as i32;

        let mut bitmap = LabelBitmap::new(bitmap_width, bitmap_height);

        // Vertical centering offset
        let total_text_height = (num_lines * line_height) as u32;
        let y_offset = if total_text_height < bitmap_height {
            ((bitmap_height - total_text_height) / 2) as i32
        } else {
            font_margin as i32
        };

        // Draw glyphs onto the bitmap
        let text_color = Color::rgb(0, 0, 0);
        buffer.draw(
            &mut self.font_system,
            &mut self.swash_cache,
            text_color,
            |x, y, w, h, color| {
                let alpha = color.a();
                if alpha < 128 {
                    return;
                }
                let px = x - x_offset;
                let py = y + y_offset;
                for dy in 0..h as i32 {
                    for dx in 0..w as i32 {
                        let fx = px + dx;
                        let fy = py + dy;
                        if fx >= 0 && fy >= 0 {
                            bitmap.set_pixel(fx as u32, fy as u32, true);
                        }
                    }
                }
            },
        );

        Ok(bitmap)
    }
}

fn should_rotate_vertical_punctuation(grapheme: &str) -> bool {
    matches!(
        grapheme,
        "-" | "\u{2013}"
            | "\u{2014}"
            | "\u{30FC}"
            | "("
            | ")"
            | "\u{FF08}"
            | "\u{FF09}"
            | "["
            | "]"
            | "\u{3010}"
            | "\u{3011}"
            | "\u{300C}"
            | "\u{300D}"
            | "\u{300E}"
            | "\u{300F}"
            | "\u{3008}"
            | "\u{3009}"
            | "\u{300A}"
            | "\u{300B}"
            | "{"
            | "}"
            | "~"
            | "\u{301C}"
    )
}

fn blit_or(dst: &mut LabelBitmap, src: &LabelBitmap, ox: u32, oy: u32) {
    for y in 0..src.height() {
        let dy = oy + y;
        if dy >= dst.height() {
            break;
        }
        for x in 0..src.width() {
            let dx = ox + x;
            if dx >= dst.width() {
                break;
            }
            if src.get_pixel(x, y) {
                dst.set_pixel(dx, dy, true);
            }
        }
    }
}

fn dilate_bitmap(src: &LabelBitmap, radius: u32) -> Result<LabelBitmap> {
    let w = src.width().saturating_add(radius.saturating_mul(2));
    let h = src.height().saturating_add(radius.saturating_mul(2));
    if w > 1_000_000 || u64::from(w) * u64::from(h) > 16_777_216 {
        return Err(RenderError::DimensionMismatch(
            "text effect raster is too large".into(),
        ));
    }
    let mut dst = LabelBitmap::new(w, h);
    let r = radius as i32;
    let r_sq = r * r;
    let mut offsets = Vec::new();
    for dy in -r..=r {
        for dx in -r..=r {
            if dx * dx + dy * dy <= r_sq {
                offsets.push((dx, dy));
            }
        }
    }
    for y in 0..src.height() {
        for x in 0..src.width() {
            if src.get_pixel(x, y) {
                let cx = x as i32 + r;
                let cy = y as i32 + r;
                for &(dx, dy) in &offsets {
                    dst.set_pixel((cx + dx) as u32, (cy + dy) as u32, true);
                }
            }
        }
    }
    Ok(dst)
}

fn apply_text_effect(
    base: LabelBitmap,
    font_size_px: f32,
    effect: TextEffect,
) -> Result<RasterLayer> {
    if !base.data().iter().any(|b| *b != 0) {
        return Ok(RasterLayer::from_ink(base));
    }
    match effect {
        TextEffect::None => Ok(RasterLayer::from_ink(base)),
        TextEffect::Outline => {
            let r = (font_size_px * 0.045).round().clamp(1.0, 3.0) as u32;
            let mut out = dilate_bitmap(&base, r)?;
            for y in 0..base.height() {
                for x in 0..base.width() {
                    if base.get_pixel(x, y) {
                        out.set_pixel(x + r, y + r, false);
                    }
                }
            }
            Ok(RasterLayer::from_ink(out))
        }
        TextEffect::Shadow => {
            let offset = (font_size_px * 0.09).round().clamp(2.0, 6.0) as u32;
            let gap = (offset / 2).clamp(1, 2);
            let w = base.width().saturating_add(offset);
            let h = base.height().saturating_add(offset);
            if w > 1_000_000 || u64::from(w) * u64::from(h) > 16_777_216 {
                return Err(RenderError::DimensionMismatch(
                    "shadow text raster is too large".into(),
                ));
            }
            let halo = dilate_bitmap(&base, gap)?;
            let mut out = LabelBitmap::new(w, h);
            // Draw shifted shadow except where the separation halo around the main glyph sits.
            for y in 0..base.height() {
                for x in 0..base.width() {
                    if base.get_pixel(x, y) {
                        let sx = x + offset;
                        let sy = y + offset;
                        let hx = sx + gap;
                        let hy = sy + gap;
                        let in_halo =
                            hx < halo.width() && hy < halo.height() && halo.get_pixel(hx, hy);
                        if !in_halo {
                            out.set_pixel(sx, sy, true);
                        }
                    }
                }
            }
            blit_or(&mut out, &base, 0, 0);
            Ok(RasterLayer::from_ink(out))
        }
        TextEffect::OutlineShadow => {
            let r = (font_size_px * 0.045).round().clamp(1.0, 3.0) as u32;
            let offset = (font_size_px * 0.09).round().clamp(2.0, 6.0) as u32;
            let outline = dilate_bitmap(&base, r)?;
            let halo_r = r + 1;
            let halo = dilate_bitmap(&base, halo_r)?;
            let w = outline.width().saturating_add(offset);
            let h = outline.height().saturating_add(offset);
            if w > 1_000_000 || u64::from(w) * u64::from(h) > 16_777_216 {
                return Err(RenderError::DimensionMismatch(
                    "outline shadow text raster is too large".into(),
                ));
            }
            let mut out = LabelBitmap::new(w, h);
            // Draw shifted shadow outside the outer halo.
            for y in 0..base.height() {
                for x in 0..base.width() {
                    if base.get_pixel(x, y) {
                        let sx = x + r + offset;
                        let sy = y + r + offset;
                        let hx = sx + 1;
                        let hy = sy + 1;
                        let in_halo =
                            hx < halo.width() && hy < halo.height() && halo.get_pixel(hx, hy);
                        if !in_halo {
                            out.set_pixel(sx, sy, true);
                        }
                    }
                }
            }
            // Draw hollow outline on top.
            for y in 0..outline.height() {
                for x in 0..outline.width() {
                    if outline.get_pixel(x, y) {
                        let inside = x >= r
                            && y >= r
                            && x - r < base.width()
                            && y - r < base.height()
                            && base.get_pixel(x - r, y - r);
                        if !inside {
                            out.set_pixel(x, y, true);
                        }
                    }
                }
            }
            Ok(RasterLayer::from_ink(out))
        }
        TextEffect::Invert => {
            let pad = (font_size_px * 0.14).round().clamp(2.0, 12.0) as u32;
            let w = base.width().saturating_add(pad.saturating_mul(2));
            let h = base.height().saturating_add(pad.saturating_mul(2));
            if w > 1_000_000 || u64::from(w) * u64::from(h) > 16_777_216 {
                return Err(RenderError::DimensionMismatch(
                    "inverted text raster is too large".into(),
                ));
            }
            let mut ink = LabelBitmap::new(w, h);
            let mut coverage = LabelBitmap::new(w, h);
            for y in 0..h {
                for x in 0..w {
                    coverage.set_pixel(x, y, true);
                    let glyph_pixel = x >= pad
                        && y >= pad
                        && x - pad < base.width()
                        && y - pad < base.height()
                        && base.get_pixel(x - pad, y - pad);
                    if !glyph_pixel {
                        ink.set_pixel(x, y, true);
                    }
                }
            }
            Ok(RasterLayer {
                ink,
                coverage: Some(coverage),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_text_align_conversion() {
        assert_eq!(TextAlign::Left.to_cosmic(), Align::Left);
        assert_eq!(TextAlign::Center.to_cosmic(), Align::Center);
        assert_eq!(TextAlign::Right.to_cosmic(), Align::Right);
    }

    #[test]
    fn test_empty_text_error() {
        let mut renderer = TextRenderer::new();
        let result = renderer.render_text(&[], 64, "sans-serif", None, 2, TextAlign::Center);
        assert!(result.is_err());
    }

    #[test]
    fn test_zero_width_error() {
        let mut renderer = TextRenderer::new();
        let result = renderer.render_text(&["hello"], 0, "sans-serif", None, 0, TextAlign::Center);
        assert!(result.is_err());
    }

    #[test]
    fn test_render_basic_text() {
        let mut renderer = TextRenderer::new();
        // Use a generic family so it works even without specific fonts
        let result = renderer.render_text(&["Test"], 64, "", Some(24.0), 2, TextAlign::Left);
        // This may succeed or fail depending on available system fonts.
        // We just verify it does not panic.
        if let Ok(bmp) = result {
            assert!(bmp.width() > 0);
            assert_eq!(bmp.height(), 64);
        }
    }

    #[test]
    fn inline_sizes_and_underline_change_ink_without_altering_plain_output() {
        use crate::styled_text::{StyleSpan, TextStyle};
        let mut renderer = TextRenderer::with_test_font();
        let plain = renderer
            .render_unbounded("Ag口", "", 20.0, TextAlign::Left, 1.2)
            .unwrap();
        let empty = renderer
            .render_unbounded_styled("Ag口", "", 20.0, TextAlign::Left, 1.2, &[], 12.0)
            .unwrap();
        assert_eq!(plain.data(), empty.data());
        let styles = vec![StyleSpan {
            start: 2,
            end: 3,
            style: TextStyle {
                font_size: Some(24.0),
                underline: true,
                ..Default::default()
            },
        }];
        let rich = renderer
            .render_unbounded_styled("Ag口", "", 20.0, TextAlign::Left, 1.2, &styles, 12.0)
            .unwrap();
        assert!(rich.width() > plain.width());
        assert!(rich.height() > plain.height());
        assert!(rich.data().iter().any(|byte| *byte != 0));
    }

    #[test]
    fn strikethrough_renders_into_the_print_bitmap_at_multiple_sizes() {
        use crate::styled_text::{StyleSpan, TextStyle};
        let mut renderer = TextRenderer::with_test_font();
        for size in [16.0, 32.0] {
            let mut styles = vec![StyleSpan {
                start: 0,
                end: 5,
                style: TextStyle::default(),
            }];
            let plain = renderer
                .render_unbounded_styled("A  口B", "", size, TextAlign::Left, 1.2, &styles, 12.0)
                .unwrap();
            styles[0].style.strikethrough = true;
            let struck = renderer
                .render_unbounded_styled("A  口B", "", size, TextAlign::Left, 1.2, &styles, 12.0)
                .unwrap();
            let ink = |b: &LabelBitmap| b.data().iter().map(|v| v.count_ones()).sum::<u32>();
            assert!(
                ink(&struck) > ink(&plain),
                "decoration must be present in exported pixels"
            );
            styles[0].style.strikethrough = false;
            let cleared = renderer
                .render_unbounded_styled("A  口B", "", size, TextAlign::Left, 1.2, &styles, 12.0)
                .unwrap();
            assert_eq!(plain, cleared);
        }
    }

    #[test]
    fn vertical_text_stacks_glyphs_and_orders_columns_right_to_left() {
        let mut renderer = TextRenderer::with_test_font();
        let horiz = renderer
            .render_unbounded_styled_with_options(
                "ABCD",
                "",
                20.0,
                TextAlign::Center,
                1.2,
                &[],
                12.0,
                false,
                TextEffect::None,
            )
            .unwrap();
        let vert = renderer
            .render_unbounded_styled_with_options(
                "ABCD",
                "",
                20.0,
                TextAlign::Center,
                1.2,
                &[],
                12.0,
                true,
                TextEffect::None,
            )
            .unwrap();
        assert!(
            vert.ink.height() > horiz.ink.height() * 2,
            "vertical single line must be much taller than horizontal"
        );
        assert!(
            vert.ink.width() < horiz.ink.width(),
            "vertical single line must be narrower than horizontal"
        );

        // Two-column vertical text places first line on the right and second on the left.
        // Use CJK glyphs present in DroidSansFallback so both columns render real shapes.
        let two_cols = renderer
            .render_unbounded_styled_with_options(
                "口口口\n一",
                "",
                24.0,
                TextAlign::Left,
                1.2,
                &[],
                12.0,
                true,
                TextEffect::None,
            )
            .unwrap();
        let ink = &two_cols.ink;
        let half_x = ink.width() / 2;
        let left_ink: u32 = (0..ink.height())
            .flat_map(|y| (0..half_x).map(move |x| u32::from(ink.get_pixel(x, y))))
            .sum();
        let right_ink: u32 = (0..ink.height())
            .flat_map(|y| (half_x..ink.width()).map(move |x| u32::from(ink.get_pixel(x, y))))
            .sum();
        assert!(
            right_ink > left_ink * 2,
            "first column ('W') should render on the right side (vertical-rl): left={left_ink}, right={right_ink}"
        );
    }

    #[test]
    fn text_effects_produce_distinct_ink_and_invert_provides_coverage() {
        let mut renderer = TextRenderer::with_test_font();
        let plain = renderer
            .render_unbounded_styled_with_options(
                "HI",
                "",
                28.0,
                TextAlign::Left,
                1.2,
                &[],
                12.0,
                false,
                TextEffect::None,
            )
            .unwrap();
        let outline = renderer
            .render_unbounded_styled_with_options(
                "HI",
                "",
                28.0,
                TextAlign::Left,
                1.2,
                &[],
                12.0,
                false,
                TextEffect::Outline,
            )
            .unwrap();
        let shadow = renderer
            .render_unbounded_styled_with_options(
                "HI",
                "",
                28.0,
                TextAlign::Left,
                1.2,
                &[],
                12.0,
                false,
                TextEffect::Shadow,
            )
            .unwrap();
        let outline_shadow = renderer
            .render_unbounded_styled_with_options(
                "HI",
                "",
                28.0,
                TextAlign::Left,
                1.2,
                &[],
                12.0,
                false,
                TextEffect::OutlineShadow,
            )
            .unwrap();
        let invert = renderer
            .render_unbounded_styled_with_options(
                "HI",
                "",
                28.0,
                TextAlign::Left,
                1.2,
                &[],
                12.0,
                false,
                TextEffect::Invert,
            )
            .unwrap();

        assert!(outline.coverage.is_none());
        assert!(outline.ink.width() > plain.ink.width());
        assert!(shadow.ink.width() > plain.ink.width());
        assert!(outline_shadow.ink.width() > outline.ink.width());
        assert_ne!(outline.ink, plain.ink);
        assert_ne!(shadow.ink, plain.ink);
        assert_ne!(outline_shadow.ink, outline.ink);

        let cov = invert.coverage.expect("invert must supply coverage mask");
        assert_eq!(cov.width(), invert.ink.width());
        assert_eq!(cov.height(), invert.ink.height());
        // Corner of inverted plaque is solid ink while interior glyph pixels are knocked out.
        assert!(invert.ink.get_pixel(0, 0));
        assert!(
            (0..invert.ink.height())
                .any(|y| (0..invert.ink.width()).any(|x| !invert.ink.get_pixel(x, y)))
        );
    }
}
