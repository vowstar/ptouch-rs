// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Native monochrome tables with physical column/row sizing, merged cells,
//! and per-cell rich text, vertical text, and decoration effects.

use resvg::tiny_skia::{LineCap, Paint, PathBuilder, Pixmap, Stroke, StrokeDash, Transform};
use serde::{Deserialize, Serialize};

use crate::{
    RenderError, Result,
    bitmap::LabelBitmap,
    frame::FrameFill,
    layout::VerticalAlign,
    stroke::{PatternKind, StrokePattern},
    styled_text::{self, StyleSpan},
    surface::RasterLayer,
    text::{DEFAULT_LINE_SPACING, TextAlign, TextEffect, TextRenderer, validate_line_spacing},
};

const MAX_TABLE_PIXELS: u64 = 16_777_216;
const MAX_TABLE_DIMENSION: u32 = 1_000_000;
const MAX_GRID_TRACKS: usize = 64;
const MAX_PATTERN_MARKS: f64 = 65_536.0;

fn default_span() -> usize {
    1
}
fn is_one(value: &usize) -> bool {
    *value == 1
}
fn default_align() -> TextAlign {
    TextAlign::Center
}
fn is_false(value: &bool) -> bool {
    !*value
}

/// Content and text formatting of a single table cell (optionally merged).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TableCell {
    pub row: usize,
    pub col: usize,
    #[serde(default = "default_span", skip_serializing_if = "is_one")]
    pub row_span: usize,
    #[serde(default = "default_span", skip_serializing_if = "is_one")]
    pub col_span: usize,
    #[serde(default)]
    pub content: String,
    /// Font size in typographic points; absent auto-fits inside the cell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
    #[serde(default = "default_align")]
    pub align: TextAlign,
    #[serde(default)]
    pub vertical_align: VerticalAlign,
    #[serde(
        default = "crate::text::default_line_spacing",
        skip_serializing_if = "crate::text::is_default_line_spacing"
    )]
    pub line_spacing: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub styles: Vec<StyleSpan>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub vertical: bool,
    #[serde(default, skip_serializing_if = "TextEffect::is_none")]
    pub effect: TextEffect,
}

impl Default for TableCell {
    fn default() -> Self {
        Self {
            row: 0,
            col: 0,
            row_span: 1,
            col_span: 1,
            content: String::new(),
            font_size: None,
            align: TextAlign::Center,
            vertical_align: VerticalAlign::Center,
            line_spacing: DEFAULT_LINE_SPACING,
            styles: Vec::new(),
            vertical: false,
            effect: TextEffect::None,
        }
    }
}

impl TableCell {
    pub fn new(row: usize, col: usize, content: impl Into<String>) -> Self {
        Self {
            row,
            col,
            content: content.into(),
            ..Default::default()
        }
    }
}

/// Grid geometry, border styling, and cell contents for a native table object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TableData {
    pub columns_mm: Vec<f64>,
    pub rows_mm: Vec<f64>,
    pub outer_border_mm: f64,
    pub outer_pattern: StrokePattern,
    pub inner_grid_mm: f64,
    pub inner_pattern: StrokePattern,
    pub cell_padding_mm: f64,
    pub fill: FrameFill,
    pub cells: Vec<TableCell>,
}

impl Default for TableData {
    fn default() -> Self {
        Self {
            columns_mm: vec![14.0, 14.0],
            rows_mm: vec![7.0, 7.0],
            outer_border_mm: 0.35,
            outer_pattern: StrokePattern::default(),
            inner_grid_mm: 0.25,
            inner_pattern: StrokePattern::default(),
            cell_padding_mm: 0.5,
            fill: FrameFill::None,
            cells: vec![
                TableCell::new(0, 0, "A1"),
                TableCell::new(0, 1, "B1"),
                TableCell::new(1, 0, "A2"),
                TableCell::new(1, 1, "B2"),
            ],
        }
    }
}

impl TableData {
    /// Total nominal width in millimeters.
    pub fn total_width_mm(&self) -> f64 {
        self.columns_mm.iter().copied().sum()
    }

    /// Total nominal height in millimeters.
    pub fn total_height_mm(&self) -> f64 {
        self.rows_mm.iter().copied().sum()
    }

    /// Validate track sizes, border widths, spans, and cell text styles.
    pub fn validate(&self) -> Result<()> {
        if self.columns_mm.is_empty() || self.columns_mm.len() > MAX_GRID_TRACKS {
            return Err(RenderError::Layout(
                "table must have between 1 and 64 columns".into(),
            ));
        }
        if self.rows_mm.is_empty() || self.rows_mm.len() > MAX_GRID_TRACKS {
            return Err(RenderError::Layout(
                "table must have between 1 and 64 rows".into(),
            ));
        }
        for &w in &self.columns_mm {
            if !w.is_finite() || !(0.5..=1000.0).contains(&w) {
                return Err(RenderError::Layout(
                    "table column widths must be in 0.5-1000 mm".into(),
                ));
            }
        }
        for &h in &self.rows_mm {
            if !h.is_finite() || !(0.5..=1000.0).contains(&h) {
                return Err(RenderError::Layout(
                    "table row heights must be in 0.5-1000 mm".into(),
                ));
            }
        }
        for (name, value) in [
            ("outer border", self.outer_border_mm),
            ("inner grid", self.inner_grid_mm),
        ] {
            if !value.is_finite() || !(0.0..=20.0).contains(&value) {
                return Err(RenderError::Layout(format!(
                    "table {name} width must be in 0-20 mm"
                )));
            }
        }
        if !self.cell_padding_mm.is_finite() || !(0.0..=50.0).contains(&self.cell_padding_mm) {
            return Err(RenderError::Layout(
                "table cell padding must be in 0-50 mm".into(),
            ));
        }
        self.outer_pattern.validate()?;
        self.inner_pattern.validate()?;

        let rows = self.rows_mm.len();
        let cols = self.columns_mm.len();
        let mut occupied = vec![false; rows * cols];
        for cell in &self.cells {
            if cell.row_span == 0
                || cell.col_span == 0
                || cell.row.saturating_add(cell.row_span) > rows
                || cell.col.saturating_add(cell.col_span) > cols
            {
                return Err(RenderError::Layout(
                    "table cell span exceeds grid bounds".into(),
                ));
            }
            for r in cell.row..cell.row + cell.row_span {
                for c in cell.col..cell.col + cell.col_span {
                    let slot = r * cols + c;
                    if occupied[slot] {
                        return Err(RenderError::Layout("table cells cannot overlap".into()));
                    }
                    occupied[slot] = true;
                }
            }
            if let Some(size) = cell.font_size
                && (!size.is_finite() || !(0.1..=512.0).contains(&size))
            {
                return Err(RenderError::Layout(
                    "table cell font size must be in 0.1-512 pt".into(),
                ));
            }
            validate_line_spacing(cell.line_spacing)?;
            styled_text::validate_spans(&cell.content, &cell.styles)?;
        }
        Ok(())
    }

    /// Find the cell covering `(row, col)`, returning its top-left `(row, col)`.
    pub fn owner_of(&self, row: usize, col: usize) -> Option<(usize, usize)> {
        self.cells.iter().find_map(|cell| {
            let in_row = row >= cell.row && row < cell.row + cell.row_span;
            let in_col = col >= cell.col && col < cell.col + cell.col_span;
            (in_row && in_col).then_some((cell.row, cell.col))
        })
    }

    /// Look up or create the cell anchored at `(row, col)`.
    pub fn cell_mut(&mut self, row: usize, col: usize) -> &mut TableCell {
        let anchor = self.owner_of(row, col).unwrap_or((row, col));
        if let Some(pos) = self
            .cells
            .iter()
            .position(|c| c.row == anchor.0 && c.col == anchor.1)
        {
            return &mut self.cells[pos];
        }
        self.cells.push(TableCell::new(anchor.0, anchor.1, ""));
        self.cells.last_mut().unwrap()
    }

    /// Append a row matching the last row's height.
    pub fn add_row(&mut self) -> bool {
        if self.rows_mm.len() >= MAX_GRID_TRACKS {
            return false;
        }
        let h = self.rows_mm.last().copied().unwrap_or(6.0);
        self.rows_mm.push(h);
        true
    }

    /// Remove the bottom row and clip or drop affected cells.
    pub fn remove_row(&mut self) -> bool {
        if self.rows_mm.len() <= 1 {
            return false;
        }
        self.rows_mm.pop();
        let rows = self.rows_mm.len();
        self.cells.retain_mut(|cell| {
            if cell.row >= rows {
                return false;
            }
            cell.row_span = cell.row_span.min(rows - cell.row);
            true
        });
        true
    }

    /// Append a column matching the last column's width.
    pub fn add_column(&mut self) -> bool {
        if self.columns_mm.len() >= MAX_GRID_TRACKS {
            return false;
        }
        let w = self.columns_mm.last().copied().unwrap_or(12.0);
        self.columns_mm.push(w);
        true
    }

    /// Remove the rightmost column and clip or drop affected cells.
    pub fn remove_column(&mut self) -> bool {
        if self.columns_mm.len() <= 1 {
            return false;
        }
        self.columns_mm.pop();
        let cols = self.columns_mm.len();
        self.cells.retain_mut(|cell| {
            if cell.col >= cols {
                return false;
            }
            cell.col_span = cell.col_span.min(cols - cell.col);
            true
        });
        true
    }

    /// Distribute total column width evenly across all columns.
    pub fn equalize_columns(&mut self) {
        if self.columns_mm.is_empty() {
            return;
        }
        let each = (self.total_width_mm() / self.columns_mm.len() as f64).max(0.5);
        self.columns_mm.fill(each);
    }

    /// Distribute total row height evenly across all rows.
    pub fn equalize_rows(&mut self) {
        if self.rows_mm.is_empty() {
            return;
        }
        let each = (self.total_height_mm() / self.rows_mm.len() as f64).max(0.5);
        self.rows_mm.fill(each);
    }

    /// Merge the cell at `(row, col)` with the adjacent column to its right.
    pub fn merge_right(&mut self, row: usize, col: usize) -> bool {
        let (r0, c0) = self.owner_of(row, col).unwrap_or((row, col));
        let (rspan, cspan) = self
            .cells
            .iter()
            .find(|c| c.row == r0 && c.col == c0)
            .map_or((1, 1), |c| (c.row_span, c.col_span));
        let next_col = c0 + cspan;
        if next_col >= self.columns_mm.len() {
            return false;
        }
        // Reject if any cell in the target strip extends outside [r0..r0+rspan, next_col..next_col+1].
        for cell in &self.cells {
            let overlap_r = cell.row < r0 + rspan && cell.row + cell.row_span > r0;
            let overlap_c = cell.col <= next_col && cell.col + cell.col_span > next_col;
            if overlap_r
                && overlap_c
                && (cell.row < r0
                    || cell.row + cell.row_span > r0 + rspan
                    || cell.col != next_col
                    || cell.col_span != 1)
            {
                return false;
            }
        }
        self.cells
            .retain(|cell| !(cell.row >= r0 && cell.row < r0 + rspan && cell.col == next_col));
        let cell = self.cell_mut(r0, c0);
        cell.col_span = cspan + 1;
        true
    }

    /// Merge the cell at `(row, col)` with the adjacent row below it.
    pub fn merge_down(&mut self, row: usize, col: usize) -> bool {
        let (r0, c0) = self.owner_of(row, col).unwrap_or((row, col));
        let (rspan, cspan) = self
            .cells
            .iter()
            .find(|c| c.row == r0 && c.col == c0)
            .map_or((1, 1), |c| (c.row_span, c.col_span));
        let next_row = r0 + rspan;
        if next_row >= self.rows_mm.len() {
            return false;
        }
        for cell in &self.cells {
            let overlap_r = cell.row <= next_row && cell.row + cell.row_span > next_row;
            let overlap_c = cell.col < c0 + cspan && cell.col + cell.col_span > c0;
            if overlap_r
                && overlap_c
                && (cell.col < c0
                    || cell.col + cell.col_span > c0 + cspan
                    || cell.row != next_row
                    || cell.row_span != 1)
            {
                return false;
            }
        }
        self.cells
            .retain(|cell| !(cell.col >= c0 && cell.col < c0 + cspan && cell.row == next_row));
        let cell = self.cell_mut(r0, c0);
        cell.row_span = rspan + 1;
        true
    }

    /// Reset `row_span` and `col_span` of the owning cell back to 1x1.
    pub fn unmerge(&mut self, row: usize, col: usize) -> bool {
        let Some((r0, c0)) = self.owner_of(row, col) else {
            return false;
        };
        if let Some(cell) = self.cells.iter_mut().find(|c| c.row == r0 && c.col == c0)
            && (cell.row_span > 1 || cell.col_span > 1)
        {
            cell.row_span = 1;
            cell.col_span = 1;
            return true;
        }
        false
    }

    /// Rasterize the table (grid lines + all cell text) into a [`RasterLayer`].
    pub fn raster(
        &self,
        width: u32,
        height: u32,
        dpi: u16,
        font_name: &str,
        renderer: &mut TextRenderer,
    ) -> Result<RasterLayer> {
        self.validate()?;
        if width == 0
            || height == 0
            || dpi == 0
            || width > MAX_TABLE_DIMENSION
            || height > MAX_TABLE_DIMENSION
            || u64::from(width) * u64::from(height) > MAX_TABLE_PIXELS
        {
            return Err(RenderError::Layout(
                "table dimensions exceed the raster limit or DPI is zero".into(),
            ));
        }

        let ppm = f64::from(dpi) / 25.4;
        let col_edges = track_edges(&self.columns_mm, width);
        let row_edges = track_edges(&self.rows_mm, height);

        let mut pixmap = Pixmap::new(width, height)
            .ok_or_else(|| RenderError::Layout("cannot allocate table raster".into()))?;
        let paint = Paint {
            anti_alias: false,
            ..Paint::default()
        };

        let rows = self.rows_mm.len();
        let cols = self.columns_mm.len();

        // Draw internal grid segments, omitting boundaries strictly inside merged cells.
        if self.inner_grid_mm > 0.0 {
            let inner_w = (self.inner_grid_mm * ppm)
                .max(1.0)
                .min(f64::from(width.min(height)) / 4.0) as f32;
            let inner_stroke = build_stroke(&self.inner_pattern, inner_w, ppm, width, height)?;
            let mut builder = PathBuilder::new();
            // Internal vertical segments between column c-1 and c, per row r.
            for (c, &edge_x) in col_edges.iter().enumerate().take(cols).skip(1) {
                let x = edge_x as f32;
                for r in 0..rows {
                    if !self.vertical_edge_merged(r, c) {
                        builder.move_to(x, row_edges[r] as f32);
                        builder.line_to(x, row_edges[r + 1] as f32);
                    }
                }
            }
            // Internal horizontal segments between row r-1 and r, per column c.
            for (r, &edge_y) in row_edges.iter().enumerate().take(rows).skip(1) {
                let y = edge_y as f32;
                for c in 0..cols {
                    if !self.horizontal_edge_merged(r, c) {
                        builder.move_to(col_edges[c] as f32, y);
                        builder.line_to(col_edges[c + 1] as f32, y);
                    }
                }
            }
            if let Some(path) = builder.finish() {
                pixmap.stroke_path(&path, &paint, &inner_stroke, Transform::identity(), None);
            }
        }

        // Draw outer border on top.
        if self.outer_border_mm > 0.0 {
            let outer_w = (self.outer_border_mm * ppm)
                .max(1.0)
                .min(f64::from(width.min(height)) / 3.0) as f32;
            let outer_stroke = build_stroke(&self.outer_pattern, outer_w, ppm, width, height)?;
            let half = outer_w / 2.0;
            if let Some(rect) = resvg::tiny_skia::Rect::from_xywh(
                half,
                half,
                (width as f32 - outer_w).max(0.5),
                (height as f32 - outer_w).max(0.5),
            ) {
                let path = PathBuilder::from_rect(rect);
                pixmap.stroke_path(&path, &paint, &outer_stroke, Transform::identity(), None);
            }
        }

        let mut ink = alpha_bitmap(&pixmap);
        let mut coverage = match self.fill {
            FrameFill::None => None,
            FrameFill::Paper => {
                let mut mask = LabelBitmap::new(width, height);
                for y in 0..height {
                    for x in 0..width {
                        mask.set_pixel(x, y, true);
                    }
                }
                Some(mask)
            }
        };

        let pad_px = (self.cell_padding_mm * ppm).round() as u32;
        let outer_inset = if self.outer_border_mm > 0.0 {
            (self.outer_border_mm * ppm).ceil() as u32
        } else {
            0
        };
        let inner_inset = if self.inner_grid_mm > 0.0 {
            ((self.inner_grid_mm * ppm) / 2.0).ceil() as u32
        } else {
            0
        };

        for cell in &self.cells {
            if cell.content.trim().is_empty() {
                continue;
            }
            let x0 = col_edges[cell.col];
            let x1 = col_edges[cell.col + cell.col_span];
            let y0 = row_edges[cell.row];
            let y1 = row_edges[cell.row + cell.row_span];

            let left_in = if cell.col == 0 {
                outer_inset
            } else {
                inner_inset
            } + pad_px;
            let right_in = if cell.col + cell.col_span == cols {
                outer_inset
            } else {
                inner_inset
            } + pad_px;
            let top_in = if cell.row == 0 {
                outer_inset
            } else {
                inner_inset
            } + pad_px;
            let bottom_in = if cell.row + cell.row_span == rows {
                outer_inset
            } else {
                inner_inset
            } + pad_px;

            let inner_x = x0.saturating_add(left_in);
            let inner_y = y0.saturating_add(top_in);
            let inner_w = x1.saturating_sub(x0).saturating_sub(left_in + right_in);
            let inner_h = y1.saturating_sub(y0).saturating_sub(top_in + bottom_in);
            if inner_w == 0 || inner_h == 0 {
                continue;
            }

            let rendered = render_cell_text(cell, inner_w, inner_h, dpi, font_name, renderer)?;
            let dx = match cell.align {
                TextAlign::Left => 0i64,
                TextAlign::Center => (i64::from(inner_w) - i64::from(rendered.ink.width())) / 2,
                TextAlign::Right => i64::from(inner_w) - i64::from(rendered.ink.width()),
            };
            let dy = match cell.vertical_align {
                VerticalAlign::Top => 0i64,
                VerticalAlign::Center => {
                    (i64::from(inner_h) - i64::from(rendered.ink.height())) / 2
                }
                VerticalAlign::Bottom => i64::from(inner_h) - i64::from(rendered.ink.height()),
            };

            blit_clipped(
                &mut ink,
                &rendered.ink,
                rendered.coverage.as_ref(),
                inner_x,
                inner_y,
                inner_w,
                inner_h,
                dx,
                dy,
                &mut coverage,
            );
        }

        Ok(RasterLayer { ink, coverage })
    }

    fn vertical_edge_merged(&self, row: usize, col_boundary: usize) -> bool {
        self.cells.iter().any(|cell| {
            row >= cell.row
                && row < cell.row + cell.row_span
                && col_boundary > cell.col
                && col_boundary < cell.col + cell.col_span
        })
    }

    fn horizontal_edge_merged(&self, row_boundary: usize, col: usize) -> bool {
        self.cells.iter().any(|cell| {
            col >= cell.col
                && col < cell.col + cell.col_span
                && row_boundary > cell.row
                && row_boundary < cell.row + cell.row_span
        })
    }
}

fn track_edges(tracks: &[f64], total_px: u32) -> Vec<u32> {
    let total_mm: f64 = tracks.iter().copied().sum();
    let mut edges = Vec::with_capacity(tracks.len() + 1);
    edges.push(0);
    let mut acc = 0.0;
    for (idx, &size) in tracks.iter().enumerate() {
        acc += size;
        if idx + 1 == tracks.len() {
            edges.push(total_px);
        } else {
            let pos = ((acc / total_mm) * f64::from(total_px))
                .round()
                .clamp(0.0, f64::from(total_px)) as u32;
            edges.push(pos);
        }
    }
    edges
}

fn build_stroke(
    pattern: &StrokePattern,
    thickness: f32,
    ppm: f64,
    width: u32,
    height: u32,
) -> Result<Stroke> {
    let mut stroke = Stroke {
        width: thickness,
        ..Stroke::default()
    };
    let pixels = |mm: f64| (mm * ppm).max(1.0) as f32;
    let intervals = match pattern.kind {
        PatternKind::Solid => return Ok(stroke),
        PatternKind::Dashed => vec![pixels(pattern.dash_mm), pixels(pattern.gap_mm)],
        PatternKind::Dotted => {
            stroke.line_cap = LineCap::Round;
            vec![0.001, thickness + pixels(pattern.gap_mm)]
        }
    };
    let period = f64::from(intervals[0] + intervals[1]);
    if 2.0 * (f64::from(width) + f64::from(height)) / period > MAX_PATTERN_MARKS {
        return Err(RenderError::Layout(
            "table stroke pattern has too many marks".into(),
        ));
    }
    stroke.dash = Some(
        StrokeDash::new(intervals, 0.0)
            .ok_or_else(|| RenderError::Layout("invalid table stroke pattern".into()))?,
    );
    Ok(stroke)
}

fn render_cell_text(
    cell: &TableCell,
    cell_w: u32,
    cell_h: u32,
    dpi: u16,
    font_name: &str,
    renderer: &mut TextRenderer,
) -> Result<RasterLayer> {
    let normalized: Vec<StyleSpan> = if cell.font_size.is_none() && !cell.styles.is_empty() {
        styled_text::style_regions(&cell.content, &cell.styles)
            .into_iter()
            .map(|(range, mut style)| {
                style.font_size = Some(style.font_size.unwrap_or(12.0));
                StyleSpan {
                    start: range.start,
                    end: range.end,
                    style,
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    let base_size_pt = if normalized.is_empty() {
        cell.font_size.unwrap_or(12.0)
    } else {
        normalized
            .iter()
            .filter_map(|s| s.style.font_size)
            .fold(0.1_f32, f32::max)
    };
    let render_styles = if normalized.is_empty() {
        &cell.styles
    } else {
        &normalized
    };
    let mut render = |size: f32| {
        renderer.render_unbounded_styled_with_options(
            &cell.content,
            font_name,
            size,
            cell.align,
            cell.line_spacing,
            render_styles,
            base_size_pt,
            cell.vertical,
            cell.effect,
        )
    };
    if let Some(size_pt) = cell.font_size {
        let px = size_pt * f32::from(dpi) / 72.0;
        if cell.vertical_align == VerticalAlign::Center
            && !cell.vertical
            && cell.effect.is_none()
            && !cell.content.contains('\n')
            && !cell.content.contains('\r')
        {
            return renderer
                .render_with_line_box(
                    &cell.content,
                    font_name,
                    px,
                    cell.align,
                    cell.line_spacing,
                    render_styles,
                    base_size_pt,
                    Some(cell_h),
                )
                .map(RasterLayer::from_ink);
        }
        return render(px);
    }
    let mut low = 1.0_f32;
    let mut high = (cell_w.max(cell_h) as f32 * 2.0).min(2048.0);
    let mut best = render(low)?;
    for _ in 0..11 {
        let mid = (low + high) / 2.0;
        match render(mid) {
            Ok(candidate)
                if candidate.ink.width() <= cell_w && candidate.ink.height() <= cell_h =>
            {
                low = mid;
                best = candidate;
            }
            Ok(_) | Err(RenderError::DimensionMismatch(_)) => high = mid,
            Err(error) => return Err(error),
        }
    }
    Ok(best)
}

#[allow(clippy::too_many_arguments)]
fn blit_clipped(
    dst_ink: &mut LabelBitmap,
    src_ink: &LabelBitmap,
    src_cov: Option<&LabelBitmap>,
    clip_x: u32,
    clip_y: u32,
    clip_w: u32,
    clip_h: u32,
    dx: i64,
    dy: i64,
    dst_cov: &mut Option<LabelBitmap>,
) {
    if src_cov.is_some() && dst_cov.is_none() {
        *dst_cov = Some(LabelBitmap::new(dst_ink.width(), dst_ink.height()));
    }
    for sy in 0..src_ink.height() {
        let ly = dy + i64::from(sy);
        if ly < 0 || ly >= i64::from(clip_h) {
            continue;
        }
        let ty = clip_y + ly as u32;
        if ty >= dst_ink.height() {
            continue;
        }
        for sx in 0..src_ink.width() {
            let lx = dx + i64::from(sx);
            if lx < 0 || lx >= i64::from(clip_w) {
                continue;
            }
            let tx = clip_x + lx as u32;
            if tx >= dst_ink.width() {
                continue;
            }
            if let Some(mask) = src_cov
                && mask.get_pixel(sx, sy)
            {
                dst_ink.set_pixel(tx, ty, src_ink.get_pixel(sx, sy));
                if let Some(out_cov) = dst_cov.as_mut() {
                    out_cov.set_pixel(tx, ty, true);
                }
            } else if src_ink.get_pixel(sx, sy) {
                dst_ink.set_pixel(tx, ty, true);
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_renders_grid_cells_and_suppresses_merged_internal_dividers() {
        let mut renderer = TextRenderer::with_test_font();
        let mut table = TableData {
            cells: vec![
                TableCell::new(0, 0, "口"),
                TableCell::new(0, 1, "口"),
                TableCell::new(1, 0, "口"),
                TableCell::new(1, 1, "口"),
            ],
            ..Default::default()
        };
        let unmerged = table.raster(160, 80, 180, "", &mut renderer).unwrap();
        // Middle vertical divider between column 0 and column 1 exists in row 0.
        assert!(
            (4..36).any(|y| unmerged.ink.get_pixel(80, y)),
            "unmerged table should draw vertical divider in row 0"
        );

        assert!(table.merge_right(0, 0));
        table.cells[0].content.clear();
        let merged = table.raster(160, 80, 180, "", &mut renderer).unwrap();
        assert!(
            !(6..34).any(|y| merged.ink.get_pixel(80, y)),
            "merged top row must omit its interior vertical divider"
        );
        assert!(
            (44..74).any(|y| merged.ink.get_pixel(80, y)),
            "unmerged bottom row must retain its vertical divider"
        );
    }

    #[test]
    fn table_validation_rejects_overlap_and_bad_bounds() {
        let bad = TableData {
            cells: vec![
                TableCell {
                    row: 0,
                    col: 0,
                    col_span: 2,
                    ..Default::default()
                },
                TableCell::new(0, 1, "overlap"),
            ],
            ..Default::default()
        };
        assert!(bad.validate().is_err());

        let mut empty_cols = TableData::default();
        empty_cols.columns_mm.clear();
        assert!(empty_cols.validate().is_err());

        assert!(toml::from_str::<TableData>("unknown = 1\n").is_err());
    }

    #[test]
    fn table_edits_rows_columns_merge_and_round_trips() {
        let mut table = TableData::default();
        assert!(table.add_row());
        assert!(table.add_column());
        assert_eq!(table.rows_mm.len(), 3);
        assert_eq!(table.columns_mm.len(), 3);
        assert!(table.merge_down(0, 0));
        assert_eq!(table.owner_of(1, 0), Some((0, 0)));
        assert!(table.unmerge(1, 0));
        assert!(table.remove_row());
        assert!(table.remove_column());
        table.equalize_columns();
        table.equalize_rows();
        table.validate().unwrap();

        let encoded = toml::to_string(&table).unwrap();
        let decoded: TableData = toml::from_str(&encoded).unwrap();
        assert_eq!(decoded, table);
    }
}

#[cfg(test)]
mod baseline_regression {
    use super::*;

    #[test]
    fn descender_does_not_move_shared_prefix() {
        let mut renderer = TextRenderer::new();
        for dpi in [180, 360] {
            let mut sample = |text: &str| {
                let mut cell = TableCell::new(0, 0, text);
                cell.font_size = Some(7.0);
                cell.vertical_align = VerticalAlign::Center;
                cell.styles.push(StyleSpan {
                    start: 0,
                    end: text.chars().count(),
                    style: styled_text::TextStyle {
                        bold: true,
                        ..Default::default()
                    },
                });
                let image = render_cell_text(&cell, 252, 140, dpi, "DejaVuSans", &mut renderer)
                    .unwrap()
                    .ink;
                let rows: Vec<_> = (0..image.height())
                    .filter(|&y| (0..5).any(|x| image.get_pixel(x, y)))
                    .collect();
                assert!(!rows.is_empty());
                // Compare final cell coordinates, including any symmetric overhang.
                let dy = (140 - image.height()) / 2;
                rows.into_iter().map(|y| y + dy).collect::<Vec<_>>()
            };
            assert_eq!(sample("HHH"), sample("HHp"));
            assert_eq!(sample("HBackofen"), sample("HSpülmaschine"));
            assert_eq!(sample("HBackofen"), sample("HMikrowelle"));
        }
    }

    #[test]
    fn short_centered_cell_keeps_accent_and_descender_ink() {
        let mut renderer = TextRenderer::new();
        let mut cell = TableCell::new(0, 0, "Ép");
        cell.font_size = Some(7.0);
        for dpi in [180, 360] {
            cell.vertical_align = VerticalAlign::Top;
            let tight = render_cell_text(&cell, 252, 1, dpi, "DejaVuSans", &mut renderer)
                .unwrap()
                .ink;
            cell.vertical_align = VerticalAlign::Center;
            let centered = render_cell_text(&cell, 252, 1, dpi, "DejaVuSans", &mut renderer)
                .unwrap()
                .ink;
            assert!(tight.height() > 1);
            assert_eq!(centered, tight);
        }
    }
}
