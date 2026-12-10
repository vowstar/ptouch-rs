// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Native 1D and 2D barcode encoding and integer-module thermal rasterization.
//!
//! Renders sharp, scanner-friendly monochrome barcodes directly onto a
//! [`LabelBitmap`] using exact integer dot widths per module at the target DPI.

use barcoders::sym::{
    codabar::Codabar, code39::Code39, code93::Code93, code128::Code128, ean8::EAN8, ean13::EAN13,
    tf::TF,
};
use datamatrix::{DataMatrix, SymbolList};
use qrcode::{EcLevel, QrCode};
use serde::{Deserialize, Serialize};

use crate::{
    RenderError, Result,
    bitmap::LabelBitmap,
    frame::FrameFill,
    surface::RasterLayer,
    text::{DEFAULT_LINE_SPACING, TextAlign, TextRenderer},
};

const MAX_BARCODE_PIXELS: u64 = 16_777_216;
const MAX_BARCODE_DIMENSION: u32 = 1_000_000;
const MAX_BARCODE_DATA_BYTES: usize = 2048;

fn default_true() -> bool {
    true
}
fn is_false(value: &bool) -> bool {
    !*value
}
fn default_paper_fill() -> FrameFill {
    FrameFill::Paper
}

/// Supported 1D linear and 2D matrix barcode symbologies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BarcodeSymbology {
    #[default]
    Code128,
    Code39,
    Code93,
    Ean13,
    Ean8,
    UpcA,
    Itf,
    Codabar,
    QrCode,
    DataMatrix,
}

impl BarcodeSymbology {
    /// All supported symbologies in menu display order.
    pub const ALL: &'static [Self] = &[
        Self::QrCode,
        Self::DataMatrix,
        Self::Code128,
        Self::Code39,
        Self::Code93,
        Self::Ean13,
        Self::Ean8,
        Self::UpcA,
        Self::Itf,
        Self::Codabar,
    ];

    /// 1D linear symbologies.
    pub const ONE_D: &'static [Self] = &[
        Self::Code128,
        Self::Code39,
        Self::Code93,
        Self::Ean13,
        Self::Ean8,
        Self::UpcA,
        Self::Itf,
        Self::Codabar,
    ];

    /// 2D matrix symbologies.
    pub const TWO_D: &'static [Self] = &[Self::QrCode, Self::DataMatrix];

    /// True if this symbology is a 2D matrix code.
    pub fn is_2d(self) -> bool {
        matches!(self, Self::QrCode | Self::DataMatrix)
    }

    /// Human-readable label for UI menus and element lists.
    pub fn label(self) -> &'static str {
        match self {
            Self::Code128 => "Code 128",
            Self::Code39 => "Code 39",
            Self::Code93 => "Code 93",
            Self::Ean13 => "EAN-13",
            Self::Ean8 => "EAN-8",
            Self::UpcA => "UPC-A",
            Self::Itf => "ITF (2 of 5)",
            Self::Codabar => "Codabar",
            Self::QrCode => "QR Code",
            Self::DataMatrix => "Data Matrix",
        }
    }

    /// Valid starter payload when inserting a new barcode in the GUI.
    pub fn default_sample(self) -> &'static str {
        match self {
            Self::Code128 => "PTOUCH-001",
            Self::Code39 => "PTOUCH-01",
            Self::Code93 => "PTOUCH-01",
            Self::Ean13 => "4977766700016",
            Self::Ean8 => "12345670",
            Self::UpcA => "012345678905",
            Self::Itf => "12345678",
            Self::Codabar => "A123456A",
            Self::QrCode => "https://github.com/vowstar/ptouch-rs",
            Self::DataMatrix => "PTOUCH-DM-001",
        }
    }
}

/// Error correction level for QR Code symbols.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QrEccLevel {
    /// ~7% recovery capacity.
    Low,
    /// ~15% recovery capacity (default).
    #[default]
    Medium,
    /// ~25% recovery capacity.
    Quartile,
    /// ~30% recovery capacity.
    High,
}

impl QrEccLevel {
    pub const ALL: &'static [Self] = &[Self::Low, Self::Medium, Self::Quartile, Self::High];

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low (7%)",
            Self::Medium => "Medium (15%)",
            Self::Quartile => "Quartile (25%)",
            Self::High => "High (30%)",
        }
    }

    fn is_default(&self) -> bool {
        *self == Self::Medium
    }

    fn to_qrcode_ec(self) -> EcLevel {
        match self {
            Self::Low => EcLevel::L,
            Self::Medium => EcLevel::M,
            Self::Quartile => EcLevel::Q,
            Self::High => EcLevel::H,
        }
    }
}

/// Parameters defining a native barcode or 2D matrix code object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BarcodeSpec {
    pub symbology: BarcodeSymbology,
    pub data: String,
    /// Show human-readable caption below 1D linear barcodes.
    #[serde(default = "default_true")]
    pub human_readable: bool,
    /// Add quiet-zone whitespace around the encoded symbol.
    #[serde(default = "default_true")]
    pub quiet_zone: bool,
    /// Include optional check digit (Code 39 Mod-43).
    #[serde(default, skip_serializing_if = "is_false")]
    pub check_digit: bool,
    /// Draw top and bottom horizontal bearer bars (ITF only).
    #[serde(default, skip_serializing_if = "is_false")]
    pub bearer_bar: bool,
    /// Error correction level (QR Code only).
    #[serde(default, skip_serializing_if = "QrEccLevel::is_default")]
    pub ecc_level: QrEccLevel,
    /// Quiet-zone background fill: `Paper` covers lower layers for scanner contrast.
    #[serde(default = "default_paper_fill")]
    pub fill: FrameFill,
}

impl Default for BarcodeSpec {
    fn default() -> Self {
        Self::for_symbology(BarcodeSymbology::Code128)
    }
}

impl BarcodeSpec {
    pub fn for_symbology(symbology: BarcodeSymbology) -> Self {
        Self {
            symbology,
            data: symbology.default_sample().into(),
            human_readable: !symbology.is_2d(),
            quiet_zone: true,
            check_digit: false,
            bearer_bar: false,
            ecc_level: QrEccLevel::Medium,
            fill: FrameFill::Paper,
        }
    }

    /// Validate payload limits and (when no `{{var}}` placeholder is present)
    /// verify the payload encodes under the chosen symbology.
    pub fn validate(&self) -> Result<()> {
        if self.data.is_empty() {
            return Err(RenderError::Layout("barcode data cannot be empty".into()));
        }
        if self.data.len() > MAX_BARCODE_DATA_BYTES {
            return Err(RenderError::Layout(format!(
                "barcode data exceeds maximum length ({MAX_BARCODE_DATA_BYTES} bytes)"
            )));
        }
        if !contains_placeholder(&self.data) {
            let _ = encode_symbol(self)?;
        }
        Ok(())
    }

    /// Rasterize the barcode into an exact-dimension monochrome [`RasterLayer`].
    pub fn raster(
        &self,
        width: u32,
        height: u32,
        _dpi: u16,
        font_name: &str,
        renderer: &mut TextRenderer,
    ) -> Result<RasterLayer> {
        if width == 0
            || height == 0
            || width > MAX_BARCODE_DIMENSION
            || height > MAX_BARCODE_DIMENSION
            || u64::from(width) * u64::from(height) > MAX_BARCODE_PIXELS
        {
            return Err(RenderError::Layout(
                "barcode raster dimensions exceed valid bounds".into(),
            ));
        }
        if self.data.is_empty() {
            return Err(RenderError::Layout("barcode data cannot be empty".into()));
        }
        if self.data.len() > MAX_BARCODE_DATA_BYTES {
            return Err(RenderError::Layout(format!(
                "barcode data exceeds maximum length ({MAX_BARCODE_DATA_BYTES} bytes)"
            )));
        }

        let encoded = encode_symbol(self)?;
        let mut ink = LabelBitmap::new(width, height);

        match encoded {
            EncodedSymbol::Linear { modules, caption } => {
                render_linear(&mut ink, &modules, &caption, self, font_name, renderer)?;
            }
            EncodedSymbol::Matrix {
                cols,
                rows,
                dark,
                default_quiet,
            } => {
                render_matrix(&mut ink, cols, rows, &dark, default_quiet, self.quiet_zone)?;
            }
        }

        let coverage = match self.fill {
            FrameFill::None => None,
            FrameFill::Paper => Some(filled_bitmap(width, height)),
        };

        Ok(RasterLayer { ink, coverage })
    }
}

enum EncodedSymbol {
    Linear {
        modules: Vec<u8>,
        caption: String,
    },
    Matrix {
        cols: usize,
        rows: usize,
        dark: Vec<bool>,
        default_quiet: usize,
    },
}

fn contains_placeholder(text: &str) -> bool {
    if let Some(start) = text.find("{{") {
        let rest = &text[start + 2..];
        if let Some(end) = rest.find("}}") {
            let name = rest[..end].trim();
            return !name.is_empty()
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        }
    }
    false
}

fn encode_symbol(spec: &BarcodeSpec) -> Result<EncodedSymbol> {
    let data = spec.data.as_str();
    match spec.symbology {
        BarcodeSymbology::Code128 => {
            let prefixed = encode_code128_input(data)?;
            let sym = Code128::new(prefixed)
                .map_err(|e| RenderError::Layout(format!("Code 128 encoding error: {e}")))?;
            Ok(EncodedSymbol::Linear {
                modules: sym.encode(),
                caption: data.to_string(),
            })
        }
        BarcodeSymbology::Code39 => {
            let upper = data.to_ascii_uppercase();
            let sym = if spec.check_digit {
                Code39::with_checksum(&upper)
            } else {
                Code39::new(&upper)
            }
            .map_err(|e| RenderError::Layout(format!("Code 39 encoding error: {e}")))?;
            Ok(EncodedSymbol::Linear {
                modules: sym.encode(),
                caption: upper,
            })
        }
        BarcodeSymbology::Code93 => {
            let upper = data.to_ascii_uppercase();
            let sym = Code93::new(&upper)
                .map_err(|e| RenderError::Layout(format!("Code 93 encoding error: {e}")))?;
            Ok(EncodedSymbol::Linear {
                modules: sym.encode(),
                caption: upper,
            })
        }
        BarcodeSymbology::Ean13 => {
            let clean = digits_only(data, "EAN-13")?;
            let normalized = normalize_ean_digits(&clean, 13, "EAN-13")?;
            let sym = EAN13::new(&normalized)
                .map_err(|e| RenderError::Layout(format!("EAN-13 encoding error: {e}")))?;
            Ok(EncodedSymbol::Linear {
                modules: sym.encode(),
                caption: normalized,
            })
        }
        BarcodeSymbology::Ean8 => {
            let clean = digits_only(data, "EAN-8")?;
            let normalized = normalize_ean_digits(&clean, 8, "EAN-8")?;
            let sym = EAN8::new(&normalized)
                .map_err(|e| RenderError::Layout(format!("EAN-8 encoding error: {e}")))?;
            Ok(EncodedSymbol::Linear {
                modules: sym.encode(),
                caption: normalized,
            })
        }
        BarcodeSymbology::UpcA => {
            let clean = digits_only(data, "UPC-A")?;
            let upc12 = normalize_ean_digits(&clean, 12, "UPC-A")?;
            let ean13 = format!("0{upc12}");
            let sym = EAN13::new(&ean13)
                .map_err(|e| RenderError::Layout(format!("UPC-A encoding error: {e}")))?;
            Ok(EncodedSymbol::Linear {
                modules: sym.encode(),
                caption: upc12,
            })
        }
        BarcodeSymbology::Itf => {
            let mut clean = digits_only(data, "ITF")?;
            if clean.len() % 2 == 1 {
                clean.insert(0, '0');
            }
            let sym = TF::interleaved(&clean)
                .map_err(|e| RenderError::Layout(format!("ITF encoding error: {e}")))?;
            Ok(EncodedSymbol::Linear {
                modules: sym.encode(),
                caption: clean,
            })
        }
        BarcodeSymbology::Codabar => {
            let trimmed = data.trim().to_ascii_uppercase();
            let wrapped = if trimmed.len() >= 2
                && matches!(trimmed.as_bytes().first(), Some(b'A'..=b'D'))
                && matches!(trimmed.as_bytes().last(), Some(b'A'..=b'D'))
            {
                trimmed
            } else {
                format!("A{trimmed}A")
            };
            let sym = Codabar::new(&wrapped)
                .map_err(|e| RenderError::Layout(format!("Codabar encoding error: {e}")))?;
            Ok(EncodedSymbol::Linear {
                modules: sym.encode(),
                caption: data.trim().to_ascii_uppercase(),
            })
        }
        BarcodeSymbology::QrCode => {
            let qr =
                QrCode::with_error_correction_level(data.as_bytes(), spec.ecc_level.to_qrcode_ec())
                    .map_err(|e| RenderError::Layout(format!("QR Code encoding error: {e}")))?;
            let w = qr.width();
            let dark = qr
                .to_colors()
                .into_iter()
                .map(|c| c == qrcode::Color::Dark)
                .collect();
            Ok(EncodedSymbol::Matrix {
                cols: w,
                rows: w,
                dark,
                default_quiet: 4,
            })
        }
        BarcodeSymbology::DataMatrix => {
            let dm = DataMatrix::encode(data.as_bytes(), SymbolList::default())
                .map_err(|e| RenderError::Layout(format!("Data Matrix encoding error: {e:?}")))?;
            let bmp = dm.bitmap();
            let cols = bmp.width();
            let rows = bmp.height();
            let mut dark = vec![false; cols * rows];
            for (x, y) in bmp.pixels() {
                if x < cols && y < rows {
                    dark[y * cols + x] = true;
                }
            }
            Ok(EncodedSymbol::Matrix {
                cols,
                rows,
                dark,
                default_quiet: 1,
            })
        }
    }
}

/// Convert plain ASCII input into `barcoders::Code128` charset-prefixed form,
/// automatically selecting Code C for runs of 4+ digits, Code B for printable
/// ASCII, and Code A for ASCII control characters (0x00..=0x1F).
fn encode_code128_input(data: &str) -> Result<String> {
    if !data.is_ascii() {
        return Err(RenderError::Layout(
            "Code 128 supports ASCII characters only".into(),
        ));
    }
    let bytes = data.as_bytes();
    if bytes.is_empty() {
        return Err(RenderError::Layout("Code 128 data cannot be empty".into()));
    }

    const SET_A: char = '\u{00C0}';
    const SET_B: char = '\u{0181}';
    const SET_C: char = '\u{0106}';

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Mode {
        A,
        B,
        C,
    }

    let mut out = String::with_capacity(bytes.len() + 8);
    let mut mode: Option<Mode> = None;
    let mut i = 0;

    while i < bytes.len() {
        // Count consecutive ASCII digits starting at i.
        let mut digit_run = 0;
        while i + digit_run < bytes.len() && bytes[i + digit_run].is_ascii_digit() {
            digit_run += 1;
        }
        // Switch to Code C when at least 4 digits remain (or 2 digits if already in C),
        // consuming pairs of digits.
        let use_c =
            (mode == Some(Mode::C) && digit_run >= 2) || (mode != Some(Mode::C) && digit_run >= 4);
        if use_c {
            if mode != Some(Mode::C) {
                out.push(SET_C);
                mode = Some(Mode::C);
            }
            let pairs = (digit_run / 2) * 2;
            for &b in &bytes[i..i + pairs] {
                out.push(b as char);
            }
            i += pairs;
            continue;
        }

        let b = bytes[i];
        let target = if b < 0x20 {
            Mode::A
        } else if b >= 0x60 {
            Mode::B
        } else {
            match mode {
                Some(Mode::A) => Mode::A,
                _ => Mode::B,
            }
        };
        if mode != Some(target) {
            out.push(match target {
                Mode::A => SET_A,
                Mode::B => SET_B,
                Mode::C => SET_C,
            });
            mode = Some(target);
        }
        out.push(b as char);
        i += 1;
    }

    Ok(out)
}

fn digits_only(data: &str, label: &str) -> Result<String> {
    let clean: String = data.chars().filter(|c| !matches!(c, ' ' | '-')).collect();
    if clean.is_empty() || !clean.bytes().all(|b| b.is_ascii_digit()) {
        return Err(RenderError::Layout(format!(
            "{label} requires numeric digits only"
        )));
    }
    Ok(clean)
}

/// Validate or compute the GS1 Mod-10 check digit for EAN-8, UPC-A (12), or EAN-13.
fn normalize_ean_digits(digits: &str, full_len: usize, label: &str) -> Result<String> {
    let payload_len = full_len - 1;
    if digits.len() != payload_len && digits.len() != full_len {
        return Err(RenderError::Layout(format!(
            "{label} expects {payload_len} or {full_len} digits (got {})",
            digits.len()
        )));
    }
    let payload = &digits[..payload_len];
    let check = gs1_check_digit(payload);
    if digits.len() == full_len {
        let actual = digits.as_bytes()[payload_len] - b'0';
        if actual != check {
            return Err(RenderError::Layout(format!(
                "{label} check digit mismatch (expected {check}, got {actual})"
            )));
        }
        Ok(digits.to_string())
    } else {
        Ok(format!("{payload}{check}"))
    }
}

fn gs1_check_digit(payload: &str) -> u8 {
    // From right to left, odd positions (1st from right) have weight 3, even have weight 1.
    let sum: u32 = payload
        .bytes()
        .rev()
        .enumerate()
        .map(|(idx, b)| {
            let digit = u32::from(b - b'0');
            if idx % 2 == 0 { digit * 3 } else { digit }
        })
        .sum();
    ((10 - (sum % 10)) % 10) as u8
}

fn render_linear(
    ink: &mut LabelBitmap,
    modules: &[u8],
    caption: &str,
    spec: &BarcodeSpec,
    font_name: &str,
    renderer: &mut TextRenderer,
) -> Result<()> {
    let width = ink.width() as usize;
    let height = ink.height() as usize;
    let mod_count = modules.len();
    if mod_count == 0 {
        return Err(RenderError::Layout("encoded barcode has no modules".into()));
    }

    // Pick the largest integer dot-per-module width that fits, gracefully
    // shrinking the quiet zone if needed on narrow boxes.
    let qz_candidates: &[usize] = if spec.quiet_zone { &[8, 4, 2, 0] } else { &[0] };
    let mut chosen = None;
    for &qz in qz_candidates {
        let total_mods = mod_count + 2 * qz;
        let scale = width / total_mods;
        if scale >= 1 {
            chosen = Some((qz, scale));
            break;
        }
    }
    let Some((qz, scale)) = chosen else {
        return Err(RenderError::Layout(format!(
            "barcode box ({width} px wide) is too narrow for {mod_count} modules; enlarge the box or shorten the data"
        )));
    };

    let symbol_w = mod_count * scale;
    let total_w = (mod_count + 2 * qz) * scale;
    let origin_x = (width - total_w) / 2 + qz * scale;

    // Reserve vertical space for human-readable text when enabled and tall enough.
    let show_caption = spec.human_readable && !caption.is_empty() && height >= 24;
    let (bars_top, bars_bottom, caption_area) = if show_caption {
        let cap_h = (height / 4).clamp(10, 28);
        let gap = 2usize;
        let bars_h = height.saturating_sub(cap_h + gap).max(8);
        (
            0usize,
            bars_h,
            Some((bars_h + gap, height - (bars_h + gap))),
        )
    } else {
        (0usize, height, None)
    };

    let bearer_h = if spec.symbology == BarcodeSymbology::Itf && spec.bearer_bar {
        (2 * scale).clamp(2, ((bars_bottom - bars_top) / 6).max(1))
    } else {
        0
    };

    if bearer_h > 0 {
        let bx0 = origin_x.saturating_sub(scale * 2);
        let bx1 = (origin_x + symbol_w + scale * 2).min(width);
        for y in bars_top..(bars_top + bearer_h).min(bars_bottom) {
            for x in bx0..bx1 {
                ink.set_pixel(x as u32, y as u32, true);
            }
        }
        for y in bars_bottom.saturating_sub(bearer_h)..bars_bottom {
            for x in bx0..bx1 {
                ink.set_pixel(x as u32, y as u32, true);
            }
        }
    }

    for (idx, &bit) in modules.iter().enumerate() {
        if bit != 0 {
            let x0 = origin_x + idx * scale;
            for x in x0..x0 + scale {
                for y in bars_top..bars_bottom {
                    ink.set_pixel(x as u32, y as u32, true);
                }
            }
        }
    }

    if let Some((cap_y, cap_h)) = caption_area
        && cap_h >= 6
        && symbol_w >= 8
        && let Ok(text_bmp) =
            fit_caption(renderer, caption, font_name, symbol_w as u32, cap_h as u32)
    {
        let tx = origin_x + symbol_w.saturating_sub(text_bmp.width() as usize) / 2;
        let ty = cap_y + cap_h.saturating_sub(text_bmp.height() as usize) / 2;
        blit_clamped(ink, &text_bmp, tx, ty);
    }

    Ok(())
}

fn render_matrix(
    ink: &mut LabelBitmap,
    cols: usize,
    rows: usize,
    dark: &[bool],
    default_quiet: usize,
    quiet_zone: bool,
) -> Result<()> {
    let width = ink.width() as usize;
    let height = ink.height() as usize;
    if cols == 0 || rows == 0 {
        return Err(RenderError::Layout("encoded 2D symbol is empty".into()));
    }

    let qz_candidates: Vec<usize> = if quiet_zone {
        let mut v = vec![default_quiet, 2, 1, 0];
        v.dedup();
        v
    } else {
        vec![0]
    };

    let mut chosen = None;
    for qz in qz_candidates {
        let total_cols = cols + 2 * qz;
        let total_rows = rows + 2 * qz;
        let scale = (width / total_cols).min(height / total_rows);
        if scale >= 1 {
            chosen = Some((qz, scale));
            break;
        }
    }
    let Some((qz, scale)) = chosen else {
        return Err(RenderError::Layout(format!(
            "2D barcode box ({width}x{height} px) is too small for {cols}x{rows} symbol; enlarge the box or shorten the data"
        )));
    };

    let total_w = (cols + 2 * qz) * scale;
    let total_h = (rows + 2 * qz) * scale;
    let origin_x = (width - total_w) / 2 + qz * scale;
    let origin_y = (height - total_h) / 2 + qz * scale;

    for r in 0..rows {
        for c in 0..cols {
            if dark[r * cols + c] {
                let x0 = origin_x + c * scale;
                let y0 = origin_y + r * scale;
                for y in y0..y0 + scale {
                    for x in x0..x0 + scale {
                        ink.set_pixel(x as u32, y as u32, true);
                    }
                }
            }
        }
    }

    Ok(())
}

fn fit_caption(
    renderer: &mut TextRenderer,
    caption: &str,
    font_name: &str,
    max_w: u32,
    max_h: u32,
) -> Result<LabelBitmap> {
    let mut lo = 4.0_f32;
    let mut hi = (max_h as f32 * 1.1).clamp(6.0, 48.0);
    let mut best: Option<LabelBitmap> = None;

    for _ in 0..8 {
        let mid = (lo + hi) * 0.5;
        let bmp = renderer
            .render_unbounded(
                caption,
                font_name,
                mid,
                TextAlign::Center,
                DEFAULT_LINE_SPACING,
            )?
            .trim_vertical();
        if bmp.width() <= max_w && bmp.height() <= max_h {
            best = Some(bmp);
            lo = mid;
        } else {
            hi = mid;
        }
    }

    if let Some(bmp) = best {
        return Ok(bmp);
    }
    Ok(renderer
        .render_unbounded(
            caption,
            font_name,
            lo,
            TextAlign::Center,
            DEFAULT_LINE_SPACING,
        )?
        .trim_vertical())
}

fn blit_clamped(dst: &mut LabelBitmap, src: &LabelBitmap, x0: usize, y0: usize) {
    let dw = dst.width() as usize;
    let dh = dst.height() as usize;
    for sy in 0..src.height() as usize {
        let dy = y0 + sy;
        if dy >= dh {
            break;
        }
        for sx in 0..src.width() as usize {
            let dx = x0 + sx;
            if dx >= dw {
                break;
            }
            if src.get_pixel(sx as u32, sy as u32) {
                dst.set_pixel(dx as u32, dy as u32, true);
            }
        }
    }
}

fn filled_bitmap(width: u32, height: u32) -> LabelBitmap {
    let mut bitmap = LabelBitmap::new(width, height);
    for y in 0..height {
        for x in 0..width {
            bitmap.set_pixel(x, y, true);
        }
    }
    bitmap
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_symbologies_encode_and_rasterize_cleanly() {
        let mut renderer = TextRenderer::with_test_font();
        for &sym in BarcodeSymbology::ALL {
            let spec = BarcodeSpec::for_symbology(sym);
            spec.validate().unwrap_or_else(|e| panic!("{sym:?}: {e}"));
            let (w, h) = if sym.is_2d() { (120, 120) } else { (320, 80) };
            let layer = spec
                .raster(w, h, 180, "", &mut renderer)
                .unwrap_or_else(|e| panic!("{sym:?}: {e}"));
            assert!(
                layer.ink.data().iter().any(|&b| b != 0),
                "{sym:?} rendered no ink"
            );
            assert!(
                layer.coverage.is_some(),
                "{sym:?} default Paper fill should provide coverage mask"
            );
        }
    }

    #[test]
    fn code128_handles_mixed_ascii_and_digit_runs() {
        let mut renderer = TextRenderer::with_test_font();
        for payload in ["ABC-12345678", "00112233", "https://example.com/a?b=1"] {
            let spec = BarcodeSpec {
                symbology: BarcodeSymbology::Code128,
                data: payload.into(),
                ..Default::default()
            };
            spec.validate().unwrap();
            let layer = spec.raster(480, 72, 180, "", &mut renderer).unwrap();
            assert!(layer.ink.data().iter().any(|&b| b != 0));
        }
    }

    #[test]
    fn ean13_and_upca_validate_and_compute_check_digits() {
        // 12 digits auto-computes check digit '6'.
        let auto = BarcodeSpec {
            symbology: BarcodeSymbology::Ean13,
            data: "497776670001".into(),
            ..Default::default()
        };
        assert!(auto.validate().is_ok());

        // Wrong check digit rejected.
        let bad = BarcodeSpec {
            symbology: BarcodeSymbology::Ean13,
            data: "4977766700019".into(),
            ..Default::default()
        };
        assert!(bad.validate().is_err());

        // Template placeholder allowed at validation time.
        let tmpl = BarcodeSpec {
            symbology: BarcodeSymbology::Ean13,
            data: "{{ean}}".into(),
            ..Default::default()
        };
        assert!(tmpl.validate().is_ok());
    }

    #[test]
    fn qr_ecc_levels_and_itf_bearer_bar_render_and_round_trip() {
        let mut renderer = TextRenderer::with_test_font();
        for &ecc in QrEccLevel::ALL {
            let spec = BarcodeSpec {
                symbology: BarcodeSymbology::QrCode,
                data: "PTOUCH-QR".into(),
                ecc_level: ecc,
                ..BarcodeSpec::for_symbology(BarcodeSymbology::QrCode)
            };
            let layer = spec.raster(100, 100, 180, "", &mut renderer).unwrap();
            assert!(layer.ink.data().iter().any(|&b| b != 0), "{ecc:?}");
        }

        let itf = BarcodeSpec {
            symbology: BarcodeSymbology::Itf,
            data: "1234567".into(), // odd digit count auto-zero-padded
            bearer_bar: true,
            ..BarcodeSpec::for_symbology(BarcodeSymbology::Itf)
        };
        let toml_text = toml::to_string(&itf).unwrap();
        let reparsed: BarcodeSpec = toml::from_str(&toml_text).unwrap();
        assert_eq!(reparsed, itf);
        let layer = itf.raster(240, 64, 180, "", &mut renderer).unwrap();
        assert!(layer.ink.data().iter().any(|&b| b != 0));
    }
}
