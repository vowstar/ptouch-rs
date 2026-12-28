// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Image loading and conversion to 1-bit bitmap.
//!
//! Loads images in any format supported by the `image` crate (PNG, JPEG,
//! GIF, BMP, TIFF, WebP, etc.) plus SVG via `resvg`. Optionally scales to
//! a target height and produces a [`LabelBitmap`] using either threshold
//! binarization (Otsu's method) or Floyd-Steinberg dithering.

use std::io::Read;
use std::path::Path;

use image::imageops::FilterType;
use image::{DynamicImage, GrayImage};
use serde::{Deserialize, Serialize};

use crate::Result;
use crate::bitmap::LabelBitmap;

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// Binarization / shading algorithm selection for converting images to 1-bit thermal ink.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BinarizeMode {
    /// Automatically choose between threshold and dithering based on
    /// histogram analysis.
    #[default]
    Auto,
    /// Fixed or Otsu blackpoint threshold — best for logos, text, line art, barcodes.
    Threshold,
    /// Floyd-Steinberg error-diffusion dithering — smooth photos and gradients.
    Dither,
    /// Atkinson error-diffusion dithering — high-contrast crisp thermal-printer look.
    Atkinson,
    /// 45° clustered-dot halftone screen — classic newspaper/print dot shading.
    Halftone,
    /// 4×4 Bayer ordered dither — crisp geometric crosshatch shading.
    Bayer,
    /// Hybrid dual-zone mode: locks dark high-contrast regions (outlines/stripes)
    /// to solid black and light regions to pure white, while shading midtones
    /// with a separately chosen dithering or halftone algorithm.
    Hybrid,
}

impl BinarizeMode {
    pub const ALL: &'static [Self] = &[
        Self::Auto,
        Self::Threshold,
        Self::Dither,
        Self::Atkinson,
        Self::Halftone,
        Self::Bayer,
        Self::Hybrid,
    ];

    pub fn is_default(&self) -> bool {
        *self == Self::Auto
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Threshold => "Threshold (Clip)",
            Self::Dither => "Floyd-Steinberg",
            Self::Atkinson => "Atkinson Dither",
            Self::Halftone => "Halftone Dots",
            Self::Bayer => "Bayer 4×4",
            Self::Hybrid => "Hybrid (Clip + Shade)",
        }
    }
}

/// Secondary shading algorithm used for midtone interior regions in
/// [`BinarizeMode::Hybrid`] mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MidtoneShadeMode {
    Dither,
    #[default]
    Atkinson,
    Halftone,
    Bayer,
}

impl MidtoneShadeMode {
    pub const ALL: &'static [Self] = &[Self::Dither, Self::Atkinson, Self::Halftone, Self::Bayer];

    pub fn is_default(&self) -> bool {
        *self == Self::Atkinson
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dither => "Floyd-Steinberg",
            Self::Atkinson => "Atkinson Dither",
            Self::Halftone => "Halftone Dots",
            Self::Bayer => "Bayer 4×4",
        }
    }
}

pub const DEFAULT_HALFTONE_CELL: u8 = 4;
pub const DEFAULT_BLACK_CLIP: u8 = 75;
pub const DEFAULT_WHITE_CLIP: u8 = 230;

pub(crate) fn default_halftone_cell() -> u8 {
    DEFAULT_HALFTONE_CELL
}

pub(crate) fn is_default_halftone_cell(v: &u8) -> bool {
    *v == DEFAULT_HALFTONE_CELL
}

fn default_black_clip() -> u8 {
    DEFAULT_BLACK_CLIP
}

fn is_default_black_clip(v: &u8) -> bool {
    *v == DEFAULT_BLACK_CLIP
}

fn default_white_clip() -> u8 {
    DEFAULT_WHITE_CLIP
}

fn is_default_white_clip(v: &u8) -> bool {
    *v == DEFAULT_WHITE_CLIP
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn default_true() -> bool {
    true
}

fn is_true(v: &bool) -> bool {
    *v
}

/// Persistent per-image binarization / shading settings stored on `ObjectContent::Image`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageToneOptions {
    #[serde(default, skip_serializing_if = "BinarizeMode::is_default")]
    pub binarize: BinarizeMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<u8>,
    #[serde(
        default = "default_halftone_cell",
        skip_serializing_if = "is_default_halftone_cell"
    )]
    pub halftone_cell: u8,
    #[serde(default, skip_serializing_if = "is_false")]
    pub invert: bool,
    /// Detect solid white or black backgrounds (and pure white/black regions)
    /// and leave them completely unshaded in dithering/halftone modes.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub clean_background: bool,
    /// Secondary dithering/halftone algorithm for midtones in `Hybrid` mode.
    #[serde(default, skip_serializing_if = "MidtoneShadeMode::is_default")]
    pub midtone_shade: MidtoneShadeMode,
    /// Luma values `<= black_clip` lock to solid black ink in `Hybrid` mode.
    #[serde(
        default = "default_black_clip",
        skip_serializing_if = "is_default_black_clip"
    )]
    pub black_clip: u8,
    /// Luma values `>= white_clip` lock to pure white paper in `Hybrid` mode.
    #[serde(
        default = "default_white_clip",
        skip_serializing_if = "is_default_white_clip"
    )]
    pub white_clip: u8,
}

impl Default for ImageToneOptions {
    fn default() -> Self {
        Self {
            binarize: BinarizeMode::Auto,
            threshold: None,
            halftone_cell: DEFAULT_HALFTONE_CELL,
            invert: false,
            clean_background: true,
            midtone_shade: MidtoneShadeMode::default(),
            black_clip: DEFAULT_BLACK_CLIP,
            white_clip: DEFAULT_WHITE_CLIP,
        }
    }
}

impl ImageToneOptions {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn to_load_options(self, target_height: Option<u32>) -> ImageLoadOptions {
        ImageLoadOptions {
            binarize: self.binarize,
            threshold: self.threshold,
            halftone_cell: self.halftone_cell,
            invert: self.invert,
            clean_background: self.clean_background && !self.is_default(),
            midtone_shade: self.midtone_shade,
            black_clip: self.black_clip,
            white_clip: self.white_clip,
            target_height,
            auto_invert: self.is_default(),
        }
    }
}

/// Options controlling how an image is loaded and converted to bitmap.
#[derive(Debug, Clone)]
pub struct ImageLoadOptions {
    /// Binarization / shading algorithm to use.
    pub binarize: BinarizeMode,
    /// Optional explicit blackpoint / clip threshold (`0..=255`).
    /// In `Threshold` mode this directly sets the cutoff (overriding Otsu).
    /// In dither / halftone / hybrid modes this shifts tonal exposure (`128` = neutral).
    pub threshold: Option<u8>,
    /// Dot cell size in pixels (`3..=10`) when using `Halftone`.
    pub halftone_cell: u8,
    /// Explicit black/white inversion toggle.
    pub invert: bool,
    /// Detect white or black backgrounds and keep them unshaded.
    pub clean_background: bool,
    /// Midtone shading mode used when `binarize == BinarizeMode::Hybrid`.
    pub midtone_shade: MidtoneShadeMode,
    /// Solid-black cutoff (`0..=255`) when `binarize == BinarizeMode::Hybrid`.
    pub black_clip: u8,
    /// Pure-white cutoff (`0..=255`) when `binarize == BinarizeMode::Hybrid`.
    pub white_clip: u8,
    /// If set, scale the image so its height matches this value (maintaining
    /// aspect ratio). Scaling is done in grayscale before binarization.
    pub target_height: Option<u32>,
    /// Auto-invert images with dark backgrounds so the minority colour
    /// becomes the foreground. Defaults to true when using pure `Auto` with no
    /// manual threshold/invert override.
    pub auto_invert: bool,
}

impl Default for ImageLoadOptions {
    fn default() -> Self {
        Self {
            binarize: BinarizeMode::default(),
            threshold: None,
            halftone_cell: DEFAULT_HALFTONE_CELL,
            invert: false,
            clean_background: false,
            midtone_shade: MidtoneShadeMode::default(),
            black_clip: DEFAULT_BLACK_CLIP,
            white_clip: DEFAULT_WHITE_CLIP,
            target_height: None,
            auto_invert: true,
        }
    }
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Load an image from a file path and convert to a 1-bit [`LabelBitmap`].
///
/// SVG files are detected by extension and rendered via `resvg`. All other
/// formats are auto-detected from magic bytes via the `image` crate (PNG,
/// JPEG, GIF, BMP, TIFF, WebP, ICO, PNM, TGA, QOI, HDR, OpenEXR, etc.).
pub fn load_image(path: &Path, options: &ImageLoadOptions) -> Result<LabelBitmap> {
    let is_svg = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg") || ext.eq_ignore_ascii_case("svgz"));

    let img = if is_svg {
        load_svg_file(path, options.target_height)?
    } else {
        image::ImageReader::open(path)?
            .with_guessed_format()?
            .decode()?
    };
    Ok(convert_to_bitmap(img, options))
}

/// Load an image from a reader and convert to a 1-bit [`LabelBitmap`].
///
/// The reader contents are buffered for format detection. Raster magic is
/// checked first; XML and gzip data are parsed as SVG/SVGZ without requiring
/// the original path, so embedded layout images remain self-contained.
pub fn load_image_from_reader<R: Read>(
    mut reader: R,
    options: &ImageLoadOptions,
) -> Result<LabelBitmap> {
    let mut buf = Vec::new();
    reader.read_to_end(&mut buf)?;
    let img = if let Ok(format) = image::guess_format(&buf) {
        // A recognized but corrupt raster must retain its decoder error; do
        // not hide that error by retrying it as a different image format.
        image::ImageReader::with_format(std::io::Cursor::new(&buf), format).decode()?
    } else if buf.starts_with(&[0x1f, 0x8b])
        || buf
            .strip_prefix(&[0xef, 0xbb, 0xbf])
            .unwrap_or(&buf)
            .trim_ascii_start()
            .starts_with(b"<")
    {
        // Let the XML parser validate the root element, declarations and
        // comments; searching for an <svg substring could misclassify data.
        render_svg_data(&buf, options.target_height)?
    } else {
        image::ImageReader::new(std::io::Cursor::new(&buf))
            .with_guessed_format()?
            .decode()?
    };
    Ok(convert_to_bitmap(img, options))
}

/// Load an image with its source transparency preserved as binary coverage.
///
/// Alpha values below 128 are transparent; opaque white covers earlier ink.
/// Unlike the legacy bitmap loader, this opt-in path never auto-inverts dark
/// images. It uses the requested binarization while excluding hidden RGB from
/// the grayscale image, so transparent black cannot change the visible icon.
pub fn load_layer_from_reader<R: Read>(
    reader: R,
    options: &ImageLoadOptions,
) -> Result<crate::surface::RasterLayer> {
    const MAX_INPUT_BYTES: u64 = 64 * 1024 * 1024;
    let mut bytes = Vec::new();
    reader.take(MAX_INPUT_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_INPUT_BYTES {
        return Err(crate::RenderError::DimensionMismatch(
            "image source is too large".into(),
        ));
    }
    let image = if let Ok(format) = image::guess_format(&bytes) {
        // Keep recognized raster errors, as in the legacy dispatch.
        decode_layer_raster(&bytes, Some(format))?
    } else if bytes.starts_with(&[0x1f, 0x8b]) {
        let svg = decompress_layer_svgz(&bytes, MAX_INPUT_BYTES)?;
        render_svg_data_with_alpha(&svg, options.target_height, true)?
    } else if bytes
        .strip_prefix(&[0xef, 0xbb, 0xbf])
        .unwrap_or(&bytes)
        .trim_ascii_start()
        .starts_with(b"<")
    {
        render_svg_data_with_alpha(&bytes, options.target_height, true)?
    } else {
        decode_layer_raster(&bytes, None)?
    };
    convert_to_layer(image, options)
}

fn decompress_layer_svgz(bytes: &[u8], max_bytes: u64) -> Result<Vec<u8>> {
    let mut decoded = Vec::new();
    flate2::read::GzDecoder::new(bytes)
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut decoded)
        .map_err(|error| crate::RenderError::Text(format!("SVG parse error: {error}")))?;
    if decoded.len() as u64 > max_bytes {
        return Err(crate::RenderError::DimensionMismatch(
            "SVGZ source expands beyond the image source limit".into(),
        ));
    }
    Ok(decoded)
}

fn check_layer_size(width: u32, height: u32) -> Result<()> {
    if width == 0
        || height == 0
        || width > 1_000_000
        || height > 1_000_000
        || u64::from(width) * u64::from(height) > 16_777_216
    {
        return Err(crate::RenderError::DimensionMismatch(
            "image raster is too large".into(),
        ));
    }
    Ok(())
}

fn decode_layer_raster(bytes: &[u8], format: Option<image::ImageFormat>) -> Result<DynamicImage> {
    use image::ImageDecoder;

    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes));
    if let Some(format) = format {
        reader.set_format(format);
    } else {
        reader = reader.with_guessed_format()?;
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1_000_000);
    limits.max_image_height = Some(1_000_000);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    // Reject oversized rasters before allocating their decoded pixel buffer.
    check_layer_size(width, height)?;
    if decoder.total_bytes() > 128 * 1024 * 1024 {
        return Err(crate::RenderError::DimensionMismatch(
            "decoded image is too large".into(),
        ));
    }
    Ok(DynamicImage::from_decoder(decoder)?)
}

/// Load a PNG image from a file path (backward-compatible wrapper).
pub fn load_png(path: &Path) -> Result<LabelBitmap> {
    load_image(path, &ImageLoadOptions::default())
}

/// Load a PNG image from a reader (backward-compatible wrapper).
pub fn load_png_from_reader<R: Read>(reader: R) -> Result<LabelBitmap> {
    load_image_from_reader(reader, &ImageLoadOptions::default())
}

// ---------------------------------------------------------------------------
// SVG rendering
// ---------------------------------------------------------------------------

/// Render an SVG file to a `DynamicImage`.
///
/// If `target_height` is set, the SVG is scaled so its height matches that
/// value. Otherwise it is rendered at 180 DPI (matching Brother P-Touch
/// printer resolution).
fn load_svg_file(path: &Path, target_height: Option<u32>) -> Result<DynamicImage> {
    let svg_data = std::fs::read(path)?;
    render_svg_data(&svg_data, target_height)
}

/// Render SVG data bytes to a `DynamicImage`.
fn render_svg_data(data: &[u8], target_height: Option<u32>) -> Result<DynamicImage> {
    render_svg_data_with_alpha(data, target_height, false)
}

fn render_svg_data_with_alpha(
    data: &[u8],
    target_height: Option<u32>,
    preserve_alpha: bool,
) -> Result<DynamicImage> {
    let mut options = resvg::usvg::Options {
        dpi: 180.0,
        ..Default::default()
    };
    std::sync::Arc::make_mut(&mut options.fontdb).load_system_fonts();
    rasterize_svg(data, target_height, preserve_alpha, &options)
}

/// The catalog contains only vector paths. Avoid a system font scan per thumbnail.
pub fn icon_thumbnail(icon: &crate::icons::VectorIcon) -> Result<LabelBitmap> {
    let image = rasterize_svg(
        icon.to_svg().as_bytes(),
        Some(48),
        false,
        &Default::default(),
    )?;
    Ok(convert_to_bitmap(image, &Default::default()))
}

fn rasterize_svg(
    data: &[u8],
    target_height: Option<u32>,
    preserve_alpha: bool,
    opt: &resvg::usvg::Options<'_>,
) -> Result<DynamicImage> {
    use resvg::{tiny_skia, usvg};

    let tree = if preserve_alpha {
        // The alpha entry point already expanded SVGZ within its byte budget.
        // Parsing text directly prevents nested gzip from bypassing that cap.
        let text = std::str::from_utf8(data)
            .map_err(|error| crate::RenderError::Text(format!("SVG parse error: {error}")))?;
        usvg::Tree::from_str(text, opt)
    } else {
        usvg::Tree::from_data(data, opt)
    }
    .map_err(|e| crate::RenderError::Text(format!("SVG parse error: {}", e)))?;

    let svg_size = tree.size();
    // Preserve fractional SVG viewports when calculating the scale. Truncating
    // first can turn a valid subpixel viewport into an empty bitmap.
    let scale = target_height
        .filter(|height| *height > 0)
        .map_or(1.0, |height| {
            f64::from(height) / f64::from(svg_size.height())
        });
    let width = (f64::from(svg_size.width()) * scale).round().max(1.0);
    let height = (f64::from(svg_size.height()) * scale).round().max(1.0);
    // The RGBA pixmap uses four bytes per pixel, before grayscale conversion
    // and dithering buffers. Reject excessive output before allocating it.
    if !scale.is_finite()
        || scale > f64::from(f32::MAX)
        || !width.is_finite()
        || !height.is_finite()
        || width > 1_000_000.0
        || height > 1_000_000.0
        || width * height > 16_777_216.0
    {
        return Err(crate::RenderError::DimensionMismatch(
            "SVG raster is too large".into(),
        ));
    }
    let (w, h) = (width as u32, height as u32);
    let pixmap = tiny_skia::Pixmap::new(w, h).ok_or_else(|| {
        crate::RenderError::Text(format!("Failed to create {}x{} pixmap for SVG", w, h))
    })?;

    // The old path keeps its exact white-matte behavior. Alpha mode starts on
    // the pixmap's transparent background and preserves its source coverage.
    let mut pixmap = pixmap;
    if !preserve_alpha {
        pixmap.fill(tiny_skia::Color::WHITE);
    }

    let transform = tiny_skia::Transform::from_scale(scale as f32, scale as f32);
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    let pixels = if preserve_alpha {
        // tiny-skia stores premultiplied RGBA, unlike DynamicImage. Without
        // demultiplication a partly transparent white stroke becomes dark.
        pixmap.take_demultiplied()
    } else {
        pixmap.take()
    };
    let rgba = image::RgbaImage::from_raw(w, h, pixels).ok_or_else(|| {
        crate::RenderError::Text("Failed to convert SVG pixmap to image".to_string())
    })?;

    Ok(DynamicImage::ImageRgba8(rgba))
}

// ---------------------------------------------------------------------------
// Conversion pipeline
// ---------------------------------------------------------------------------

fn convert_to_layer(
    img: DynamicImage,
    options: &ImageLoadOptions,
) -> Result<crate::surface::RasterLayer> {
    check_layer_size(img.width(), img.height())?;
    let pixels = img.into_luma_alpha8();
    let (src_w, src_h) = pixels.dimensions();
    let (gray, coverage) = if let Some(target_height) = options.target_height
        && target_height > 0
        && target_height != src_h
    {
        let width = (f64::from(src_w) * f64::from(target_height) / f64::from(src_h))
            .round()
            .max(1.0);
        if width > f64::from(u32::MAX) {
            return Err(crate::RenderError::DimensionMismatch(
                "image raster is too large".into(),
            ));
        }
        let target_w = width as u32;
        check_layer_size(target_w, target_height)?;
        // Premultiply visible luma onto white so smooth Triangle resampling never
        // bleeds hidden transparent-black RGB into visible edges, while alpha stays crisp.
        let mut matte = GrayImage::new(src_w, src_h);
        for (x, y, p) in pixels.enumerate_pixels() {
            let a = f32::from(p.0[1]) / 255.0;
            let l = f32::from(p.0[0]) * a + 255.0 * (1.0 - a);
            matte.put_pixel(x, y, image::Luma([l.round().clamp(0.0, 255.0) as u8]));
        }
        let resized_gray =
            image::imageops::resize(&matte, target_w, target_height, FilterType::Triangle);
        let resized_la =
            image::imageops::resize(&pixels, target_w, target_height, FilterType::Nearest);
        let mut cov = LabelBitmap::new(target_w, target_height);
        for (x, y, p) in resized_la.enumerate_pixels() {
            if p.0[1] >= 128 {
                cov.set_pixel(x, y, true);
            }
        }
        (resized_gray, cov)
    } else {
        let mut gray = GrayImage::new(src_w, src_h);
        let mut cov = LabelBitmap::new(src_w, src_h);
        for (x, y, pixel) in pixels.enumerate_pixels() {
            let visible = pixel.0[1] >= 128;
            gray.put_pixel(x, y, image::Luma([if visible { pixel.0[0] } else { 255 }]));
            if visible {
                cov.set_pixel(x, y, true);
            }
        }
        (gray, cov)
    };
    let (width, height) = gray.dimensions();
    let mode = match options.binarize {
        BinarizeMode::Auto => detect_binarize_mode(&gray),
        other => other,
    };
    let mut ink = binarize_gray(
        &gray,
        mode,
        options.threshold,
        options.halftone_cell,
        options.invert,
        options.clean_background,
        options.midtone_shade,
        options.black_clip,
        options.white_clip,
    );
    for y in 0..height {
        for x in 0..width {
            if !coverage.get_pixel(x, y) {
                ink.set_pixel(x, y, false);
            }
        }
    }
    Ok(crate::surface::RasterLayer {
        ink,
        coverage: Some(coverage),
    })
}

/// Convert a `DynamicImage` to a 1-bit `LabelBitmap`.
///
/// Pipeline: grayscale -> optional scale -> auto-invert detect -> binarize.
fn convert_to_bitmap(img: DynamicImage, options: &ImageLoadOptions) -> LabelBitmap {
    let mut gray = img.to_luma8();
    let (w, h) = gray.dimensions();

    if w == 0 || h == 0 {
        return LabelBitmap::new(0, 0);
    }

    // Scale to target height if requested, preserving aspect ratio.
    if let Some(target_h) = options.target_height
        && target_h > 0
        && target_h != h
    {
        let scale = target_h as f64 / h as f64;
        let new_w = ((w as f64 * scale).round() as u32).max(1);
        gray = image::imageops::resize(&gray, new_w, target_h, FilterType::Lanczos3);
    }

    // Determine if the image should be inverted (dark background).
    // When the user explicitly sets a manual mode, threshold, or invert toggle,
    // respect `options.invert` directly instead of surprise auto-inversion.
    let manual_override =
        options.binarize != BinarizeMode::Auto || options.threshold.is_some() || options.invert;
    let inverted = if manual_override {
        options.invert
    } else if options.auto_invert {
        let total: u64 = gray.pixels().map(|p| p.0[0] as u64).sum();
        let count = (gray.width() as u64) * (gray.height() as u64);
        let mean = (total / count) as u8;
        mean < 128
    } else {
        false
    };

    // Pick binarization mode.
    let mode = match options.binarize {
        BinarizeMode::Auto => detect_binarize_mode(&gray),
        other => other,
    };

    binarize_gray(
        &gray,
        mode,
        options.threshold,
        options.halftone_cell,
        inverted,
        options.clean_background,
        options.midtone_shade,
        options.black_clip,
        options.white_clip,
    )
}

#[allow(clippy::too_many_arguments)]
fn binarize_gray(
    gray: &GrayImage,
    mode: BinarizeMode,
    threshold: Option<u8>,
    halftone_cell: u8,
    inverted: bool,
    clean_background: bool,
    midtone_shade: MidtoneShadeMode,
    black_clip: u8,
    white_clip: u8,
) -> LabelBitmap {
    if mode == BinarizeMode::Hybrid {
        return hybrid_binarize(
            gray,
            black_clip,
            white_clip,
            threshold.unwrap_or(128),
            midtone_shade,
            halftone_cell,
            inverted,
            clean_background,
        );
    }
    let bg_mask = if clean_background && mode != BinarizeMode::Threshold {
        Some(detect_clean_background_mask(gray))
    } else {
        None
    };
    let mask_ref = bg_mask.as_deref();
    match mode {
        BinarizeMode::Threshold => {
            let thresh = threshold.unwrap_or_else(|| otsu_threshold(gray));
            threshold_binarize(gray, thresh, inverted)
        }
        BinarizeMode::Dither | BinarizeMode::Auto => {
            floyd_steinberg_dither(gray, threshold.unwrap_or(128), inverted, mask_ref)
        }
        BinarizeMode::Atkinson => {
            atkinson_dither(gray, threshold.unwrap_or(128), inverted, mask_ref)
        }
        BinarizeMode::Halftone => halftone_screen(
            gray,
            threshold.unwrap_or(128),
            halftone_cell,
            inverted,
            mask_ref,
        ),
        BinarizeMode::Bayer => bayer_dither(gray, threshold.unwrap_or(128), inverted, mask_ref),
        BinarizeMode::Hybrid => unreachable!(),
    }
}

/// Dual-zone Hybrid shading:
/// - Pixels `<= black_clip` lock strictly to solid black ink (preserving crisp
///   stripes, eyes, and dark outlines).
/// - Pixels `>= white_clip` (and detected clean backgrounds) lock strictly to
///   pure white paper.
/// - Interior midtones `(black_clip..white_clip)` are smoothly normalized and
///   shaded using the user-selected `midtone_shade` algorithm.
#[allow(clippy::too_many_arguments)]
fn hybrid_binarize(
    gray: &GrayImage,
    black_clip: u8,
    white_clip: u8,
    exposure: u8,
    midtone_shade: MidtoneShadeMode,
    halftone_cell: u8,
    inverted: bool,
    clean_background: bool,
) -> LabelBitmap {
    let (w, h) = gray.dimensions();
    let w_us = w as usize;
    let h_us = h as usize;
    let lo = black_clip.min(white_clip.saturating_sub(1));
    let hi = white_clip.max(lo.saturating_add(1));
    let span = f32::from(hi - lo).max(1.0);

    let mut mask = if clean_background {
        detect_clean_background_mask(gray)
    } else {
        vec![None; w_us * h_us]
    };
    let mut mid_gray = GrayImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let l = gray.get_pixel(x, y).0[0];
            let idx = y as usize * w_us + x as usize;
            if l <= lo {
                mask[idx] = Some(true);
                mid_gray.put_pixel(x, y, image::Luma([0]));
            } else if l >= hi {
                mask[idx] = Some(false);
                mid_gray.put_pixel(x, y, image::Luma([255]));
            } else {
                // Stretch midtone band smoothly across 20..235 so fur / shading
                // detail retains clear tonal range between the solid clips.
                let t = (f32::from(l - lo) / span).clamp(0.0, 1.0);
                let stretched = (20.0 + t * 215.0).round().clamp(1.0, 254.0) as u8;
                mid_gray.put_pixel(x, y, image::Luma([stretched]));
            }
        }
    }

    let mask_ref = Some(mask.as_slice());
    match midtone_shade {
        MidtoneShadeMode::Dither => floyd_steinberg_dither(&mid_gray, exposure, inverted, mask_ref),
        MidtoneShadeMode::Atkinson => atkinson_dither(&mid_gray, exposure, inverted, mask_ref),
        MidtoneShadeMode::Halftone => {
            halftone_screen(&mid_gray, exposure, halftone_cell, inverted, mask_ref)
        }
        MidtoneShadeMode::Bayer => bayer_dither(&mid_gray, exposure, inverted, mask_ref),
    }
}

/// Detect border-connected near-white or near-black backgrounds plus pure
/// white (`>= 248`) and pure black (`<= 7`) regions so dithering and halftone
/// screens leave solid white/black backgrounds completely spotless.
///
/// Returns one entry per pixel:
/// - `Some(false)` = locked pure white (paper)
/// - `Some(true)` = locked pure black (ink)
/// - `None` = midtone pixel eligible for dithering / halftone shading
fn detect_clean_background_mask(gray: &GrayImage) -> Vec<Option<bool>> {
    let (w, h) = gray.dimensions();
    let w_us = w as usize;
    let h_us = h as usize;
    let mut mask = vec![None; w_us * h_us];
    if w_us == 0 || h_us == 0 {
        return mask;
    }

    // Lock extreme pure white and pure black everywhere so outlines & white
    // interiors never pick up stray shading dots.
    for y in 0..h_us {
        for x in 0..w_us {
            let l = gray.get_pixel(x as u32, y as u32).0[0];
            if l >= 248 {
                mask[y * w_us + x] = Some(false);
            } else if l <= 7 {
                mask[y * w_us + x] = Some(true);
            }
        }
    }

    // Inspect border pixels to detect a solid white or black backdrop (even
    // with mild JPEG compression artifacts in the 225..255 or 0..30 range).
    let mut border_total = 0usize;
    let mut border_light = 0usize;
    let mut border_dark = 0usize;
    let mut border_coords = Vec::with_capacity(2 * (w_us + h_us));
    for x in 0..w_us {
        border_coords.push((x, 0));
        if h_us > 1 {
            border_coords.push((x, h_us - 1));
        }
    }
    for y in 1..h_us.saturating_sub(1) {
        border_coords.push((0, y));
        if w_us > 1 {
            border_coords.push((w_us - 1, y));
        }
    }
    for &(x, y) in &border_coords {
        let l = gray.get_pixel(x as u32, y as u32).0[0];
        border_total += 1;
        if l >= 225 {
            border_light += 1;
        } else if l <= 30 {
            border_dark += 1;
        }
    }

    let (flood_is_white, flood_match): (bool, fn(u8) -> bool) =
        if border_light * 4 >= border_total.max(1) {
            (true, |l| l >= 225)
        } else if border_dark * 4 >= border_total.max(1) {
            (false, |l| l <= 30)
        } else {
            return mask;
        };

    // Flood-fill border-connected background pixels so JPEG-noisy white/black
    // margins never get speckled with halftone or dither dots.
    let mut visited = vec![false; w_us * h_us];
    let mut queue = std::collections::VecDeque::new();
    let locked_val = Some(!flood_is_white);
    for (x, y) in border_coords {
        let idx = y * w_us + x;
        if !visited[idx] && flood_match(gray.get_pixel(x as u32, y as u32).0[0]) {
            visited[idx] = true;
            mask[idx] = locked_val;
            queue.push_back((x, y));
        }
    }
    while let Some((cx, cy)) = queue.pop_front() {
        for (nx, ny) in [
            (cx.wrapping_sub(1), cy),
            (cx + 1, cy),
            (cx, cy.wrapping_sub(1)),
            (cx, cy + 1),
        ] {
            if nx < w_us && ny < h_us {
                let nidx = ny * w_us + nx;
                if !visited[nidx] && flood_match(gray.get_pixel(nx as u32, ny as u32).0[0]) {
                    visited[nidx] = true;
                    mask[nidx] = locked_val;
                    queue.push_back((nx, ny));
                }
            }
        }
    }

    mask
}

/// Smooth gamma-based exposure mapping (`0..=255` -> `0.0..=255.0`) that keeps
/// pure black (`0`) pinned at `0` and pure white (`255`) pinned at `255` for
/// every threshold setting while darkening/lightening midtones naturally.
fn apply_exposure(luma: u8, threshold: u8) -> f32 {
    if threshold == 128 {
        return f32::from(luma);
    }
    let norm = (f32::from(luma) / 255.0).clamp(0.0, 1.0);
    // Map threshold 0..255 -> gamma 0.25..4.0 (128 -> 1.0).
    let exp = (f32::from(threshold) - 128.0) / 64.0;
    let gamma = 2.0_f32.powf(exp).clamp(0.2, 5.0);
    (norm.powf(gamma) * 255.0).clamp(0.0, 255.0)
}

// ---------------------------------------------------------------------------
// Binarization algorithms
// ---------------------------------------------------------------------------

/// Compute the optimal threshold using Otsu's method.
///
/// Finds the threshold that maximizes between-class variance in a 256-bin
/// histogram.
fn otsu_threshold(gray: &GrayImage) -> u8 {
    let mut hist = [0u64; 256];
    for p in gray.pixels() {
        hist[p.0[0] as usize] += 1;
    }

    let total = (gray.width() as u64) * (gray.height() as u64);
    if total == 0 {
        return 128;
    }

    let mut sum_all: u64 = 0;
    for (i, &count) in hist.iter().enumerate() {
        sum_all += i as u64 * count;
    }

    let mut best_thresh: u8 = 0;
    let mut best_variance: f64 = 0.0;
    let mut w0: u64 = 0;
    let mut sum0: u64 = 0;

    for (t, &count) in hist.iter().enumerate() {
        w0 += count;
        if w0 == 0 {
            continue;
        }
        let w1 = total - w0;
        if w1 == 0 {
            break;
        }

        sum0 += t as u64 * count;
        let sum1 = sum_all - sum0;

        let mu0 = sum0 as f64 / w0 as f64;
        let mu1 = sum1 as f64 / w1 as f64;
        let diff = mu0 - mu1;
        let variance = w0 as f64 * w1 as f64 * diff * diff;

        if variance > best_variance {
            best_variance = variance;
            best_thresh = t as u8;
        }
    }

    best_thresh
}

/// Apply a fixed threshold to produce a bitmap.
fn threshold_binarize(gray: &GrayImage, thresh: u8, inverted: bool) -> LabelBitmap {
    let (w, h) = gray.dimensions();
    let mut bmp = LabelBitmap::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let luma = gray.get_pixel(x, y).0[0];
            let is_fg = if inverted {
                luma > thresh
            } else {
                luma <= thresh
            };
            if is_fg {
                bmp.set_pixel(x, y, true);
            }
        }
    }
    bmp
}

/// Floyd-Steinberg error-diffusion dithering.
///
/// `threshold` adjusts gamma exposure (`128` = neutral; higher values darken
/// midtones, lower values lighten midtones) while preserving pure white/black.
fn floyd_steinberg_dither(
    gray: &GrayImage,
    threshold: u8,
    inverted: bool,
    bg_mask: Option<&[Option<bool>]>,
) -> LabelBitmap {
    let (w, h) = gray.dimensions();
    let w = w as usize;
    let h = h as usize;

    let mut buf: Vec<f32> = gray
        .pixels()
        .map(|p| apply_exposure(p.0[0], threshold))
        .collect();

    let mut bmp = LabelBitmap::new(w as u32, h as u32);

    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            if let Some(Some(locked_black)) = bg_mask.and_then(|m| m.get(idx)).copied() {
                let is_fg = if inverted {
                    !locked_black
                } else {
                    locked_black
                };
                if is_fg {
                    bmp.set_pixel(x as u32, y as u32, true);
                }
                continue;
            }
            let old = buf[idx].clamp(0.0, 255.0);
            let new = if old < 128.0 { 0.0 } else { 255.0 };
            let err = old - new;

            let is_fg = if inverted { new == 255.0 } else { new == 0.0 };
            if is_fg {
                bmp.set_pixel(x as u32, y as u32, true);
            }

            if x + 1 < w {
                buf[idx + 1] += err * (7.0 / 16.0);
            }
            if y + 1 < h {
                if x > 0 {
                    buf[(y + 1) * w + (x - 1)] += err * (3.0 / 16.0);
                }
                buf[(y + 1) * w + x] += err * (5.0 / 16.0);
                if x + 1 < w {
                    buf[(y + 1) * w + (x + 1)] += err * (1.0 / 16.0);
                }
            }
        }
    }

    bmp
}

/// Bill Atkinson error-diffusion dithering (diffuses 6/8 of quantization error
/// across 6 neighbors — crisp highlights and deep blacks on thermal printers).
fn atkinson_dither(
    gray: &GrayImage,
    threshold: u8,
    inverted: bool,
    bg_mask: Option<&[Option<bool>]>,
) -> LabelBitmap {
    let (w, h) = gray.dimensions();
    let w = w as usize;
    let h = h as usize;

    let mut buf: Vec<f32> = gray
        .pixels()
        .map(|p| apply_exposure(p.0[0], threshold))
        .collect();
    let mut bmp = LabelBitmap::new(w as u32, h as u32);

    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            if let Some(Some(locked_black)) = bg_mask.and_then(|m| m.get(idx)).copied() {
                let is_fg = if inverted {
                    !locked_black
                } else {
                    locked_black
                };
                if is_fg {
                    bmp.set_pixel(x as u32, y as u32, true);
                }
                continue;
            }
            let old = buf[idx].clamp(0.0, 255.0);
            let new = if old < 128.0 { 0.0 } else { 255.0 };
            let share = (old - new) / 8.0;

            let is_fg = if inverted { new == 255.0 } else { new == 0.0 };
            if is_fg {
                bmp.set_pixel(x as u32, y as u32, true);
            }

            for (dx, dy) in [(1isize, 0isize), (2, 0), (-1, 1), (0, 1), (1, 1), (0, 2)] {
                let nx = x as isize + dx;
                let ny = y as isize + dy;
                if nx >= 0 && (nx as usize) < w && ny >= 0 && (ny as usize) < h {
                    buf[(ny as usize) * w + (nx as usize)] += share;
                }
            }
        }
    }

    bmp
}

/// 45° clustered-dot halftone screen shading.
///
/// Darker pixels grow smooth circular dots centered inside rotated `cell_size`
/// cells; lighter regions shrink to crisp pinpoint dots.
fn halftone_screen(
    gray: &GrayImage,
    threshold: u8,
    cell_size: u8,
    inverted: bool,
    bg_mask: Option<&[Option<bool>]>,
) -> LabelBitmap {
    let (w, h) = gray.dimensions();
    let w_us = w as usize;
    let mut bmp = LabelBitmap::new(w, h);
    let cell = f32::from(cell_size.clamp(3, 12));
    let inv_sqrt2 = std::f32::consts::FRAC_1_SQRT_2;

    for y in 0..h {
        for x in 0..w {
            let idx = y as usize * w_us + x as usize;
            if let Some(Some(locked_black)) = bg_mask.and_then(|m| m.get(idx)).copied() {
                let is_fg = if inverted {
                    !locked_black
                } else {
                    locked_black
                };
                if is_fg {
                    bmp.set_pixel(x, y, true);
                }
                continue;
            }
            let mut luma = apply_exposure(gray.get_pixel(x, y).0[0], threshold) / 255.0;
            if inverted {
                luma = 1.0 - luma;
            }
            let fx = x as f32;
            let fy = y as f32;
            let u = ((fx + fy) * inv_sqrt2 / cell).rem_euclid(1.0) * 2.0 - 1.0;
            let v = ((fy - fx) * inv_sqrt2 / cell).rem_euclid(1.0) * 2.0 - 1.0;
            // Classic PostScript Euclidean halftone spot function:
            // circular black dots in highlights, exact 50% checkerboard at midtones,
            // circular white holes in shadows.
            let spot =
                0.5 - 0.25 * ((u * std::f32::consts::PI).cos() + (v * std::f32::consts::PI).cos());
            let darkness = 1.0 - luma;
            if darkness > spot && darkness > 0.02 {
                bmp.set_pixel(x, y, true);
            }
        }
    }

    bmp
}

/// 4×4 Bayer ordered threshold matrix dithering.
fn bayer_dither(
    gray: &GrayImage,
    threshold: u8,
    inverted: bool,
    bg_mask: Option<&[Option<bool>]>,
) -> LabelBitmap {
    const BAYER4: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    let (w, h) = gray.dimensions();
    let w_us = w as usize;
    let mut bmp = LabelBitmap::new(w, h);

    for y in 0..h {
        for x in 0..w {
            let idx = y as usize * w_us + x as usize;
            if let Some(Some(locked_black)) = bg_mask.and_then(|m| m.get(idx)).copied() {
                let is_fg = if inverted {
                    !locked_black
                } else {
                    locked_black
                };
                if is_fg {
                    bmp.set_pixel(x, y, true);
                }
                continue;
            }
            let luma = apply_exposure(gray.get_pixel(x, y).0[0], threshold);
            let mat =
                (f32::from(BAYER4[(y & 3) as usize][(x & 3) as usize]) + 0.5) * (255.0 / 16.0);
            let is_black = luma < mat;
            let is_fg = if inverted { !is_black } else { is_black };
            if is_fg {
                bmp.set_pixel(x, y, true);
            }
        }
    }

    bmp
}

/// Detect whether the image is better suited for threshold or dithering.
///
/// Builds a histogram and checks for bimodality: if there are two distinct
/// peaks with a deep valley between them, threshold works well. Otherwise
/// dithering preserves more detail.
fn detect_binarize_mode(gray: &GrayImage) -> BinarizeMode {
    let mut hist = [0u32; 256];
    for p in gray.pixels() {
        hist[p.0[0] as usize] += 1;
    }

    // Smooth histogram with a simple box filter to reduce noise.
    let mut smooth = [0u32; 256];
    for (i, slot) in smooth.iter_mut().enumerate() {
        let lo = i.saturating_sub(2);
        let hi = (i + 2).min(255);
        let window = &hist[lo..=hi];
        *slot = window.iter().sum::<u32>() / window.len() as u32;
    }

    // Find the two highest peaks (at least 30 bins apart).
    let mut peak1_idx = 0;
    let mut peak1_val = 0u32;
    for (i, &v) in smooth.iter().enumerate() {
        if v > peak1_val {
            peak1_val = v;
            peak1_idx = i;
        }
    }

    let mut peak2_idx = 0;
    let mut peak2_val = 0u32;
    for (i, &v) in smooth.iter().enumerate() {
        if (i as isize - peak1_idx as isize).unsigned_abs() >= 30 && v > peak2_val {
            peak2_val = v;
            peak2_idx = i;
        }
    }

    // No second peak found -> dither.
    if peak2_val == 0 {
        return BinarizeMode::Dither;
    }

    // Find the minimum valley between the two peaks.
    let (lo, hi) = if peak1_idx < peak2_idx {
        (peak1_idx, peak2_idx)
    } else {
        (peak2_idx, peak1_idx)
    };

    let valley_min = smooth[lo..=hi].iter().copied().min().unwrap_or(0);
    let smaller_peak = peak1_val.min(peak2_val);

    // If the valley is less than 40% of the smaller peak, the distribution
    // is clearly bimodal -> threshold works well.
    if smaller_peak > 0 && valley_min < smaller_peak * 2 / 5 {
        BinarizeMode::Threshold
    } else {
        BinarizeMode::Dither
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use image::{GrayImage, Luma};

    const SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect x="4" y="2" width="4" height="4" fill="black"/></svg>"#;

    fn svgz() -> Vec<u8> {
        // gzip-compressed SVG above, with a fixed zero timestamp.
        base64::engine::general_purpose::STANDARD
            .decode("H4sIAAAAAAAC/0XMSw7CMAyE4atYc4DalK5QnLtAKUlEeKi1cLk96absRvo/TVg+idZHfS6KbPY+Mbt758fuNSfuRYSbAHm5Wlb0AspTSdkUB0EM8zQarYoB9G15h8PftXkrtSou9TzewTFsl/EH0/DhBHoAAAA=")
            .unwrap()
    }

    fn rgba_png(pixels: image::RgbaImage) -> Vec<u8> {
        let mut png = std::io::Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(pixels)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        png.into_inner()
    }

    #[test]
    fn alpha_layer_distinguishes_hidden_rgb_opaque_white_and_binary_opacity() {
        let pixels = [
            [0, 0, 0, 0],
            [255, 255, 255, 0],
            [255, 255, 255, 255],
            [0, 0, 0, 127],
            [0, 0, 0, 128],
            [255, 255, 255, 128],
            [0, 0, 0, 255],
        ];
        let png = rgba_png(image::RgbaImage::from_fn(7, 1, |x, _| {
            image::Rgba(pixels[x as usize])
        }));
        for binarize in [
            BinarizeMode::Auto,
            BinarizeMode::Threshold,
            BinarizeMode::Dither,
        ] {
            let layer = load_layer_from_reader(
                png.as_slice(),
                &ImageLoadOptions {
                    binarize,
                    ..Default::default()
                },
            )
            .unwrap();
            let coverage = layer.coverage.unwrap();
            for (x, (covered, ink)) in [
                (false, false),
                (false, false),
                (true, false),
                (false, false),
                (true, true),
                (true, false),
                (true, true),
            ]
            .into_iter()
            .enumerate()
            {
                assert_eq!(
                    coverage.get_pixel(x as u32, 0),
                    covered,
                    "{binarize:?} x={x}"
                );
                assert_eq!(layer.ink.get_pixel(x as u32, 0), ink, "{binarize:?} x={x}");
            }
        }
    }

    #[test]
    fn alpha_layer_ignores_hidden_rgb_and_never_auto_inverts_black_icons() {
        let black = rgba_png(image::RgbaImage::from_pixel(
            4,
            4,
            image::Rgba([0, 0, 0, 255]),
        ));
        let layer = load_layer_from_reader(black.as_slice(), &ImageLoadOptions::default()).unwrap();
        assert!(layer.ink.get_pixel(1, 1));
        assert!(layer.coverage.unwrap().get_pixel(1, 1));

        for binarize in [
            BinarizeMode::Auto,
            BinarizeMode::Threshold,
            BinarizeMode::Dither,
        ] {
            let options = ImageLoadOptions {
                binarize,
                target_height: Some(20),
                ..Default::default()
            };
            let render = |hidden| {
                let image = image::RgbaImage::from_fn(9, 5, |x, y| {
                    if x < 4 {
                        image::Rgba([hidden, hidden, hidden, 0])
                    } else {
                        let luma = (x * 21 + y * 13) as u8;
                        image::Rgba([luma, luma, luma, 255])
                    }
                });
                load_layer_from_reader(rgba_png(image).as_slice(), &options).unwrap()
            };
            let black = render(0);
            let white = render(255);
            assert_eq!((black.ink.width(), black.ink.height()), (36, 20));
            assert_eq!(black.ink.data(), white.ink.data(), "{binarize:?}");
            assert_eq!(
                black.coverage.unwrap().data(),
                white.coverage.unwrap().data()
            );
        }
    }

    #[test]
    fn alpha_svg_and_svgz_preserve_transparent_pixels_and_demultiply_white() {
        let options = ImageLoadOptions::default();
        for bytes in [SVG.to_vec(), svgz()] {
            let layer = load_layer_from_reader(bytes.as_slice(), &options).unwrap();
            let coverage = layer.coverage.unwrap();
            assert!(!coverage.get_pixel(0, 0));
            assert!(!layer.ink.get_pixel(0, 0));
            assert!(coverage.get_pixel(5, 3));
            assert!(layer.ink.get_pixel(5, 3));
        }
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="2"><rect width="2" height="2" fill="white" opacity="0.5"/><rect x="2" width="2" height="2" fill="black" opacity="0.5"/><rect x="4" width="2" height="2" fill="black" opacity="0.49"/></svg>"#;
        for binarize in [
            BinarizeMode::Auto,
            BinarizeMode::Threshold,
            BinarizeMode::Dither,
        ] {
            let layer = load_layer_from_reader(
                svg.as_slice(),
                &ImageLoadOptions {
                    binarize,
                    ..Default::default()
                },
            )
            .unwrap();
            let coverage = layer.coverage.unwrap();
            assert!(coverage.get_pixel(0, 0));
            assert!(
                !layer.ink.get_pixel(0, 0),
                "white must be demultiplied: {binarize:?}"
            );
            assert!(coverage.get_pixel(2, 0));
            assert!(layer.ink.get_pixel(2, 0));
            assert!(!coverage.get_pixel(4, 0));
            assert!(!coverage.get_pixel(6, 0));
        }
    }

    #[test]
    fn alpha_svgz_expansion_is_bounded_and_nested_gzip_is_not_reparsed() {
        use std::io::Write;

        let gzip = |bytes: &[u8]| {
            let mut encoder =
                flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            encoder.write_all(bytes).unwrap();
            encoder.finish().unwrap()
        };
        let compressed = gzip(&[b' '; 1024]);
        assert!(compressed.len() < 128);
        assert!(matches!(
            decompress_layer_svgz(&compressed, 128),
            Err(crate::RenderError::DimensionMismatch(_))
        ));
        assert_eq!(
            decompress_layer_svgz(&compressed, 1024).unwrap().len(),
            1024
        );
        assert!(matches!(
            load_layer_from_reader(gzip(&gzip(SVG)).as_slice(), &ImageLoadOptions::default()),
            Err(crate::RenderError::Text(message)) if message.starts_with("SVG parse error:")
        ));
    }

    #[test]
    fn alpha_loader_keeps_decoder_errors_and_checks_source_and_scaled_raster_sizes() {
        let options = ImageLoadOptions::default();
        assert!(matches!(
            load_layer_from_reader(b"\x89PNG\r\n\x1a\n<svg>".as_slice(), &options),
            Err(crate::RenderError::Image(_))
        ));
        for data in [b"<svg".as_slice(), b"<not-svg/>", &[0x1f, 0x8b, 0]] {
            assert!(matches!(
                load_layer_from_reader(data, &options),
                Err(crate::RenderError::Text(message)) if message.starts_with("SVG parse error:")
            ));
        }
        let huge_svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="50000" height="50000"/>"#;
        assert!(matches!(
            load_layer_from_reader(huge_svg.as_slice(), &options),
            Err(crate::RenderError::DimensionMismatch(_))
        ));
        assert!(matches!(
            load_layer_from_reader(b"P5\n20000 20000\n255\n".as_slice(), &options),
            Err(crate::RenderError::DimensionMismatch(_))
        ));
        assert!(matches!(
            load_layer_from_reader(
                SVG,
                &ImageLoadOptions {
                    target_height: Some(u32::MAX),
                    ..Default::default()
                }
            ),
            Err(crate::RenderError::DimensionMismatch(_))
        ));
        let png = rgba_png(image::RgbaImage::from_pixel(
            1,
            1,
            image::Rgba([0, 0, 0, 255]),
        ));
        assert!(matches!(
            load_layer_from_reader(
                png.as_slice(),
                &ImageLoadOptions {
                    target_height: Some(u32::MAX),
                    ..Default::default()
                }
            ),
            Err(crate::RenderError::DimensionMismatch(_))
        ));
        assert!(matches!(
            load_layer_from_reader(std::io::repeat(0).take(64 * 1024 * 1024 + 1), &options),
            Err(crate::RenderError::DimensionMismatch(_))
        ));
    }

    #[test]
    fn reader_detects_svg_xml_prefixes_and_svgz_without_a_path() {
        let mut prefixed =
            b"\xef\xbb\xbf<?xml version=\"1.0\"?>\n<!-- embedded logo -->\n".to_vec();
        prefixed.extend_from_slice(SVG);
        let options = ImageLoadOptions {
            target_height: Some(20),
            ..Default::default()
        };
        for bytes in [SVG.to_vec(), prefixed, svgz()] {
            let bitmap = load_image_from_reader(bytes.as_slice(), &options).unwrap();
            assert_eq!((bitmap.width(), bitmap.height()), (40, 20));
            assert!(bitmap.get_pixel(10, 8));
            assert!(!bitmap.get_pixel(0, 0));
        }
    }

    #[test]
    fn corrupt_raster_keeps_decoder_error_and_invalid_svg_is_rejected() {
        let options = ImageLoadOptions::default();
        let truncated_png = b"\x89PNG\r\n\x1a\n<svg>";
        assert!(matches!(
            load_image_from_reader(truncated_png.as_slice(), &options),
            Err(crate::RenderError::Image(_))
        ));
        for data in [b"<svg".as_slice(), b"<not-svg/>", &[0x1f, 0x8b, 0]] {
            assert!(matches!(
                load_image_from_reader(data, &options),
                Err(crate::RenderError::Text(message)) if message.starts_with("SVG parse error:")
            ));
        }
    }

    #[test]
    fn embedded_png_svg_and_svgz_survive_legacy_and_object_layout_roundtrips() {
        use crate::document::{LabelDocument, LabelElement, LabelObject, TextBox, render_document};
        use crate::text::TextRenderer;

        let mut pixels = GrayImage::from_pixel(20, 10, Luma([255]));
        for y in 2..6 {
            for x in 4..8 {
                pixels.put_pixel(x, y, Luma([0]));
            }
        }
        let mut png = std::io::Cursor::new(Vec::new());
        DynamicImage::ImageLuma8(pixels)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let mut renderer = TextRenderer::new();
        for bytes in [png.into_inner(), SVG.to_vec(), svgz()] {
            for version in [1, 3] {
                let element = if version == 1 {
                    LabelElement::image_from_bytes(None, bytes.clone())
                } else {
                    LabelElement::Object(LabelObject::image_from_bytes(
                        None,
                        bytes.clone(),
                        TextBox {
                            width_mm: 8.0,
                            height_mm: 4.0,
                            ..Default::default()
                        },
                    ))
                };
                let document = LabelDocument {
                    version,
                    tape_width_mm: 12,
                    dpi: 180,
                    font_name: String::new(),
                    font_margin: 0,
                    flip_h: false,
                    flip_v: false,
                    elements: vec![element],
                };
                let saved = document.to_toml_string().unwrap();
                let reopened = LabelDocument::from_toml_str(&saved).unwrap();
                assert_eq!(reopened.to_toml_string().unwrap(), saved);
                let before = render_document(&document, 76, 180, &mut renderer)
                    .unwrap()
                    .bitmap
                    .unwrap();
                let after = render_document(&reopened, 76, 180, &mut renderer)
                    .unwrap()
                    .bitmap
                    .unwrap();
                assert_eq!(
                    (before.width(), before.height()),
                    (after.width(), after.height())
                );
                assert_eq!(before.data(), after.data());
                assert!(after.data().iter().any(|byte| *byte != 0));
            }
        }
    }

    #[test]
    fn svg_raster_limits_apply_after_scaling_and_preserve_fractional_viewports() {
        let huge = br#"<svg xmlns="http://www.w3.org/2000/svg" width="50000" height="50000"/>"#;
        assert!(matches!(
            render_svg_data(huge, None),
            Err(crate::RenderError::DimensionMismatch(_))
        ));
        assert_eq!(render_svg_data(huge, Some(20)).unwrap().width(), 20);
        assert!(matches!(
            render_svg_data(SVG, Some(u32::MAX)),
            Err(crate::RenderError::DimensionMismatch(_))
        ));
        let fractional = br#"<svg xmlns="http://www.w3.org/2000/svg" width="0.5" height="0.25"><rect width="0.5" height="0.25"/></svg>"#;
        let bitmap = load_image_from_reader(
            fractional.as_slice(),
            &ImageLoadOptions {
                target_height: Some(10),
                auto_invert: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!((bitmap.width(), bitmap.height()), (20, 10));
        assert!(bitmap.get_pixel(10, 5));
    }

    #[test]
    fn test_convert_bright_background() {
        let mut img = GrayImage::from_pixel(10, 10, Luma([255u8]));
        for y in 2..5 {
            for x in 2..5 {
                img.put_pixel(x, y, Luma([0u8]));
            }
        }
        let dyn_img = DynamicImage::ImageLuma8(img);
        let bmp = convert_to_bitmap(dyn_img, &ImageLoadOptions::default());
        assert_eq!(bmp.width(), 10);
        assert_eq!(bmp.height(), 10);
        assert!(bmp.get_pixel(2, 2));
        assert!(!bmp.get_pixel(0, 0));
    }

    #[test]
    fn test_convert_dark_background() {
        let mut img = GrayImage::from_pixel(10, 10, Luma([0u8]));
        for y in 2..5 {
            for x in 2..5 {
                img.put_pixel(x, y, Luma([255u8]));
            }
        }
        let dyn_img = DynamicImage::ImageLuma8(img);
        let bmp = convert_to_bitmap(dyn_img, &ImageLoadOptions::default());
        assert!(bmp.get_pixel(2, 2));
        assert!(!bmp.get_pixel(0, 0));
    }

    #[test]
    fn test_load_png_from_reader() {
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 255]));
        let mut buf = Vec::new();
        {
            let cursor = std::io::Cursor::new(&mut buf);
            let encoder = image::codecs::png::PngEncoder::new(cursor);
            image::ImageEncoder::write_image(
                encoder,
                img.as_raw(),
                4,
                4,
                image::ExtendedColorType::Rgba8,
            )
            .unwrap();
        }
        let result = load_png_from_reader(std::io::Cursor::new(&buf));
        assert!(result.is_ok());
    }

    #[test]
    fn test_otsu_bimodal() {
        // Two groups with spread: dark (20-80) and bright (180-240).
        // With spread, Otsu has a unique maximum between the groups.
        let mut img = GrayImage::new(200, 100);
        for y in 0..100 {
            for x in 0..200 {
                let val = if y < 50 {
                    20 + (x * 60 / 199) as u8 // 20..80
                } else {
                    180 + (x * 60 / 199) as u8 // 180..240
                };
                img.put_pixel(x, y, Luma([val]));
            }
        }
        let thresh = otsu_threshold(&img);
        assert!(
            (80..=180).contains(&thresh),
            "Expected threshold between 80 and 180, got {}",
            thresh
        );
    }

    #[test]
    fn test_otsu_skewed() {
        // 10% dark foreground (10-50) on bright background (190-230).
        let mut img = GrayImage::new(100, 100);
        for y in 0..100 {
            for x in 0..100 {
                let val = if y < 10 {
                    10 + (x * 40 / 99) as u8 // 10..50
                } else {
                    190 + (x * 40 / 99) as u8 // 190..230
                };
                img.put_pixel(x, y, Luma([val]));
            }
        }
        let thresh = otsu_threshold(&img);
        // Threshold should split between the dark and bright groups.
        assert!(
            (50..=190).contains(&thresh),
            "Expected threshold between 50 and 190, got {}",
            thresh
        );
    }

    #[test]
    fn test_dither_density() {
        // Uniform gray(128) should produce roughly 50% black pixels.
        let img = GrayImage::from_pixel(100, 100, Luma([128u8]));
        let bmp = floyd_steinberg_dither(&img, 128, false, None);
        let total = (bmp.width() * bmp.height()) as usize;
        let black: usize = (0..bmp.height())
            .flat_map(|y| (0..bmp.width()).map(move |x| (x, y)))
            .filter(|&(x, y)| bmp.get_pixel(x, y))
            .count();
        let ratio = black as f64 / total as f64;
        assert!(
            (0.40..=0.60).contains(&ratio),
            "Expected ~50% black pixels, got {:.1}%",
            ratio * 100.0
        );
    }

    #[test]
    fn test_dither_black() {
        let img = GrayImage::from_pixel(20, 20, Luma([0u8]));
        let bmp = floyd_steinberg_dither(&img, 128, false, None);
        for y in 0..20 {
            for x in 0..20 {
                assert!(bmp.get_pixel(x, y), "Pixel ({},{}) should be black", x, y);
            }
        }
    }

    #[test]
    fn test_dither_white() {
        let img = GrayImage::from_pixel(20, 20, Luma([255u8]));
        let bmp = floyd_steinberg_dither(&img, 128, false, None);
        for y in 0..20 {
            for x in 0..20 {
                assert!(!bmp.get_pixel(x, y), "Pixel ({},{}) should be white", x, y);
            }
        }
    }

    #[test]
    fn test_atkinson_halftone_bayer_and_blackpoint_threshold() {
        let mid = GrayImage::from_pixel(64, 64, Luma([128u8]));
        let density = |bmp: &LabelBitmap| -> f64 {
            let black = (0..bmp.height())
                .flat_map(|y| (0..bmp.width()).map(move |x| (x, y)))
                .filter(|&(x, y)| bmp.get_pixel(x, y))
                .count();
            black as f64 / (bmp.width() * bmp.height()) as f64
        };
        // All three shading modes produce balanced midtone ink on 50% gray.
        for d in [
            density(&atkinson_dither(&mid, 128, false, None)),
            density(&halftone_screen(&mid, 128, 4, false, None)),
            density(&bayer_dither(&mid, 128, false, None)),
        ] {
            assert!((0.30..=0.70).contains(&d), "unexpected midtone density {d}");
        }
        // Raising blackpoint threshold increases black ink density.
        let low = density(&halftone_screen(&mid, 64, 4, false, None));
        let high = density(&halftone_screen(&mid, 200, 4, false, None));
        assert!(
            high > low + 0.3,
            "expected higher threshold to darken: {low} vs {high}"
        );

        // Clean background detection keeps near-white background 100% spotless even at high exposure!
        let mut with_bg = GrayImage::from_pixel(40, 40, Luma([245u8]));
        for y in 12..28 {
            for x in 12..28 {
                with_bg.put_pixel(x, y, Luma([128u8]));
            }
        }
        for mode in [
            BinarizeMode::Dither,
            BinarizeMode::Atkinson,
            BinarizeMode::Halftone,
            BinarizeMode::Bayer,
        ] {
            let bmp = binarize_gray(
                &with_bg,
                mode,
                Some(210),
                4,
                false,
                true,
                MidtoneShadeMode::Atkinson,
                DEFAULT_BLACK_CLIP,
                DEFAULT_WHITE_CLIP,
            );
            assert!(
                !bmp.get_pixel(0, 0) && !bmp.get_pixel(39, 39) && !bmp.get_pixel(5, 20),
                "background pixel should remain unshaded in {mode:?}"
            );
        }

        // Hybrid mode keeps dark stripes 100% solid black, white regions 100% pure white,
        // and shades midtones with the chosen secondary shading algorithm!
        let mut hybrid_img = GrayImage::from_pixel(60, 20, Luma([245u8]));
        for y in 0..20 {
            for x in 0..20 {
                hybrid_img.put_pixel(x, y, Luma([35u8])); // dark stripe -> solid black
            }
            for x in 20..40 {
                hybrid_img.put_pixel(x, y, Luma([140u8])); // midtone fur -> shaded
            }
            // x in 40..60 stays 245 -> pure white
        }
        let hbmp = hybrid_binarize(
            &hybrid_img,
            75,
            230,
            128,
            MidtoneShadeMode::Bayer,
            4,
            false,
            true,
        );
        let stripe_black = (0..20)
            .flat_map(|y| (0..20).map(move |x| (x, y)))
            .filter(|&(x, y)| hbmp.get_pixel(x, y))
            .count();
        let mid_black = (0..20)
            .flat_map(|y| (20..40).map(move |x| (x, y)))
            .filter(|&(x, y)| hbmp.get_pixel(x, y))
            .count();
        let white_black = (0..20)
            .flat_map(|y| (40..60).map(move |x| (x, y)))
            .filter(|&(x, y)| hbmp.get_pixel(x, y))
            .count();
        assert_eq!(stripe_black, 400, "dark stripes must be 100% solid black");
        assert!(
            (60..=340).contains(&mid_black),
            "midtones must be dither-shaded (got {mid_black}/400)"
        );
        assert_eq!(white_black, 0, "white regions must stay 100% pure white");
    }

    #[test]
    fn test_load_with_scaling() {
        // Create a 100x100 PNG in memory, load with target_height=50.
        let img = image::RgbaImage::from_pixel(100, 100, image::Rgba([128, 128, 128, 255]));
        let mut buf = Vec::new();
        {
            let cursor = std::io::Cursor::new(&mut buf);
            let encoder = image::codecs::png::PngEncoder::new(cursor);
            image::ImageEncoder::write_image(
                encoder,
                img.as_raw(),
                100,
                100,
                image::ExtendedColorType::Rgba8,
            )
            .unwrap();
        }
        let options = ImageLoadOptions {
            target_height: Some(50),
            ..ImageLoadOptions::default()
        };
        let bmp = load_image_from_reader(std::io::Cursor::new(&buf), &options).unwrap();
        assert_eq!(bmp.height(), 50);
        assert_eq!(bmp.width(), 50);
    }

    #[test]
    fn test_render_svg() {
        // Minimal SVG: small black rectangle on white background.
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
            <rect x="30" y="30" width="40" height="40" fill="black"/>
        </svg>"#;
        let img = render_svg_data(svg, Some(50)).unwrap();
        let bmp = convert_to_bitmap(img, &ImageLoadOptions::default());
        assert_eq!(bmp.height(), 50);
        assert_eq!(bmp.width(), 50);
        // Center should be black (the rectangle).
        assert!(bmp.get_pixel(25, 25));
        // Corner should be white (outside the rectangle).
        assert!(!bmp.get_pixel(0, 0));
    }

    #[test]
    fn test_auto_invert() {
        // Dark background with bright foreground -- auto_invert should
        // mark the bright pixels as foreground.
        let mut img = GrayImage::from_pixel(20, 20, Luma([10u8]));
        for y in 5..15 {
            for x in 5..15 {
                img.put_pixel(x, y, Luma([245u8]));
            }
        }
        let dyn_img = DynamicImage::ImageLuma8(img);
        let bmp = convert_to_bitmap(dyn_img, &ImageLoadOptions::default());
        // Bright square on dark bg -> bright pixels are foreground.
        assert!(bmp.get_pixel(7, 7));
        // Dark background pixel should not be foreground.
        assert!(!bmp.get_pixel(0, 0));
    }
}
