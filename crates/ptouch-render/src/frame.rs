// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Procedural 9-slice monochrome frames with physical stroke and corner sizing.
//!
//! All frame designs are original vector geometry generated in code for clean
//! 1-bit rendering at 180 and 360 DPI.

use resvg::tiny_skia::{
    FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, StrokeDash,
    Transform,
};
use serde::{Deserialize, Serialize};

use crate::{RenderError, Result, bitmap::LabelBitmap, surface::RasterLayer};

const MAX_FRAME_PIXELS: u64 = 16_777_216;
const MAX_FRAME_DIMENSION: u32 = 1_000_000;
const MAX_FRAME_MARKS: usize = 65_536;
const KAPPA: f32 = 0.552_284_8;

/// Built-in clean-room frame geometry and decorative border styles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameKind {
    /// Single rectangular outline.
    #[default]
    Simple,
    /// Two parallel rectangular outlines.
    Double,
    /// Heavy outer outline paired with a fine inner hairline.
    ThickThin,
    /// Smooth rounded-corner rectangle.
    Rounded,
    /// 45-degree beveled corners.
    Chamfered,
    /// Stepped inward corner notches.
    Notched,
    /// Left and right vertical brackets with inward caps.
    Brackets,
    /// Solid outer border with a dashed inner stitch line.
    Stitched,
    /// Border with four-point star medallions in each corner.
    CornerStars,
    /// Border with diamond accents in each corner.
    CornerDiamonds,
    /// Double-ruled border with geometric spiral corner curls.
    CornerScrolls,
    /// Perimeter of evenly spaced circular pearls.
    PearlBorder,
    /// Repeating semicircular wave border.
    Scalloped,
    /// Plaque silhouette with concave corner cutouts and an inner rule.
    Badge,
}

impl FrameKind {
    /// Ordered list of geometric frames for UI menus and iteration.
    pub const GEOMETRIC: &'static [Self] = &[
        Self::Simple,
        Self::Double,
        Self::ThickThin,
        Self::Rounded,
        Self::Chamfered,
        Self::Notched,
        Self::Brackets,
        Self::Stitched,
    ];

    /// Ordered list of decorative frames for UI menus and iteration.
    pub const DECORATIVE: &'static [Self] = &[
        Self::CornerStars,
        Self::CornerDiamonds,
        Self::CornerScrolls,
        Self::PearlBorder,
        Self::Scalloped,
        Self::Badge,
    ];

    /// All supported frame variants in display order.
    pub const ALL: &'static [Self] = &[
        Self::Simple,
        Self::Double,
        Self::ThickThin,
        Self::Rounded,
        Self::Chamfered,
        Self::Notched,
        Self::Brackets,
        Self::Stitched,
        Self::CornerStars,
        Self::CornerDiamonds,
        Self::CornerScrolls,
        Self::PearlBorder,
        Self::Scalloped,
        Self::Badge,
    ];

    /// Human-readable label shown in menus and the properties panel.
    pub fn label(self) -> &'static str {
        match self {
            Self::Simple => "Simple",
            Self::Double => "Double",
            Self::ThickThin => "Thick & Thin",
            Self::Rounded => "Rounded",
            Self::Chamfered => "Chamfered",
            Self::Notched => "Notched",
            Self::Brackets => "Brackets",
            Self::Stitched => "Stitched",
            Self::CornerStars => "Corner Stars",
            Self::CornerDiamonds => "Corner Diamonds",
            Self::CornerScrolls => "Corner Scrolls",
            Self::PearlBorder => "Pearl Border",
            Self::Scalloped => "Scalloped",
            Self::Badge => "Badge",
        }
    }
}

/// Interior background behavior for a frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameFill {
    /// Leave the frame interior transparent so lower layers show through.
    #[default]
    None,
    /// Cover lower layers inside the frame silhouette with tape background.
    Paper,
}

/// Physical configuration of a decorative or geometric frame object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FrameStyle {
    pub kind: FrameKind,
    pub fill: FrameFill,
    /// Primary stroke thickness in millimeters.
    pub stroke_width_mm: f64,
    /// Characteristic corner radius or ornament size in millimeters.
    pub corner_size_mm: f64,
}

impl Default for FrameStyle {
    fn default() -> Self {
        Self {
            kind: FrameKind::Simple,
            fill: FrameFill::None,
            stroke_width_mm: 0.35,
            corner_size_mm: 2.0,
        }
    }
}

impl FrameStyle {
    /// Validate physical dimensions before rendering or serialization.
    pub fn validate(&self) -> Result<()> {
        if !self.stroke_width_mm.is_finite() || !(0.05..=20.0).contains(&self.stroke_width_mm) {
            return Err(RenderError::Layout(
                "frame stroke width must be in 0.05-20 mm".into(),
            ));
        }
        if !self.corner_size_mm.is_finite() || !(0.5..=50.0).contains(&self.corner_size_mm) {
            return Err(RenderError::Layout(
                "frame corner size must be in 0.5-50 mm".into(),
            ));
        }
        Ok(())
    }

    /// Rasterize an unrotated frame at the requested pixel dimensions and DPI.
    pub fn raster(&self, width: u32, height: u32, dpi: u16) -> Result<RasterLayer> {
        self.validate()?;
        if width == 0
            || height == 0
            || dpi == 0
            || width > MAX_FRAME_DIMENSION
            || height > MAX_FRAME_DIMENSION
            || u64::from(width) * u64::from(height) > MAX_FRAME_PIXELS
        {
            return Err(RenderError::Layout(
                "frame dimensions exceed the raster limit or DPI is zero".into(),
            ));
        }

        let ppm = f64::from(dpi) / 25.4;
        let w = width as f32;
        let h = height as f32;
        let min_dim = w.min(h);
        let stroke = (self.stroke_width_mm * ppm)
            .max(1.0)
            .min(f64::from((min_dim / 3.0).max(1.0))) as f32;
        let corner = (self.corner_size_mm * ppm)
            .max(f64::from(stroke * 2.0))
            .min(f64::from(min_dim * 0.42)) as f32;

        let mut ink_pixmap = Pixmap::new(width, height)
            .ok_or_else(|| RenderError::Layout("cannot allocate frame raster".into()))?;
        let paint = Paint {
            anti_alias: false,
            ..Paint::default()
        };

        let coverage = match self.fill {
            FrameFill::None => None,
            FrameFill::Paper => Some(self.outer_coverage(width, height, corner, &paint)?),
        };

        if min_dim < 3.0 {
            let mut ink = LabelBitmap::new(width, height);
            for y in 0..height {
                for x in 0..width {
                    if x == 0 || y == 0 || x + 1 == width || y + 1 == height {
                        ink.set_pixel(x, y, true);
                    }
                }
            }
            return Ok(RasterLayer { ink, coverage });
        }

        self.draw_frame(&mut ink_pixmap, &paint, w, h, stroke, corner)?;

        let mut ink = alpha_bitmap(&ink_pixmap);
        symmetrize_quadrants(&mut ink);
        if let Some(mask) = &coverage {
            for y in 0..height {
                for x in 0..width {
                    if !mask.get_pixel(x, y) {
                        ink.set_pixel(x, y, false);
                    }
                }
            }
        }
        if !has_ink(&ink) {
            ink.set_pixel(0, 0, true);
            symmetrize_quadrants(&mut ink);
        }

        Ok(RasterLayer { ink, coverage })
    }

    fn outer_coverage(
        &self,
        width: u32,
        height: u32,
        corner: f32,
        paint: &Paint,
    ) -> Result<LabelBitmap> {
        let w = width as f32;
        let h = height as f32;
        let path = match self.kind {
            FrameKind::Rounded => rounded_rect_path(0.0, 0.0, w, h, corner),
            FrameKind::Chamfered => chamfered_rect_path(0.0, 0.0, w, h, corner),
            FrameKind::Notched => notched_rect_path(0.0, 0.0, w, h, corner * 0.75),
            FrameKind::Badge => badge_rect_path(0.0, 0.0, w, h, corner * 0.8),
            _ => {
                let mut mask = LabelBitmap::new(width, height);
                for y in 0..height {
                    for x in 0..width {
                        mask.set_pixel(x, y, true);
                    }
                }
                return Ok(mask);
            }
        };
        let Some(path) = path else {
            let mut mask = LabelBitmap::new(width, height);
            for y in 0..height {
                for x in 0..width {
                    mask.set_pixel(x, y, true);
                }
            }
            return Ok(mask);
        };
        let mut pixmap = Pixmap::new(width, height)
            .ok_or_else(|| RenderError::Layout("cannot allocate frame mask".into()))?;
        pixmap.fill_path(&path, paint, FillRule::Winding, Transform::identity(), None);
        let mut mask = alpha_bitmap(&pixmap);
        symmetrize_quadrants(&mut mask);
        if !has_ink(&mask) {
            mask.set_pixel(width / 2, height / 2, true);
        }
        Ok(mask)
    }

    fn draw_frame(
        &self,
        pixmap: &mut Pixmap,
        paint: &Paint,
        w: f32,
        h: f32,
        stroke: f32,
        corner: f32,
    ) -> Result<()> {
        let half = stroke / 2.0;
        let base_stroke = Stroke {
            width: stroke,
            line_join: LineJoin::Miter,
            ..Stroke::default()
        };

        match self.kind {
            FrameKind::Simple => {
                stroke_rect(
                    pixmap,
                    paint,
                    &base_stroke,
                    half,
                    half,
                    w - stroke,
                    h - stroke,
                );
            }
            FrameKind::Double => {
                stroke_rect(
                    pixmap,
                    paint,
                    &base_stroke,
                    half,
                    half,
                    w - stroke,
                    h - stroke,
                );
                let inset = stroke * 2.0 + 1.0;
                if w > inset * 2.0 + stroke && h > inset * 2.0 + stroke {
                    stroke_rect(
                        pixmap,
                        paint,
                        &base_stroke,
                        inset + half,
                        inset + half,
                        w - 2.0 * inset - stroke,
                        h - 2.0 * inset - stroke,
                    );
                }
            }
            FrameKind::ThickThin => {
                let outer_w = (stroke * 1.8).min((w.min(h) / 5.0).max(stroke));
                let outer_stroke = Stroke {
                    width: outer_w,
                    ..base_stroke.clone()
                };
                stroke_rect(
                    pixmap,
                    paint,
                    &outer_stroke,
                    outer_w / 2.0,
                    outer_w / 2.0,
                    w - outer_w,
                    h - outer_w,
                );
                let inner_w = (stroke * 0.65).max(1.0);
                let gap = (stroke * 1.2).max(1.5);
                let inset = outer_w + gap;
                if w > inset * 2.0 + inner_w && h > inset * 2.0 + inner_w {
                    let inner_stroke = Stroke {
                        width: inner_w,
                        ..base_stroke.clone()
                    };
                    stroke_rect(
                        pixmap,
                        paint,
                        &inner_stroke,
                        inset + inner_w / 2.0,
                        inset + inner_w / 2.0,
                        w - 2.0 * inset - inner_w,
                        h - 2.0 * inset - inner_w,
                    );
                }
            }
            FrameKind::Rounded => {
                let r = (corner - half).max(1.0);
                if let Some(path) = rounded_rect_path(half, half, w - stroke, h - stroke, r) {
                    pixmap.stroke_path(&path, paint, &base_stroke, Transform::identity(), None);
                }
            }
            FrameKind::Chamfered => {
                let c = (corner - half).max(1.0);
                if let Some(path) = chamfered_rect_path(half, half, w - stroke, h - stroke, c) {
                    pixmap.stroke_path(&path, paint, &base_stroke, Transform::identity(), None);
                }
            }
            FrameKind::Notched => {
                let c = (corner * 0.75 - half).max(1.0);
                if let Some(path) = notched_rect_path(half, half, w - stroke, h - stroke, c) {
                    pixmap.stroke_path(&path, paint, &base_stroke, Transform::identity(), None);
                }
            }
            FrameKind::Brackets => {
                let cap = corner.min(w * 0.35);
                let bracket_stroke = Stroke {
                    width: (stroke * 1.25).min((w.min(h) / 4.0).max(stroke)),
                    line_cap: LineCap::Square,
                    ..base_stroke.clone()
                };
                let bh = bracket_stroke.width / 2.0;
                let mut builder = PathBuilder::new();
                // Left bracket
                builder.move_to(cap, bh);
                builder.line_to(bh, bh);
                builder.line_to(bh, h - bh);
                builder.line_to(cap, h - bh);
                // Right bracket
                builder.move_to(w - cap, bh);
                builder.line_to(w - bh, bh);
                builder.line_to(w - bh, h - bh);
                builder.line_to(w - cap, h - bh);
                if let Some(path) = builder.finish() {
                    pixmap.stroke_path(&path, paint, &bracket_stroke, Transform::identity(), None);
                }
            }
            FrameKind::Stitched => {
                stroke_rect(
                    pixmap,
                    paint,
                    &base_stroke,
                    half,
                    half,
                    w - stroke,
                    h - stroke,
                );
                let inset = stroke * 2.0 + 1.5;
                if w > inset * 2.0 + stroke && h > inset * 2.0 + stroke {
                    let dash_len = (stroke * 3.0).max(3.0);
                    let gap_len = (stroke * 2.0).max(2.0);
                    let period = f64::from(dash_len + gap_len);
                    let perimeter = 2.0 * (f64::from(w) + f64::from(h));
                    if (perimeter / period) as usize > MAX_FRAME_MARKS {
                        return Err(RenderError::Layout(
                            "frame stitch pattern has too many marks".into(),
                        ));
                    }
                    let mut stitch = Stroke {
                        width: (stroke * 0.8).max(1.0),
                        ..Stroke::default()
                    };
                    stitch.dash = StrokeDash::new(vec![dash_len, gap_len], 0.0);
                    let sh = stitch.width / 2.0;
                    stroke_rect(
                        pixmap,
                        paint,
                        &stitch,
                        inset + sh,
                        inset + sh,
                        w - 2.0 * inset - stitch.width,
                        h - 2.0 * inset - stitch.width,
                    );
                }
            }
            FrameKind::CornerStars => {
                stroke_rect(
                    pixmap,
                    paint,
                    &base_stroke,
                    half,
                    half,
                    w - stroke,
                    h - stroke,
                );
                let motif = corner.min(w.min(h) * 0.32);
                let inset = motif * 0.55;
                if w > inset * 2.0 + stroke && h > inset * 2.0 + stroke {
                    let inner_stroke = Stroke {
                        width: (stroke * 0.7).max(1.0),
                        ..base_stroke.clone()
                    };
                    stroke_rect(
                        pixmap,
                        paint,
                        &inner_stroke,
                        inset,
                        inset,
                        w - 2.0 * inset,
                        h - 2.0 * inset,
                    );
                }
                let radius = (motif * 0.42).max(2.0);
                let cx = stroke + radius;
                let cy = stroke + radius;
                if w > cx * 2.2 && h > cy * 2.2 {
                    draw_four_point_star(pixmap, paint, cx, cy, radius);
                }
            }
            FrameKind::CornerDiamonds => {
                stroke_rect(
                    pixmap,
                    paint,
                    &base_stroke,
                    half,
                    half,
                    w - stroke,
                    h - stroke,
                );
                let motif = corner.min(w.min(h) * 0.34);
                let r = (motif * 0.38).max(2.0);
                let cx = stroke + r + 1.0;
                let cy = stroke + r + 1.0;
                if w > cx * 2.2 && h > cy * 2.2 {
                    draw_diamond(pixmap, paint, cx, cy, r);
                    // Small inward framing rule connecting the corner diamonds.
                    let rule_inset = cy + r * 0.35;
                    let inner_stroke = Stroke {
                        width: (stroke * 0.7).max(1.0),
                        ..base_stroke.clone()
                    };
                    let mut builder = PathBuilder::new();
                    builder.move_to(cx + r + 1.5, cy);
                    builder.line_to(w / 2.0, cy);
                    builder.move_to(cx, cy + r + 1.5);
                    builder.line_to(cx, h / 2.0);
                    if w > rule_inset * 2.5
                        && h > rule_inset * 2.5
                        && let Some(path) = builder.finish()
                    {
                        pixmap.stroke_path(
                            &path,
                            paint,
                            &inner_stroke,
                            Transform::identity(),
                            None,
                        );
                    }
                }
            }
            FrameKind::CornerScrolls => {
                stroke_rect(
                    pixmap,
                    paint,
                    &base_stroke,
                    half,
                    half,
                    w - stroke,
                    h - stroke,
                );
                let motif = corner.min(w.min(h) * 0.36);
                let step = (stroke * 1.8).max(2.0);
                if motif > step * 1.5 && w > motif * 2.4 && h > motif * 2.4 {
                    // Geometric stepped spiral in the top-left corner (mirrored to all 4 corners).
                    let mut builder = PathBuilder::new();
                    let x0 = half + step;
                    let y0 = half + step;
                    let x1 = motif;
                    let y1 = motif;
                    builder.move_to(x1, y0);
                    builder.line_to(x0, y0);
                    builder.line_to(x0, y1);
                    let x2 = (x0 + step).min(x1 - 1.0);
                    let y2 = (y0 + step).min(y1 - 1.0);
                    if x2 < x1 && y2 < y1 {
                        builder.line_to(x2, y1);
                        builder.line_to(x2, y2);
                        builder.line_to(x1, y2);
                    }
                    if let Some(path) = builder.finish() {
                        pixmap.stroke_path(&path, paint, &base_stroke, Transform::identity(), None);
                    }
                    // Inner connecting rails along top and left edges toward center.
                    let rail_stroke = Stroke {
                        width: (stroke * 0.75).max(1.0),
                        ..base_stroke.clone()
                    };
                    let mut rail = PathBuilder::new();
                    rail.move_to(x1 + step * 0.5, y0);
                    rail.line_to(w / 2.0, y0);
                    rail.move_to(x0, y1 + step * 0.5);
                    rail.line_to(x0, h / 2.0);
                    if let Some(path) = rail.finish() {
                        pixmap.stroke_path(&path, paint, &rail_stroke, Transform::identity(), None);
                    }
                }
            }
            FrameKind::PearlBorder => {
                let r = (stroke * 1.1).max(1.5).min(w.min(h) * 0.16);
                let pitch = (r * 3.0).max(3.0);
                let span_x = (w - 2.0 * r).max(0.0);
                let span_y = (h - 2.0 * r).max(0.0);
                let nx = ((span_x / pitch).round() as usize).max(1);
                let ny = ((span_y / pitch).round() as usize).max(1);
                if nx.saturating_add(ny).saturating_mul(2) > MAX_FRAME_MARKS {
                    return Err(RenderError::Layout(
                        "pearl border has too many marks".into(),
                    ));
                }
                let step_x = if nx > 0 { span_x / nx as f32 } else { 0.0 };
                let step_y = if ny > 0 { span_y / ny as f32 } else { 0.0 };
                for i in 0..=nx.div_ceil(2) {
                    let cx = r + step_x * i as f32;
                    fill_circle(pixmap, paint, cx, r, r);
                }
                for j in 1..=ny.div_ceil(2) {
                    let cy = r + step_y * j as f32;
                    fill_circle(pixmap, paint, r, cy, r);
                }
            }
            FrameKind::Scalloped => {
                let arch_r = (corner * 0.55).max(stroke * 1.8).min(w.min(h) * 0.22);
                let diam = arch_r * 2.0;
                let inset = half + arch_r;
                let span_x = (w - 2.0 * inset).max(0.0);
                let span_y = (h - 2.0 * inset).max(0.0);
                let nx = ((span_x / diam).round() as usize).max(1);
                let ny = ((span_y / diam).round() as usize).max(1);
                if nx.saturating_add(ny).saturating_mul(2) > MAX_FRAME_MARKS {
                    return Err(RenderError::Layout(
                        "scalloped border has too many arcs".into(),
                    ));
                }
                let step_x = if span_x > 0.0 {
                    span_x / nx as f32
                } else {
                    0.0
                };
                let step_y = if span_y > 0.0 {
                    span_y / ny as f32
                } else {
                    0.0
                };
                let scallop_stroke = Stroke {
                    width: stroke,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                };
                let mut builder = PathBuilder::new();
                // Top edge scallops (left half; mirrored across center).
                // Each arch rises from the inner baseline (inset) up to the outer edge (half).
                let rx = (step_x / 2.0).max(1.0);
                for i in 0..nx.div_ceil(2) {
                    let x0 = inset + step_x * i as f32;
                    let x1 = x0 + step_x;
                    let xm = x0 + rx;
                    builder.move_to(x0, inset);
                    builder.cubic_to(x0, half, xm - rx * (1.0 - KAPPA), half, xm, half);
                    builder.cubic_to(xm + rx * (1.0 - KAPPA), half, x1, half, x1, inset);
                }
                // Left edge scallops (top half; mirrored across center).
                let ry_side = (step_y / 2.0).max(1.0);
                for j in 0..ny.div_ceil(2) {
                    let y0 = inset + step_y * j as f32;
                    let y1 = y0 + step_y;
                    let ym = y0 + ry_side;
                    builder.move_to(inset, y0);
                    builder.cubic_to(half, y0, half, ym - ry_side * (1.0 - KAPPA), half, ym);
                    builder.cubic_to(half, ym + ry_side * (1.0 - KAPPA), half, y1, inset, y1);
                }
                // Corner arch connecting (inset, inset) smoothly outward around the top-left corner.
                let r_corner = (inset - half).max(1.0);
                builder.move_to(inset, inset);
                builder.cubic_to(
                    half,
                    inset,
                    half,
                    inset - r_corner * (1.0 - KAPPA),
                    half + r_corner * 0.29,
                    half + r_corner * 0.29,
                );
                builder.cubic_to(
                    inset - r_corner * (1.0 - KAPPA),
                    half,
                    inset,
                    half,
                    inset,
                    inset,
                );
                if let Some(path) = builder.finish() {
                    pixmap.stroke_path(&path, paint, &scallop_stroke, Transform::identity(), None);
                }
            }
            FrameKind::Badge => {
                let c = (corner * 0.8).max(stroke * 2.0).min(w.min(h) * 0.35);
                if let Some(path) = badge_rect_path(half, half, w - stroke, h - stroke, c) {
                    pixmap.stroke_path(&path, paint, &base_stroke, Transform::identity(), None);
                }
                let inset = stroke * 2.0 + 1.5;
                let inner_c = (c - inset * 0.5).max(1.0);
                if w > (inset + inner_c) * 2.2 && h > (inset + inner_c) * 2.2 {
                    let inner_stroke = Stroke {
                        width: (stroke * 0.7).max(1.0),
                        ..base_stroke.clone()
                    };
                    if let Some(path) =
                        badge_rect_path(inset, inset, w - 2.0 * inset, h - 2.0 * inset, inner_c)
                    {
                        pixmap.stroke_path(
                            &path,
                            paint,
                            &inner_stroke,
                            Transform::identity(),
                            None,
                        );
                    }
                }
            }
        }
        Ok(())
    }
}

fn stroke_rect(
    pixmap: &mut Pixmap,
    paint: &Paint,
    stroke: &Stroke,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) {
    if let Some(rect) = Rect::from_xywh(x, y, w, h) {
        let path = PathBuilder::from_rect(rect);
        pixmap.stroke_path(&path, paint, stroke, Transform::identity(), None);
    }
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let k = r * KAPPA;
    let right = x + w;
    let bottom = y + h;
    let mut b = PathBuilder::new();
    b.move_to(x + r, y);
    b.line_to(right - r, y);
    b.cubic_to(right - r + k, y, right, y + r - k, right, y + r);
    b.line_to(right, bottom - r);
    b.cubic_to(
        right,
        bottom - r + k,
        right - r + k,
        bottom,
        right - r,
        bottom,
    );
    b.line_to(x + r, bottom);
    b.cubic_to(x + r - k, bottom, x, bottom - r + k, x, bottom - r);
    b.line_to(x, y + r);
    b.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    b.close();
    b.finish()
}

fn chamfered_rect_path(x: f32, y: f32, w: f32, h: f32, c: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let c = c.min(w / 2.0).min(h / 2.0).max(0.0);
    let right = x + w;
    let bottom = y + h;
    let mut b = PathBuilder::new();
    b.move_to(x + c, y);
    b.line_to(right - c, y);
    b.line_to(right, y + c);
    b.line_to(right, bottom - c);
    b.line_to(right - c, bottom);
    b.line_to(x + c, bottom);
    b.line_to(x, bottom - c);
    b.line_to(x, y + c);
    b.close();
    b.finish()
}

fn notched_rect_path(x: f32, y: f32, w: f32, h: f32, c: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let c = c.min(w / 3.0).min(h / 3.0).max(0.0);
    let right = x + w;
    let bottom = y + h;
    let mut b = PathBuilder::new();
    b.move_to(x + c, y);
    b.line_to(right - c, y);
    b.line_to(right - c, y + c);
    b.line_to(right, y + c);
    b.line_to(right, bottom - c);
    b.line_to(right - c, bottom - c);
    b.line_to(right - c, bottom);
    b.line_to(x + c, bottom);
    b.line_to(x + c, bottom - c);
    b.line_to(x, bottom - c);
    b.line_to(x, y + c);
    b.line_to(x + c, y + c);
    b.close();
    b.finish()
}

fn badge_rect_path(x: f32, y: f32, w: f32, h: f32, c: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let c = c.min(w / 3.0).min(h / 3.0).max(0.0);
    let k = c * KAPPA;
    let right = x + w;
    let bottom = y + h;
    let mut b = PathBuilder::new();
    // Concave inward circular cutouts at all four corners.
    b.move_to(x + c, y);
    b.line_to(right - c, y);
    b.cubic_to(right - c, y + k, right - k, y + c, right, y + c);
    b.line_to(right, bottom - c);
    b.cubic_to(
        right - k,
        bottom - c,
        right - c,
        bottom - k,
        right - c,
        bottom,
    );
    b.line_to(x + c, bottom);
    b.cubic_to(x + c, bottom - k, x + k, bottom - c, x, bottom - c);
    b.line_to(x, y + c);
    b.cubic_to(x + k, y + c, x + c, y + k, x + c, y);
    b.close();
    b.finish()
}

fn draw_four_point_star(pixmap: &mut Pixmap, paint: &Paint, cx: f32, cy: f32, r: f32) {
    let inner = r * 0.32;
    let mut b = PathBuilder::new();
    b.move_to(cx, cy - r);
    b.line_to(cx + inner, cy - inner);
    b.line_to(cx + r, cy);
    b.line_to(cx + inner, cy + inner);
    b.line_to(cx, cy + r);
    b.line_to(cx - inner, cy + inner);
    b.line_to(cx - r, cy);
    b.line_to(cx - inner, cy - inner);
    b.close();
    if let Some(path) = b.finish() {
        pixmap.fill_path(&path, paint, FillRule::Winding, Transform::identity(), None);
    }
}

fn draw_diamond(pixmap: &mut Pixmap, paint: &Paint, cx: f32, cy: f32, r: f32) {
    let mut b = PathBuilder::new();
    b.move_to(cx, cy - r);
    b.line_to(cx + r, cy);
    b.line_to(cx, cy + r);
    b.line_to(cx - r, cy);
    b.close();
    if let Some(path) = b.finish() {
        pixmap.fill_path(&path, paint, FillRule::Winding, Transform::identity(), None);
    }
}

fn fill_circle(pixmap: &mut Pixmap, paint: &Paint, cx: f32, cy: f32, r: f32) {
    if let Some(rect) = Rect::from_xywh(cx - r, cy - r, r * 2.0, r * 2.0) {
        let mut b = PathBuilder::new();
        b.push_oval(rect);
        if let Some(path) = b.finish() {
            pixmap.fill_path(&path, paint, FillRule::Winding, Transform::identity(), None);
        }
    }
}

fn alpha_bitmap(pixmap: &Pixmap) -> LabelBitmap {
    let mut bitmap = LabelBitmap::new(pixmap.width(), pixmap.height());
    let width = pixmap.width() as usize;
    for (index, pixel) in pixmap.pixels().iter().enumerate() {
        if pixel.alpha() >= 128 {
            bitmap.set_pixel((index % width) as u32, (index / width) as u32, true);
        }
    }
    bitmap
}

/// Mirror the top-left quadrant across both axes so every frame is strictly
/// symmetric at 1-bit printer resolution without edge aliasing drift.
fn symmetrize_quadrants(bitmap: &mut LabelBitmap) {
    let (width, height) = (bitmap.width(), bitmap.height());
    for y in 0..height.div_ceil(2) {
        for x in 0..width.div_ceil(2) {
            let value = bitmap.get_pixel(x, y);
            bitmap.set_pixel(width - 1 - x, y, value);
            bitmap.set_pixel(x, height - 1 - y, value);
            bitmap.set_pixel(width - 1 - x, height - 1 - y, value);
        }
    }
}

fn has_ink(bitmap: &LabelBitmap) -> bool {
    bitmap.data().iter().any(|byte| *byte != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_frame_kinds_render_symmetrically_with_clear_center() {
        for &kind in FrameKind::ALL {
            for dpi in [180_u16, 360] {
                let style = FrameStyle {
                    kind,
                    fill: FrameFill::None,
                    stroke_width_mm: 0.35,
                    corner_size_mm: 2.0,
                };
                let width = if dpi == 180 { 160 } else { 320 };
                let height = if dpi == 180 { 80 } else { 160 };
                let layer = style.raster(width, height, dpi).unwrap();
                assert!(layer.coverage.is_none(), "{kind:?} should stay transparent");
                assert!(has_ink(&layer.ink), "{kind:?} at {dpi} dpi must draw ink");
                assert!(
                    !layer.ink.get_pixel(width / 2, height / 2),
                    "{kind:?} at {dpi} dpi must keep interior center clear"
                );
                for y in 0..height {
                    for x in 0..width {
                        let p = layer.ink.get_pixel(x, y);
                        assert_eq!(
                            p,
                            layer.ink.get_pixel(width - 1 - x, y),
                            "{kind:?} horizontal symmetry failed at ({x},{y})"
                        );
                        assert_eq!(
                            p,
                            layer.ink.get_pixel(x, height - 1 - y),
                            "{kind:?} vertical symmetry failed at ({x},{y})"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn paper_fill_covers_interior_and_keeps_cut_corners_transparent() {
        for kind in [
            FrameKind::Rounded,
            FrameKind::Chamfered,
            FrameKind::Notched,
            FrameKind::Badge,
        ] {
            let style = FrameStyle {
                kind,
                fill: FrameFill::Paper,
                stroke_width_mm: 0.35,
                corner_size_mm: 3.0,
            };
            let layer = style.raster(140, 80, 180).unwrap();
            let coverage = layer.coverage.expect("paper fill provides coverage mask");
            assert!(
                coverage.get_pixel(70, 40),
                "{kind:?} center should be covered"
            );
            assert!(
                !coverage.get_pixel(0, 0),
                "{kind:?} exterior corner (0,0) should stay transparent"
            );
            assert!(
                !coverage.get_pixel(139, 79),
                "{kind:?} exterior corner (139,79) should stay transparent"
            );
        }
    }

    #[test]
    fn tiny_and_narrow_frames_render_without_panicking() {
        for &kind in FrameKind::ALL {
            let style = FrameStyle {
                kind,
                fill: FrameFill::Paper,
                ..Default::default()
            };
            for (w, h) in [(1, 1), (2, 2), (4, 4), (1, 12), (12, 1), (8, 8)] {
                let layer = style.raster(w, h, 180).unwrap();
                assert!(has_ink(&layer.ink), "{kind:?} at {w}x{h} must stay visible");
            }
        }
    }

    #[test]
    fn invalid_frame_parameters_and_unknown_fields_are_rejected() {
        for bad in [
            FrameStyle {
                stroke_width_mm: 0.0,
                ..Default::default()
            },
            FrameStyle {
                stroke_width_mm: f64::NAN,
                ..Default::default()
            },
            FrameStyle {
                corner_size_mm: 0.1,
                ..Default::default()
            },
            FrameStyle {
                corner_size_mm: 100.0,
                ..Default::default()
            },
        ] {
            assert!(bad.validate().is_err());
            assert!(bad.raster(64, 32, 180).is_err());
        }
        assert!(FrameStyle::default().raster(0, 32, 180).is_err());
        assert!(FrameStyle::default().raster(64, 32, 0).is_err());
        assert!(toml::from_str::<FrameStyle>("unknown_field = 1\n").is_err());
    }

    #[test]
    fn frame_style_defaults_round_trip() {
        let style = FrameStyle {
            kind: FrameKind::CornerScrolls,
            fill: FrameFill::Paper,
            stroke_width_mm: 0.4,
            corner_size_mm: 2.5,
        };
        let encoded = toml::to_string(&style).unwrap();
        let decoded: FrameStyle = toml::from_str(&encoded).unwrap();
        assert_eq!(decoded, style);
    }
}
