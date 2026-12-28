// SPDX-License-Identifier: GPL-3.0-or-later

//! Editable labels built from native ptouch-render objects.

use std::io::Cursor;

use serde::{Deserialize, Serialize};

use ptouch_core::tape;

use crate::barcode::{BarcodeSpec, BarcodeSymbology, QrEccLevel};
use crate::document::{
    ContentBox, DOCUMENT_VERSION, LabelDocument, LabelElement, LabelObject, ObjectContent,
    PositionMode, TextBox, VerticalAlign,
};
use crate::frame::{FrameFill, FrameKind, FrameStyle};
use crate::icons::find_icon;
use crate::image_loader::{ImageToneOptions, load_layer_from_reader};
use crate::object_layout::{
    LayoutOptions, Placement, WidthSizing, resolve as resolve_object_layout,
};
use crate::shape::{ShapeFill, ShapeKind, ShapeStyle};
use crate::stroke::{PatternKind, StrokePattern};
use crate::studio_project::{LoadedTrack, MIN_MANUAL_WIDTH_MM};
use crate::styled_text::{StyleSpan, TextStyle};
use crate::text::{DEFAULT_LINE_SPACING, TextAlign, TextEffect, TextRenderer};

/// Standard port-pitch presets for patch panels, DIN rail breakers, and terminal blocks.
#[derive(Debug, Clone, Copy)]
pub struct PortPitchPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub pitch_mm: f64,
    pub default_prefix: &'static str,
    pub default_count: usize,
}

pub const PORT_PITCH_PRESETS: &[PortPitchPreset] = &[
    PortPitchPreset {
        id: "rj45_patch",
        label: "RJ45 Patch Panel (13.8 mm)",
        pitch_mm: 13.8,
        default_prefix: "P",
        default_count: 12,
    },
    PortPitchPreset {
        id: "keystone_panel",
        label: "Keystone Rack Panel (15.8 mm)",
        pitch_mm: 15.8,
        default_prefix: "K",
        default_count: 8,
    },
    PortPitchPreset {
        id: "din_rail",
        label: "DIN Rail Breaker 1-Pole (18.0 mm)",
        pitch_mm: 18.0,
        default_prefix: "CB",
        default_count: 8,
    },
    PortPitchPreset {
        id: "terminal_508",
        label: "Terminal Block (5.08 mm)",
        pitch_mm: 5.08,
        default_prefix: "",
        default_count: 12,
    },
    PortPitchPreset {
        id: "terminal_762",
        label: "Terminal Block (7.62 mm)",
        pitch_mm: 7.62,
        default_prefix: "T",
        default_count: 8,
    },
    PortPitchPreset {
        id: "terminal_10",
        label: "Barrier Strip / 10 mm Block",
        pitch_mm: 10.0,
        default_prefix: "TB",
        default_count: 8,
    },
];

/// Escape special characters per the ZXing Wi-Fi QR Code specification.
fn escape_wifi_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(ch, '\\' | ';' | ',' | '"' | ':') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// Format a standard scannable Wi-Fi QR code payload (`WIFI:T:WPA;S:...;P:...;;`).
pub fn wifi_qr_payload(ssid: &str, password: &str, security: &str, hidden: bool) -> String {
    let upper = security.trim().to_ascii_uppercase();
    let sec = match upper.as_str() {
        "" | "WPA" | "WPA2" | "WPA3" | "WPA/WPA2" => "WPA",
        "WEP" => "WEP",
        "NONE" | "OPEN" | "NOPASS" => "nopass",
        other => other,
    };
    let s = escape_wifi_field(ssid);
    let p = escape_wifi_field(password);
    let mut payload = format!("WIFI:T:{sec};S:{s};");
    if sec != "nopass" && !p.is_empty() {
        payload.push_str(&format!("P:{p};"));
    }
    if hidden {
        payload.push_str("H:true;");
    }
    payload.push(';');
    payload
}

/// Format a standard vCard 3.0 QR code payload.
pub fn vcard_qr_payload(
    name: &str,
    org: Option<&str>,
    phone: Option<&str>,
    email: Option<&str>,
    url: Option<&str>,
) -> String {
    let mut lines = vec![
        "BEGIN:VCARD".to_string(),
        "VERSION:3.0".to_string(),
        format!("FN:{}", name.trim()),
    ];
    if let Some(o) = org.map(str::trim).filter(|s| !s.is_empty()) {
        lines.push(format!("ORG:{o}"));
    }
    if let Some(p) = phone.map(str::trim).filter(|s| !s.is_empty()) {
        lines.push(format!("TEL:{p}"));
    }
    if let Some(e) = email.map(str::trim).filter(|s| !s.is_empty()) {
        lines.push(format!("EMAIL:{e}"));
    }
    if let Some(u) = url.map(str::trim).filter(|s| !s.is_empty()) {
        lines.push(format!("URL:{u}"));
    }
    lines.push("END:VCARD".to_string());
    lines.join("\n")
}

/// Parse a flexible symbology string into [`BarcodeSymbology`].
pub fn parse_symbology(s: &str) -> Option<BarcodeSymbology> {
    match s
        .trim()
        .to_ascii_lowercase()
        .replace(['-', ' '], "_")
        .as_str()
    {
        "qr" | "qr_code" | "qrcode" => Some(BarcodeSymbology::QrCode),
        "dm" | "datamatrix" | "data_matrix" => Some(BarcodeSymbology::DataMatrix),
        "code128" | "code_128" | "c128" => Some(BarcodeSymbology::Code128),
        "code39" | "code_39" | "c39" => Some(BarcodeSymbology::Code39),
        "code93" | "code_93" | "c93" => Some(BarcodeSymbology::Code93),
        "ean13" | "ean_13" => Some(BarcodeSymbology::Ean13),
        "ean8" | "ean_8" => Some(BarcodeSymbology::Ean8),
        "upca" | "upc_a" | "upc" => Some(BarcodeSymbology::UpcA),
        "itf" | "itf14" | "i2of5" | "2of5" => Some(BarcodeSymbology::Itf),
        "codabar" => Some(BarcodeSymbology::Codabar),
        _ => None,
    }
}

/// Parse a flexible QR error correction level string.
pub fn parse_qr_ecc(s: &str) -> QrEccLevel {
    match s.trim().to_ascii_lowercase().as_str() {
        "l" | "low" => QrEccLevel::Low,
        "q" | "quartile" => QrEccLevel::Quartile,
        "h" | "high" => QrEccLevel::High,
        _ => QrEccLevel::Medium,
    }
}

/// Parse a flexible frame style string into [`FrameKind`].
pub fn parse_frame_kind(s: &str) -> Option<FrameKind> {
    match s
        .trim()
        .to_ascii_lowercase()
        .replace(['-', ' '], "_")
        .as_str()
    {
        "" | "none" => None,
        "simple" | "solid" | "box" | "rect" => Some(FrameKind::Simple),
        "double" => Some(FrameKind::Double),
        "thick_thin" | "thickthin" | "heavy" => Some(FrameKind::ThickThin),
        "rounded" | "round" => Some(FrameKind::Rounded),
        "chamfered" | "bevel" => Some(FrameKind::Chamfered),
        "notched" | "notch" => Some(FrameKind::Notched),
        "brackets" | "bracket" => Some(FrameKind::Brackets),
        "stitched" | "stitch" | "dashed" => Some(FrameKind::Stitched),
        "corner_stars" | "stars" => Some(FrameKind::CornerStars),
        "corner_diamonds" | "diamonds" => Some(FrameKind::CornerDiamonds),
        "corner_scrolls" | "scrolls" => Some(FrameKind::CornerScrolls),
        "pearl_border" | "pearl" | "dotted" => Some(FrameKind::PearlBorder),
        "scalloped" => Some(FrameKind::Scalloped),
        "badge" | "plaque" => Some(FrameKind::Badge),
        _ => None,
    }
}

/// Compute printable height in mm for a tape width & DPI.
pub fn printable_height_mm(tape_width_mm: u8, dpi: u16) -> (u32, f64) {
    let tape_px = tape::find_tape(tape_width_mm, dpi)
        .map(|t| u32::from(t.pixels))
        .unwrap_or(128);
    let h_mm = f64::from(tape_px) * 25.4 / f64::from(dpi.max(90));
    (tape_px, h_mm)
}

fn fixed_layout() -> LayoutOptions {
    LayoutOptions {
        placement: Placement::Free,
        width: WidthSizing::Fixed,
        constrain: true,
        padding_mm: 0.0,
    }
}

/// Create a full-label transparent procedural frame placed at `(x_mm, y_mm)`.
pub fn make_outer_frame_object(
    kind: FrameKind,
    x_mm: f64,
    y_mm: f64,
    width_mm: f64,
    height_mm: f64,
    stroke_width_mm: f64,
) -> LabelObject {
    let frame = TextBox {
        position: PositionMode::Absolute,
        x_mm,
        y_mm,
        width_mm: width_mm.max(4.0),
        height_mm: height_mm.max(3.0),
        gap_mm: 0.0,
        vertical_align: VerticalAlign::Center,
    };
    let mut obj = LabelObject::text("", frame);
    obj.layout = Some(fixed_layout());
    obj.content_box = Some(ContentBox {
        width_mm: obj.frame.width_mm,
        height_mm: obj.frame.height_mm,
        offset_x_mm: 0.0,
        offset_y_mm: 0.0,
    });
    obj.content = ObjectContent::Frame {
        style: FrameStyle {
            kind,
            fill: FrameFill::None,
            stroke_width_mm: stroke_width_mm.clamp(0.15, 2.0),
            corner_size_mm: (height_mm * 0.16).clamp(1.0, 4.0),
        },
    };
    obj
}

/// Create a native barcode/QR object with exact physical frame dimensions.
pub fn make_barcode_object(
    spec: BarcodeSpec,
    x_mm: f64,
    y_mm: f64,
    width_mm: f64,
    height_mm: f64,
) -> Result<LabelObject, String> {
    spec.validate()
        .map_err(|e| format!("Invalid {} payload: {e}", spec.symbology.label()))?;
    let frame = TextBox {
        position: PositionMode::Absolute,
        x_mm,
        y_mm,
        width_mm,
        height_mm,
        gap_mm: 0.0,
        vertical_align: VerticalAlign::Center,
    };
    let mut obj = LabelObject::text("", frame);
    obj.layout = Some(fixed_layout());
    obj.content_box = Some(ContentBox {
        width_mm: obj.frame.width_mm,
        height_mm: obj.frame.height_mm,
        offset_x_mm: 0.0,
        offset_y_mm: 0.0,
    });
    obj.content = ObjectContent::Barcode {
        spec: Box::new(spec),
    };
    Ok(obj)
}

/// Create a crisp solid vertical divider rule (exact width, zero rotation drift).
pub fn make_vertical_rule(x_mm: f64, y_mm: f64, height_mm: f64, thickness_mm: f64) -> LabelObject {
    let t = thickness_mm.clamp(0.15, 2.0);
    let frame = TextBox {
        position: PositionMode::Absolute,
        x_mm: (x_mm - t * 0.5).max(0.0),
        y_mm,
        width_mm: t,
        height_mm: height_mm.max(1.0),
        gap_mm: 0.0,
        vertical_align: VerticalAlign::Center,
    };
    let mut obj = LabelObject::text("", frame);
    obj.layout = Some(fixed_layout());
    obj.content_box = Some(ContentBox {
        width_mm: t,
        height_mm: obj.frame.height_mm,
        offset_x_mm: 0.0,
        offset_y_mm: 0.0,
    });
    obj.content = ObjectContent::Shape {
        style: ShapeStyle {
            kind: ShapeKind::Rectangle,
            fill: ShapeFill::Ink,
            stroke_width_mm: 0.0,
            pattern: StrokePattern::default(),
        },
    };
    obj
}

/// Create a crisp dashed vertical fold/cut guide line.
pub fn make_dashed_vertical_guide(x_mm: f64, y_mm: f64, height_mm: f64) -> LabelObject {
    let t = 0.35;
    let frame = TextBox {
        position: PositionMode::Absolute,
        x_mm: (x_mm - t * 0.5).max(0.0),
        y_mm,
        width_mm: t,
        height_mm: height_mm.max(1.0),
        gap_mm: 0.0,
        vertical_align: VerticalAlign::Center,
    };
    let mut obj = LabelObject::text("", frame);
    obj.layout = Some(fixed_layout());
    obj.content_box = Some(ContentBox {
        width_mm: t,
        height_mm: obj.frame.height_mm,
        offset_x_mm: 0.0,
        offset_y_mm: 0.0,
    });
    obj.content = ObjectContent::Shape {
        style: ShapeStyle {
            kind: ShapeKind::Rectangle,
            fill: ShapeFill::None,
            stroke_width_mm: t,
            pattern: StrokePattern {
                kind: PatternKind::Dashed,
                dash_mm: 1.5,
                gap_mm: 1.2,
            },
        },
    };
    obj
}

/// Create a crisp horizontal hairline divider rule.
pub fn make_horizontal_rule(x_mm: f64, y_mm: f64, width_mm: f64, thickness_mm: f64) -> LabelObject {
    let t = thickness_mm.clamp(0.15, 2.0);
    let frame = TextBox {
        position: PositionMode::Absolute,
        x_mm,
        y_mm: (y_mm - t * 0.5).max(0.0),
        width_mm: width_mm.max(1.0),
        height_mm: t,
        gap_mm: 0.0,
        vertical_align: VerticalAlign::Center,
    };
    let mut obj = LabelObject::text("", frame);
    obj.layout = Some(fixed_layout());
    obj.content_box = Some(ContentBox {
        width_mm: obj.frame.width_mm,
        height_mm: t,
        offset_x_mm: 0.0,
        offset_y_mm: 0.0,
    });
    obj.content = ObjectContent::Line {
        pattern: StrokePattern::default(),
    };
    obj
}

/// Create a built-in monochrome SVG icon object scaled to `height_mm`.
pub fn make_icon_object(
    icon_id: &str,
    x_mm: f64,
    y_mm: f64,
    height_mm: f64,
    dpi: u16,
) -> Result<(LabelObject, f64), String> {
    let icon = find_icon(icon_id).ok_or_else(|| format!("Unknown built-in icon_id '{icon_id}'"))?;
    let bytes = icon.to_svg().into_bytes();
    let tone = ImageToneOptions::default();
    let opts = tone.to_load_options(None);
    let layer = load_layer_from_reader(Cursor::new(&bytes), &opts)
        .map_err(|e| format!("Icon decode failed: {e}"))?;
    let aspect = f64::from(layer.ink.width()) / f64::from(layer.ink.height().max(1));
    let min_px_mm = 25.4 / f64::from(dpi.max(90));
    let h = height_mm.max(min_px_mm);
    let w = (h * aspect).max(min_px_mm);
    let frame = TextBox {
        position: PositionMode::Absolute,
        x_mm,
        y_mm,
        width_mm: w,
        height_mm: h,
        gap_mm: 0.0,
        vertical_align: VerticalAlign::Center,
    };
    let mut obj = LabelObject::text("", frame);
    obj.content = ObjectContent::Image {
        path: None,
        image_data: bytes,
        bitmap: Some(layer.ink),
        preserve_alpha: true,
        coverage: layer.coverage.map(Box::new),
        tone,
    };
    obj.content_box = Some(ContentBox {
        width_mm: w,
        height_mm: h,
        offset_x_mm: 0.0,
        offset_y_mm: 0.0,
    });
    obj.layout = Some(LayoutOptions::default());
    Ok((obj, w))
}

/// Build and auto-measure a text object that fits cleanly inside `max_w_mm` × `target_h_mm`.
fn make_fitted_text(
    text: &str,
    bold: bool,
    align: TextAlign,
    target_h_mm: f64,
    max_w_mm: Option<f64>,
    doc: &LabelDocument,
    renderer: &mut TextRenderer,
) -> Result<(LabelObject, f64, f64), String> {
    let build = |h: f64, renderer: &mut TextRenderer| -> Result<(LabelObject, f64, f64), String> {
        let mut styles = Vec::new();
        let char_count = text.chars().count();
        if bold && char_count > 0 {
            styles.push(StyleSpan {
                start: 0,
                end: char_count,
                style: TextStyle {
                    bold: true,
                    italic: false,
                    underline: false,
                    strikethrough: false,
                    font_name: None,
                    font_size: None,
                },
            });
        }
        let frame = TextBox {
            position: PositionMode::Absolute,
            x_mm: 0.0,
            y_mm: 0.0,
            width_mm: 20.0,
            height_mm: h,
            gap_mm: 0.0,
            vertical_align: VerticalAlign::Center,
        };
        let mut obj = LabelObject {
            frame,
            content_box: Some(ContentBox {
                width_mm: 20.0,
                height_mm: h,
                offset_x_mm: 0.0,
                offset_y_mm: 0.0,
            }),
            layout: Some(LayoutOptions::default()),
            sequence: None,
            scene: None,
            rotation: 0.0,
            flip_h: false,
            flip_v: false,
            border: None,
            content: ObjectContent::Text {
                content: text.to_string(),
                font_size: None,
                align,
                styles,
                line_spacing: DEFAULT_LINE_SPACING,
                vertical: false,
                effect: TextEffect::default(),
            },
        };
        let mut probe = doc.clone();
        probe.elements = vec![LabelElement::Object(obj.clone())];
        resolve_object_layout(&mut probe, renderer)
            .map_err(|e| format!("Template text layout failed: {e}"))?;
        if let Some(LabelElement::Object(resolved)) = probe.elements.into_iter().next() {
            obj = resolved;
        }
        let w = obj.frame.width_mm.max(2.0);
        let rh = obj.frame.height_mm;
        Ok((obj, w, rh))
    };

    let (mut obj, mut w, mut rh) = build(target_h_mm, renderer)?;
    if let Some(limit) = max_w_mm
        && w > limit
        && limit >= 3.0
    {
        let scale = (limit / w) * 0.94;
        let shrunk_h = (target_h_mm * scale).max(target_h_mm.min(2.0));
        let (o2, w2, h2) = build(shrunk_h, renderer)?;
        obj = o2;
        w = w2;
        rh = h2;
    }
    Ok((obj, w, rh))
}

fn default_font() -> String {
    "DejaVuSans".to_string()
}
fn default_true() -> bool {
    true
}
fn default_wpa() -> String {
    "WPA".to_string()
}
fn default_one() -> usize {
    1
}
fn default_three() -> usize {
    3
}
fn default_four() -> usize {
    4
}
fn default_wing_mm() -> f64 {
    28.0
}
fn default_tail_gap_mm() -> f64 {
    8.0
}
fn default_wrap_width_mm() -> f64 {
    36.0
}

/// Declarative industry-standard label & identifier tag templates.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "template", rename_all = "snake_case")]
pub enum LabelTemplate {
    /// Scannable Wi-Fi network QR card (`WIFI:T:WPA;S:...;P:...;;`).
    WifiQr {
        ssid: String,
        #[serde(default)]
        password: String,
        #[serde(default = "default_wpa")]
        security: String,
        #[serde(default)]
        hidden: bool,
        #[serde(default)]
        title: Option<String>,
        #[serde(default = "default_true")]
        show_password: bool,
        #[serde(default)]
        frame: Option<String>,
        #[serde(default = "default_font")]
        font_name: String,
    },
    /// IT / Lab / Equipment Asset Tag with scannable 1D or 2D barcode.
    AssetTag {
        #[serde(default)]
        header: Option<String>,
        /// Fixed ID (when `count == 1`) or prefix when `count > 1` (e.g. `"ASSET-"`).
        asset_id: String,
        #[serde(default)]
        subtitle: Option<String>,
        /// `"code128"`, `"data_matrix"`, `"qr_code"`, `"code39"`, etc.
        #[serde(default)]
        symbology: Option<String>,
        #[serde(default)]
        frame: Option<String>,
        #[serde(default = "default_one")]
        count: usize,
        #[serde(default = "default_one")]
        start: usize,
        #[serde(default = "default_three")]
        pad_digits: usize,
        #[serde(default = "default_font")]
        font_name: String,
    },
    /// TIA-606-C fold-over cable flag (`[Left Wing] |fold| [Right Wing]`).
    CableFlag {
        left_text: String,
        /// Optional right-wing text; defaults to `left_text` so both sides match.
        #[serde(default)]
        right_text: Option<String>,
        #[serde(default = "default_wing_mm")]
        wing_width_mm: f64,
        #[serde(default = "default_tail_gap_mm")]
        tail_gap_mm: f64,
        #[serde(default = "default_true")]
        fold_guide: bool,
        #[serde(default)]
        frame: Option<String>,
        #[serde(default = "default_font")]
        font_name: String,
    },
    /// Self-laminating 360° wire/cable wrap (repeated stacked text lines).
    CableWrap {
        text: String,
        #[serde(default = "default_four")]
        repeats: usize,
        #[serde(default = "default_wrap_width_mm")]
        width_mm: f64,
        #[serde(default = "default_true")]
        dividers: bool,
        #[serde(default = "default_font")]
        font_name: String,
    },
    /// Exact millimeter pitch strip for RJ45 patch panels, DIN rail breakers, or terminal blocks.
    PortStrip {
        #[serde(default)]
        preset: Option<String>,
        #[serde(default)]
        pitch_mm: Option<f64>,
        #[serde(default = "default_four")]
        count: usize,
        #[serde(default = "default_one")]
        start: usize,
        #[serde(default)]
        pad_digits: usize,
        #[serde(default)]
        prefix: String,
        #[serde(default)]
        suffix: String,
        #[serde(default)]
        custom_labels: Vec<String>,
        #[serde(default = "default_true")]
        dividers: bool,
        #[serde(default = "default_true")]
        outer_frame: bool,
        #[serde(default = "default_font")]
        font_name: String,
    },
    /// Editable warning sign. No standards compliance is implied.
    SafetyTag {
        /// `"DANGER"`, `"WARNING"`, `"CAUTION"`, `"NOTICE"`, `"LOCKOUT"`.
        signal_word: String,
        message: String,
        #[serde(default)]
        icon_id: Option<String>,
        #[serde(default)]
        frame: Option<String>,
        #[serde(default = "default_font")]
        font_name: String,
    },
    /// Electronics / SMD component & hardware parts bin label with optional DataMatrix/QR.
    ComponentBin {
        value: String,
        #[serde(default)]
        details: Option<String>,
        #[serde(default)]
        barcode_data: Option<String>,
        #[serde(default)]
        symbology: Option<String>,
        #[serde(default)]
        icon_id: Option<String>,
        #[serde(default)]
        frame: Option<String>,
        #[serde(default = "default_font")]
        font_name: String,
    },
    /// Auto-incrementing serialized batch with optional matching per-label barcode/QR.
    SerializedBatch {
        prefix: String,
        #[serde(default)]
        suffix: String,
        #[serde(default = "default_one")]
        start: usize,
        #[serde(default = "default_four")]
        count: usize,
        #[serde(default = "default_three")]
        pad_digits: usize,
        #[serde(default)]
        subtitle: Option<String>,
        #[serde(default)]
        symbology: Option<String>,
        #[serde(default)]
        icon_id: Option<String>,
        #[serde(default)]
        frame: Option<String>,
        #[serde(default)]
        uniform_width_mm: Option<f64>,
        #[serde(default = "default_font")]
        font_name: String,
    },
}

fn checked_count(count: usize, start: usize, digits: usize) -> Result<usize, String> {
    if count == 0 || count > 1000 {
        return Err("Choose 1 to 1000 labels per batch. Split larger jobs into batches.".into());
    }
    if digits > 128 || start.checked_add(count - 1).is_none() {
        return Err("Reduce the start number or the number of digits.".into());
    }
    Ok(count)
}

fn format_serial(prefix: &str, num: usize, pad_digits: usize, suffix: &str) -> String {
    if pad_digits > 1 {
        format!("{prefix}{num:0pad_digits$}{suffix}")
    } else {
        format!("{prefix}{num}{suffix}")
    }
}

fn base_doc(tape_width_mm: u8, dpi: u16, font_name: &str) -> LabelDocument {
    LabelDocument {
        version: DOCUMENT_VERSION,
        tape_width_mm,
        dpi,
        font_name: if font_name.trim().is_empty() {
            default_font()
        } else {
            font_name.trim().to_string()
        },
        font_margin: 0,
        flip_h: false,
        flip_v: false,
        elements: Vec::new(),
    }
}

/// Generate one or more ready-to-edit [`LoadedTrack`]s from an industry template.
pub fn generate_template_tracks(
    template: &LabelTemplate,
    tape_width_mm: u8,
    dpi: u16,
) -> Result<Vec<LoadedTrack>, String> {
    let tape = tape::find_tape(tape_width_mm, dpi)
        .ok_or_else(|| format!("Unknown tape width {tape_width_mm} mm at {dpi} dpi"))?;
    generate_for_height(template, tape_width_mm, dpi, u32::from(tape.pixels))
}

/// Use the connected printer's actual printable dots, including narrow TZe heads.
pub fn generate_for_height(
    template: &LabelTemplate,
    tape_width_mm: u8,
    dpi: u16,
    dots: u32,
) -> Result<Vec<LoadedTrack>, String> {
    generate_with_renderer(template, tape_width_mm, dpi, dots, &mut TextRenderer::new())
}

/// Reuse the editor's font cache across live previews.
pub fn generate_with_renderer(
    template: &LabelTemplate,
    tape_width_mm: u8,
    dpi: u16,
    dots: u32,
    renderer: &mut TextRenderer,
) -> Result<Vec<LoadedTrack>, String> {
    if dots == 0 || dpi == 0 {
        return Err("Select a tape and resolution".into());
    }
    let h_mm = f64::from(dots) * 25.4 / f64::from(dpi);

    match template {
        LabelTemplate::WifiQr {
            ssid,
            password,
            security,
            hidden,
            title,
            show_password,
            frame,
            font_name,
        } => {
            if ssid.trim().is_empty() {
                return Err("Wi-Fi SSID cannot be empty".into());
            }
            let doc = base_doc(tape_width_mm, dpi, font_name);
            let frame_kind = frame
                .as_deref()
                .map(parse_frame_kind)
                .unwrap_or(Some(FrameKind::Rounded));
            let inset = if frame_kind.is_some() { 1.4 } else { 0.4 };
            let inner_h = (h_mm - 2.0 * inset).max(4.0);
            let qr_side = inner_h.clamp(6.0, 26.0).min(h_mm);
            let payload = wifi_qr_payload(ssid, password, security, *hidden);
            let mut spec = BarcodeSpec::for_symbology(BarcodeSymbology::QrCode);
            spec.data = payload;
            spec.ecc_level = QrEccLevel::Medium;
            spec.quiet_zone = true;

            let qr_obj =
                make_barcode_object(spec, inset + 0.6, (h_mm - qr_side) * 0.5, qr_side, qr_side)?;

            let mut lines = Vec::new();
            if let Some(t) = title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                lines.push(t.to_string());
            }
            lines.push(format!("Wi-Fi: {ssid}"));
            if *show_password
                && !password.is_empty()
                && !matches!(
                    security.trim().to_ascii_lowercase().as_str(),
                    "open" | "none" | "nopass"
                )
            {
                lines.push(format!("Pass: {password}"));
            } else if security.eq_ignore_ascii_case("none")
                || security.eq_ignore_ascii_case("nopass")
                || security.eq_ignore_ascii_case("open")
            {
                lines.push("Open Network".into());
            }
            let text_str = lines.join("\n");
            let text_h = (inner_h * 0.92).max(3.0);
            let (mut txt_obj, txt_w, txt_h) = make_fitted_text(
                &text_str,
                true,
                TextAlign::Left,
                text_h,
                Some(90.0),
                &doc,
                renderer,
            )?;
            let gap = 2.2;
            txt_obj.frame.x_mm = inset + 0.6 + qr_side + gap;
            txt_obj.frame.y_mm = ((h_mm - txt_h) * 0.5).max(0.0);

            let inner_w = txt_obj.frame.x_mm + txt_w + inset + 0.8;
            let total_w = (inner_w + 4.0).max(MIN_MANUAL_WIDTH_MM).ceil();
            let usable_w = (total_w - 4.0).max(inner_w);

            let mut elements = Vec::new();
            if let Some(fk) = frame_kind {
                elements.push(LabelElement::Object(make_outer_frame_object(
                    fk, 0.0, 0.0, usable_w, h_mm, 0.4,
                )));
            }
            elements.push(LabelElement::Object(qr_obj));
            elements.push(LabelElement::Object(txt_obj));

            Ok(vec![LoadedTrack {
                name: format!("Wi-Fi — {}", ssid.trim()),
                manual_width_mm: Some(total_w),
                custom_margins: true,
                equal_margins: true,
                margin_left_mm: 2.0,
                margin_right_mm: 2.0,
                joined_with_next: false,
                flip_h: false,
                flip_v: false,
                elements,
            }])
        }

        LabelTemplate::AssetTag {
            header,
            asset_id,
            subtitle,
            symbology,
            frame,
            count,
            start,
            pad_digits,
            font_name,
        } => {
            if asset_id.trim().is_empty() {
                return Err("Asset ID cannot be empty".into());
            }
            let count = checked_count(*count, *start, *pad_digits)?;
            let sym = symbology
                .as_deref()
                .and_then(parse_symbology)
                .unwrap_or(BarcodeSymbology::Code128);
            let frame_kind = frame
                .as_deref()
                .map(parse_frame_kind)
                .unwrap_or(Some(FrameKind::ThickThin));
            let doc = base_doc(tape_width_mm, dpi, font_name);
            let inset = if frame_kind.is_some() { 1.5 } else { 0.4 };
            let inner_h = (h_mm - 2.0 * inset).max(4.0);

            let mut tracks = Vec::with_capacity(count);
            for i in 0..count {
                let id_str = if count == 1 {
                    asset_id.trim().to_string()
                } else {
                    format_serial(asset_id.trim(), start + i, *pad_digits, "")
                };
                let mut spec = BarcodeSpec::for_symbology(sym);
                spec.data = id_str.clone();
                spec.human_readable = !sym.is_2d();
                spec.quiet_zone = true;

                let mut text_lines = Vec::new();
                if let Some(h) = header.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    text_lines.push(h.to_string());
                }
                text_lines.push(id_str.clone());
                if let Some(sub) = subtitle.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    text_lines.push(sub.to_string());
                }
                let text_body = text_lines.join("\n");

                let (mut txt_obj, txt_w, txt_h) = make_fitted_text(
                    &text_body,
                    true,
                    TextAlign::Left,
                    (inner_h * 0.90).max(3.0),
                    Some(62.0),
                    &doc,
                    renderer,
                )?;
                txt_obj.frame.x_mm = inset + 1.0;
                txt_obj.frame.y_mm = ((h_mm - txt_h) * 0.5).max(0.0);

                let bc_h = (inner_h * 0.92).max(5.0).min(h_mm);
                let bc_w = if sym.is_2d() {
                    bc_h
                } else {
                    (bc_h * 2.5).clamp(24.0, 52.0)
                };
                let gap = 2.6;
                let bc_x = txt_obj.frame.x_mm + txt_w + gap;
                let bc_obj = make_barcode_object(spec, bc_x, (h_mm - bc_h) * 0.5, bc_w, bc_h)?;

                let inner_w = bc_x + bc_w + inset + 1.0;
                let total_w = (inner_w + 4.0).max(MIN_MANUAL_WIDTH_MM).ceil();
                let usable_w = (total_w - 4.0).max(inner_w);

                let mut elements = Vec::new();
                if let Some(fk) = frame_kind {
                    elements.push(LabelElement::Object(make_outer_frame_object(
                        fk, 0.0, 0.0, usable_w, h_mm, 0.45,
                    )));
                }
                elements.push(LabelElement::Object(txt_obj));
                elements.push(LabelElement::Object(bc_obj));

                tracks.push(LoadedTrack {
                    name: format!("Asset {id_str}"),
                    manual_width_mm: Some(total_w),
                    custom_margins: true,
                    equal_margins: true,
                    margin_left_mm: 2.0,
                    margin_right_mm: 2.0,
                    joined_with_next: false,
                    flip_h: false,
                    flip_v: false,
                    elements,
                });
            }

            // Match uniform width across multi-tag asset batches.
            if tracks.len() > 1 {
                let max_w = tracks
                    .iter()
                    .filter_map(|t| t.manual_width_mm)
                    .fold(MIN_MANUAL_WIDTH_MM, f64::max);
                for tr in &mut tracks {
                    tr.manual_width_mm = Some(max_w);
                    if let Some(LabelElement::Object(fr)) = tr.elements.first_mut()
                        && matches!(fr.content, ObjectContent::Frame { .. })
                    {
                        fr.frame.width_mm = (max_w - 4.0).max(4.0);
                        if let Some(cb) = &mut fr.content_box {
                            cb.width_mm = fr.frame.width_mm;
                        }
                    }
                }
            }
            Ok(tracks)
        }

        LabelTemplate::CableFlag {
            left_text,
            right_text,
            wing_width_mm,
            tail_gap_mm,
            fold_guide,
            frame,
            font_name,
        } => {
            let left_str = left_text.trim();
            if left_str.is_empty() {
                return Err("Cable flag left_text cannot be empty".into());
            }
            let right_str = right_text
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(left_str);
            let wing_w = wing_width_mm.clamp(12.0, 80.0);
            let gap_w = tail_gap_mm.clamp(3.0, 40.0);
            let total_usable_w = wing_w * 2.0 + gap_w;
            let frame_kind = frame
                .as_deref()
                .map(parse_frame_kind)
                .unwrap_or(Some(FrameKind::Simple));
            let inset = if frame_kind.is_some() { 1.3 } else { 0.6 };
            let inner_h = (h_mm - 2.0 * inset).max(3.0);
            let max_text_w = (wing_w - 2.0 * inset).max(6.0);
            let doc = base_doc(tape_width_mm, dpi, font_name);

            let (mut l_obj, lw, lh) = make_fitted_text(
                left_str,
                true,
                TextAlign::Center,
                (inner_h * 0.86).max(2.5),
                Some(max_text_w),
                &doc,
                renderer,
            )?;
            l_obj.frame.x_mm = ((wing_w - lw) * 0.5).max(inset);
            l_obj.frame.y_mm = ((h_mm - lh) * 0.5).max(0.0);

            let (mut r_obj, rw, rh) = make_fitted_text(
                right_str,
                true,
                TextAlign::Center,
                (inner_h * 0.86).max(2.5),
                Some(max_text_w),
                &doc,
                renderer,
            )?;
            let right_origin = wing_w + gap_w;
            r_obj.frame.x_mm = right_origin + ((wing_w - rw) * 0.5).max(inset);
            r_obj.frame.y_mm = ((h_mm - rh) * 0.5).max(0.0);

            let mut elements = Vec::new();
            if let Some(fk) = frame_kind {
                elements.push(LabelElement::Object(make_outer_frame_object(
                    fk, 0.0, 0.0, wing_w, h_mm, 0.35,
                )));
                elements.push(LabelElement::Object(make_outer_frame_object(
                    fk,
                    right_origin,
                    0.0,
                    wing_w,
                    h_mm,
                    0.35,
                )));
            }
            if *fold_guide {
                elements.push(LabelElement::Object(make_dashed_vertical_guide(
                    wing_w + gap_w * 0.5,
                    0.0,
                    h_mm,
                )));
            }
            elements.push(LabelElement::Object(l_obj));
            elements.push(LabelElement::Object(r_obj));

            let total_w = (total_usable_w + 2.0).max(MIN_MANUAL_WIDTH_MM);
            Ok(vec![LoadedTrack {
                name: format!("Cable Flag — {left_str}"),
                manual_width_mm: Some((total_w * 10.0).round() / 10.0),
                custom_margins: true,
                equal_margins: true,
                margin_left_mm: 1.0,
                margin_right_mm: 1.0,
                joined_with_next: false,
                flip_h: false,
                flip_v: false,
                elements,
            }])
        }

        LabelTemplate::CableWrap {
            text,
            repeats,
            width_mm,
            dividers,
            font_name,
        } => {
            let label = text.trim();
            if label.is_empty() {
                return Err("Cable wrap text cannot be empty".into());
            }
            let count = *repeats;
            if count == 0 || count > (dots / 6) as usize {
                return Err("Use fewer rows or wider tape for this cable wrap.".into());
            }
            let usable_w = width_mm.clamp(16.0, 120.0);
            let doc = base_doc(tape_width_mm, dpi, font_name);
            let row_h = h_mm / (count as f64);

            let mut elements = Vec::new();
            for row in 0..count {
                let y0 = row as f64 * row_h;
                let (mut txt_obj, tw, th) = make_fitted_text(
                    label,
                    true,
                    TextAlign::Center,
                    row_h * 0.80,
                    Some((usable_w - 2.0).max(6.0)),
                    &doc,
                    renderer,
                )?;
                txt_obj.frame.x_mm = ((usable_w - tw) * 0.5).max(0.5);
                txt_obj.frame.y_mm = y0 + ((row_h - th) * 0.5).max(0.0);
                elements.push(LabelElement::Object(txt_obj));

                if *dividers && row + 1 < count {
                    elements.push(LabelElement::Object(make_horizontal_rule(
                        0.0,
                        (row + 1) as f64 * row_h,
                        usable_w,
                        0.2,
                    )));
                }
            }

            let total_w = (usable_w + 4.0).max(MIN_MANUAL_WIDTH_MM);
            Ok(vec![LoadedTrack {
                name: format!("Cable Wrap — {label}"),
                manual_width_mm: Some((total_w * 10.0).round() / 10.0),
                custom_margins: true,
                equal_margins: true,
                margin_left_mm: 2.0,
                margin_right_mm: 2.0,
                joined_with_next: false,
                flip_h: false,
                flip_v: false,
                elements,
            }])
        }

        LabelTemplate::PortStrip {
            preset,
            pitch_mm,
            count,
            start,
            pad_digits,
            prefix,
            suffix,
            custom_labels,
            dividers,
            outer_frame,
            font_name,
        } => {
            let matched_preset = preset.as_deref().and_then(|id| {
                PORT_PITCH_PRESETS
                    .iter()
                    .find(|p| p.id.eq_ignore_ascii_case(id.trim()))
            });
            let pitch = pitch_mm
                .or_else(|| matched_preset.map(|p| p.pitch_mm))
                .unwrap_or(13.8);
            if !pitch.is_finite() || !(4.0..=50.0).contains(&pitch) {
                return Err("Choose a port pitch between 4 and 50 mm.".into());
            }
            let total = if custom_labels.is_empty() {
                checked_count(*count, *start, *pad_digits)?
            } else {
                custom_labels.len()
            };
            // Split between complete ports without altering pitch or numbering.
            let per_strip = (crate::studio_project::MAX_MANUAL_WIDTH_MM / pitch).floor() as usize;
            let mut strips = Vec::new();
            for first in (0..total).step_by(per_strip) {
                let port_count = (total - first).min(per_strip);
                let strip_w = pitch * port_count as f64;
                let doc = base_doc(tape_width_mm, dpi, font_name);
                let inset_y = if *outer_frame { 1.2 } else { 0.4 };
                let inner_h = (h_mm - 2.0 * inset_y).max(3.0);

                let mut elements = Vec::new();
                if *outer_frame {
                    elements.push(LabelElement::Object(make_outer_frame_object(
                        FrameKind::Simple,
                        0.0,
                        0.0,
                        strip_w,
                        h_mm,
                        0.35,
                    )));
                }

                let max_cell_w = (pitch - 1.4).max(2.5);
                let cell_texts: Vec<String> = (0..port_count)
                    .map(|i| {
                        if let Some(custom) = custom_labels.get(first + i) {
                            custom.trim().to_string()
                        } else {
                            format_serial(prefix, start + first + i, *pad_digits, suffix)
                        }
                    })
                    .collect();

                // Pre-pass: find the uniform text height that fits the widest cell
                // so e.g. "P01" and "P02..P06" render at identical font size.
                let mut uniform_h: Option<f64> = None;
                for cell_text in &cell_texts {
                    if cell_text.is_empty() {
                        continue;
                    }
                    let target_h = if cell_text.lines().count() >= 2 {
                        inner_h * 0.86
                    } else {
                        (inner_h * 0.62).min(pitch * 0.72)
                    };
                    let (_, _, th) = make_fitted_text(
                        cell_text,
                        true,
                        TextAlign::Center,
                        target_h.max(2.2),
                        Some(max_cell_w),
                        &doc,
                        renderer,
                    )?;
                    uniform_h = Some(match uniform_h {
                        Some(prev) => prev.min(th),
                        None => th,
                    });
                }
                let shared_h = uniform_h
                    .unwrap_or((inner_h * 0.62).min(pitch * 0.72))
                    .max(2.2);

                for (i, cell_text) in cell_texts.iter().enumerate() {
                    let cell_x = (i as f64) * pitch;
                    if *dividers && i > 0 {
                        elements.push(LabelElement::Object(make_vertical_rule(
                            cell_x, 0.0, h_mm, 0.30,
                        )));
                    }
                    if cell_text.is_empty() {
                        continue;
                    }
                    let (mut txt_obj, tw, th) = make_fitted_text(
                        cell_text,
                        true,
                        TextAlign::Center,
                        shared_h,
                        Some(max_cell_w),
                        &doc,
                        renderer,
                    )?;
                    txt_obj.frame.x_mm = cell_x + ((pitch - tw) * 0.5).max(0.3);
                    txt_obj.frame.y_mm = ((h_mm - th) * 0.5).max(0.0);
                    elements.push(LabelElement::Object(txt_obj));
                }

                let strip_name = matched_preset
                    .map(|p| format!("{} ×{port_count}", p.label))
                    .unwrap_or_else(|| format!("Port Strip ({pitch:.2} mm ×{port_count})"));
                strips.push(LoadedTrack {
                    name: if total > port_count {
                        format!("{strip_name} ({}–{})", first + 1, first + port_count)
                    } else {
                        strip_name
                    },
                    manual_width_mm: Some(strip_w),
                    custom_margins: false,
                    equal_margins: true,
                    margin_left_mm: 0.0,
                    margin_right_mm: 0.0,
                    joined_with_next: false,
                    flip_h: false,
                    flip_v: false,
                    elements,
                });
            }
            Ok(strips)
        }

        LabelTemplate::SafetyTag {
            signal_word,
            message,
            icon_id,
            frame,
            font_name,
        } => {
            let sig = signal_word.trim();
            let msg = message.trim();
            if sig.is_empty() && msg.is_empty() {
                return Err("Safety tag requires signal_word or message".into());
            }
            let doc = base_doc(tape_width_mm, dpi, font_name);
            let frame_kind = frame
                .as_deref()
                .map(parse_frame_kind)
                .unwrap_or(Some(FrameKind::ThickThin));
            let inset = if frame_kind.is_some() { 1.6 } else { 0.5 };
            let inner_h = (h_mm - 2.0 * inset).max(4.0);
            let chosen_icon = icon_id
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| {
                    let lower = format!("{sig} {msg}").to_ascii_lowercase();
                    if lower.contains("volt") || lower.contains("shock") || lower.contains("elec") {
                        "warn_high_voltage"
                    } else if lower.contains("hot") || lower.contains("burn") {
                        "warn_hot_surface"
                    } else if lower.contains("laser") {
                        "warn_laser"
                    } else if lower.contains("flam") || lower.contains("fire") {
                        "warn_flammable"
                    } else if lower.contains("bio") {
                        "warn_biohazard"
                    } else if lower.contains("pinch") || lower.contains("crush") {
                        "warn_pinch"
                    } else if lower.contains("toxic") || lower.contains("chem") {
                        "warn_toxic"
                    } else if lower.contains("esd") || lower.contains("static") {
                        "warn_esd"
                    } else if lower.contains("lockout") || lower.contains("do not") {
                        "prohib_do_not_touch"
                    } else {
                        "warn_caution"
                    }
                });

            let icon_h = (inner_h * 0.90).max(4.0).min(h_mm);
            let (ico_obj, ico_w) =
                make_icon_object(chosen_icon, inset + 1.0, (h_mm - icon_h) * 0.5, icon_h, dpi)?;

            let combined = if sig.is_empty() {
                msg.to_string()
            } else if msg.is_empty() {
                sig.to_ascii_uppercase()
            } else {
                format!("{}\n{}", sig.to_ascii_uppercase(), msg)
            };
            let (mut txt_obj, txt_w, txt_h) = make_fitted_text(
                &combined,
                true,
                TextAlign::Left,
                (inner_h * 0.90).max(3.0),
                Some(95.0),
                &doc,
                renderer,
            )?;
            let gap = 2.4;
            txt_obj.frame.x_mm = inset + 1.0 + ico_w + gap;
            txt_obj.frame.y_mm = ((h_mm - txt_h) * 0.5).max(0.0);

            let inner_w = txt_obj.frame.x_mm + txt_w + inset + 1.4;
            let total_w = (inner_w + 4.0).max(MIN_MANUAL_WIDTH_MM).ceil();
            let usable_w = (total_w - 4.0).max(inner_w);

            let mut elements = Vec::new();
            if let Some(fk) = frame_kind {
                elements.push(LabelElement::Object(make_outer_frame_object(
                    fk, 0.0, 0.0, usable_w, h_mm, 0.5,
                )));
            }
            elements.push(LabelElement::Object(ico_obj));
            elements.push(LabelElement::Object(txt_obj));

            Ok(vec![LoadedTrack {
                name: format!("Safety — {}", if sig.is_empty() { msg } else { sig }),
                manual_width_mm: Some(total_w),
                custom_margins: true,
                equal_margins: true,
                margin_left_mm: 2.0,
                margin_right_mm: 2.0,
                joined_with_next: false,
                flip_h: false,
                flip_v: false,
                elements,
            }])
        }

        LabelTemplate::ComponentBin {
            value,
            details,
            barcode_data,
            symbology,
            icon_id,
            frame,
            font_name,
        } => {
            let val = value.trim();
            if val.is_empty() {
                return Err("Component value cannot be empty".into());
            }
            let doc = base_doc(tape_width_mm, dpi, font_name);
            let frame_kind = frame
                .as_deref()
                .map(parse_frame_kind)
                .unwrap_or(Some(FrameKind::Simple));
            let inset = if frame_kind.is_some() { 1.3 } else { 0.4 };
            let inner_h = (h_mm - 2.0 * inset).max(4.0);

            let mut cursor_x = inset + 1.0;
            let mut elements = Vec::new();
            let gap = 2.2;

            if let Some(id) = icon_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                let ih = (inner_h * 0.84).max(4.0).min(h_mm);
                let (ico, iw) = make_icon_object(id, cursor_x, (h_mm - ih) * 0.5, ih, dpi)?;
                elements.push(LabelElement::Object(ico));
                cursor_x += iw + gap;
            }

            let text_body = match details.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(d) => format!("{val}\n{d}"),
                None => val.to_string(),
            };
            let (mut txt_obj, tw, th) = make_fitted_text(
                &text_body,
                true,
                TextAlign::Left,
                (inner_h * 0.90).max(3.0),
                Some(65.0),
                &doc,
                renderer,
            )?;
            txt_obj.frame.x_mm = cursor_x;
            txt_obj.frame.y_mm = ((h_mm - th) * 0.5).max(0.0);
            elements.push(LabelElement::Object(txt_obj));
            cursor_x += tw;

            if let Some(code) = barcode_data
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let sym = symbology
                    .as_deref()
                    .and_then(parse_symbology)
                    .unwrap_or(BarcodeSymbology::DataMatrix);
                let mut spec = BarcodeSpec::for_symbology(sym);
                spec.data = code.to_string();
                spec.human_readable = !sym.is_2d();
                spec.quiet_zone = true;
                let bh = (inner_h * 0.90).max(5.0).min(h_mm);
                let bw = if sym.is_2d() {
                    bh
                } else {
                    (bh * 2.2).clamp(20.0, 44.0)
                };
                cursor_x += gap;
                let bc = make_barcode_object(spec, cursor_x, (h_mm - bh) * 0.5, bw, bh)?;
                elements.push(LabelElement::Object(bc));
                cursor_x += bw;
            }

            let inner_w = cursor_x + inset + 1.0;
            let total_w = (inner_w + 4.0).max(MIN_MANUAL_WIDTH_MM).ceil();
            let usable_w = (total_w - 4.0).max(inner_w);

            if let Some(fk) = frame_kind {
                elements.insert(
                    0,
                    LabelElement::Object(make_outer_frame_object(
                        fk, 0.0, 0.0, usable_w, h_mm, 0.35,
                    )),
                );
            }

            Ok(vec![LoadedTrack {
                name: format!("Bin — {val}"),
                manual_width_mm: Some(total_w),
                custom_margins: true,
                equal_margins: true,
                margin_left_mm: 2.0,
                margin_right_mm: 2.0,
                joined_with_next: false,
                flip_h: false,
                flip_v: false,
                elements,
            }])
        }

        LabelTemplate::SerializedBatch {
            prefix,
            suffix,
            start,
            count,
            pad_digits,
            subtitle,
            symbology,
            icon_id,
            frame,
            uniform_width_mm,
            font_name,
        } => {
            let count = checked_count(*count, *start, *pad_digits)?;
            let doc = base_doc(tape_width_mm, dpi, font_name);
            let sym = symbology.as_deref().and_then(parse_symbology);
            let frame_kind = frame.as_deref().and_then(parse_frame_kind);
            let inset = if frame_kind.is_some() { 1.4 } else { 0.4 };
            let inner_h = (h_mm - 2.0 * inset).max(4.0);
            let gap = 2.4;

            let mut tracks = Vec::with_capacity(count);
            for i in 0..count {
                let code = format_serial(prefix, start + i, *pad_digits, suffix);
                let text_body = match subtitle.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(sub) => format!("{code}\n{sub}"),
                    None => code.clone(),
                };
                let target_h = if text_body.lines().count() >= 2 {
                    inner_h * 0.88
                } else {
                    inner_h * 0.64
                };
                let (mut txt_obj, tw, th) = make_fitted_text(
                    &text_body,
                    true,
                    TextAlign::Left,
                    target_h.max(3.0),
                    Some(65.0),
                    &doc,
                    renderer,
                )?;
                let mut cursor_x = inset + 1.0;
                txt_obj.frame.x_mm = cursor_x;
                txt_obj.frame.y_mm = ((h_mm - th) * 0.5).max(0.0);
                cursor_x += tw;

                let mut elements = vec![LabelElement::Object(txt_obj)];

                if let Some(s) = sym {
                    let mut spec = BarcodeSpec::for_symbology(s);
                    spec.data = code.clone();
                    spec.human_readable = !s.is_2d();
                    spec.quiet_zone = true;
                    let bh = (inner_h * 0.90).max(5.0).min(h_mm);
                    let bw = if s.is_2d() {
                        bh
                    } else {
                        (bh * 2.4).clamp(22.0, 48.0)
                    };
                    cursor_x += gap;
                    let bc = make_barcode_object(spec, cursor_x, (h_mm - bh) * 0.5, bw, bh)?;
                    elements.push(LabelElement::Object(bc));
                    cursor_x += bw;
                } else if let Some(id) = icon_id.as_deref().map(str::trim).filter(|s| !s.is_empty())
                {
                    let ih = (inner_h * 0.84).max(4.0).min(h_mm);
                    cursor_x += gap;
                    let (ico, iw) = make_icon_object(id, cursor_x, (h_mm - ih) * 0.5, ih, dpi)?;
                    elements.push(LabelElement::Object(ico));
                    cursor_x += iw;
                }

                let inner_w = cursor_x + inset + 1.0;
                let total_w = uniform_width_mm
                    .unwrap_or((inner_w + 4.0).ceil())
                    .max(inner_w + 4.0)
                    .max(MIN_MANUAL_WIDTH_MM);
                let usable_w = (total_w - 4.0).max(inner_w);

                if let Some(fk) = frame_kind {
                    elements.insert(
                        0,
                        LabelElement::Object(make_outer_frame_object(
                            fk, 0.0, 0.0, usable_w, h_mm, 0.4,
                        )),
                    );
                }

                tracks.push(LoadedTrack {
                    name: code,
                    manual_width_mm: Some((total_w * 10.0).round() / 10.0),
                    custom_margins: true,
                    equal_margins: true,
                    margin_left_mm: 2.0,
                    margin_right_mm: 2.0,
                    joined_with_next: false,
                    flip_h: false,
                    flip_v: false,
                    elements,
                });
            }

            // Ensure uniform width across the batch.
            let max_w = tracks
                .iter()
                .filter_map(|t| t.manual_width_mm)
                .fold(MIN_MANUAL_WIDTH_MM, f64::max);
            for tr in &mut tracks {
                tr.manual_width_mm = Some(max_w);
                let usable_w = (max_w - 4.0).max(4.0);
                if let Some(LabelElement::Object(fr)) = tr.elements.first_mut()
                    && matches!(fr.content, ObjectContent::Frame { .. })
                {
                    fr.frame.width_mm = usable_w;
                    if let Some(cb) = &mut fr.content_box {
                        cb.width_mm = usable_w;
                    }
                }
            }
            Ok(tracks)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::render_document_with_margins;

    fn assert_renders_nonempty(tracks: &[LoadedTrack], tape_mm: u8, dpi: u16) {
        let (tape_px, _) = printable_height_mm(tape_mm, dpi);
        let mut renderer = TextRenderer::new();
        for (idx, tr) in tracks.iter().enumerate() {
            let mut doc = base_doc(tape_mm, dpi, "DejaVuSans");
            doc.elements = tr.elements.clone();
            let (ml, mr) = tr.effective_margins_mm();
            let rendered = render_document_with_margins(
                &doc,
                tape_px,
                dpi,
                &mut renderer,
                tr.manual_width_mm,
                ml,
                mr,
            )
            .unwrap_or_else(|e| panic!("track {idx} '{}' failed to render: {e}", tr.name));
            let bmp = rendered.bitmap.expect("non-empty bitmap");
            let mut ink = 0usize;
            for y in 0..bmp.height() {
                for x in 0..bmp.width() {
                    if bmp.get_pixel(x, y) {
                        ink += 1;
                    }
                }
            }
            assert!(
                ink > 50,
                "track '{}' rendered too little ink ({ink})",
                tr.name
            );
        }
    }

    #[test]
    fn wifi_qr_payload_escapes_special_characters() {
        let p = wifi_qr_payload("Lab;Net:5G", r#"p@ss,w\ord"1"#, "WPA2", true);
        assert_eq!(p, r#"WIFI:T:WPA;S:Lab\;Net\:5G;P:p@ss\,w\\ord\"1;H:true;;"#);
    }

    fn samples() -> Vec<LabelTemplate> {
        vec![
            LabelTemplate::WifiQr {
                ssid: "Workshop-Guest".into(),
                password: "SolderFlux42".into(),
                security: "WPA".into(),
                hidden: false,
                title: Some("GUEST WI-FI".into()),
                show_password: true,
                frame: Some("rounded".into()),
                font_name: "DejaVuSans".into(),
            },
            LabelTemplate::AssetTag {
                header: Some("LAB PROPERTY".into()),
                asset_id: "EQ-".into(),
                subtitle: Some("CALIBRATED".into()),
                symbology: Some("code128".into()),
                frame: Some("thick_thin".into()),
                count: 2,
                start: 10,
                pad_digits: 4,
                font_name: "DejaVuSans".into(),
            },
            LabelTemplate::CableFlag {
                left_text: "SW1-P14\nVLAN 20".into(),
                right_text: Some("RACK2-U04\nETH0".into()),
                wing_width_mm: 28.0,
                tail_gap_mm: 8.0,
                fold_guide: true,
                frame: Some("simple".into()),
                font_name: "DejaVuSans".into(),
            },
            LabelTemplate::CableWrap {
                text: "CAT6A-SW1-P14".into(),
                repeats: 4,
                width_mm: 36.0,
                dividers: true,
                font_name: "DejaVuSans".into(),
            },
            LabelTemplate::PortStrip {
                preset: Some("rj45_patch".into()),
                pitch_mm: None,
                count: 6,
                start: 1,
                pad_digits: 2,
                prefix: "P".into(),
                suffix: String::new(),
                custom_labels: Vec::new(),
                dividers: true,
                outer_frame: true,
                font_name: "DejaVuSans".into(),
            },
            LabelTemplate::SafetyTag {
                signal_word: "WARNING".into(),
                message: "HIGH VOLTAGE 240V AC\nDISCONNECT BEFORE SERVICE".into(),
                icon_id: None,
                frame: Some("thick_thin".into()),
                font_name: "DejaVuSans".into(),
            },
            LabelTemplate::ComponentBin {
                value: "10kΩ 1% 0603".into(),
                details: Some("1/10W • RC0603FR-0710KL".into()),
                barcode_data: Some("C25804".into()),
                symbology: Some("data_matrix".into()),
                icon_id: Some("elec_resistor".into()),
                frame: Some("simple".into()),
                font_name: "DejaVuSans".into(),
            },
            LabelTemplate::SerializedBatch {
                prefix: "SRV-".into(),
                suffix: String::new(),
                start: 1,
                count: 3,
                pad_digits: 3,
                subtitle: Some("PROD RACK A".into()),
                symbology: Some("qr_code".into()),
                icon_id: None,
                frame: Some("rounded".into()),
                uniform_width_mm: None,
                font_name: "DejaVuSans".into(),
            },
        ]
    }

    #[test]
    fn batches_keep_every_number_and_port_in_order() {
        let mut samples = samples();
        let LabelTemplate::SerializedBatch { count, .. } = &mut samples[7] else {
            unreachable!()
        };
        *count = 51;
        let batch = generate_template_tracks(&samples[7], 24, 180).unwrap();
        assert_eq!(batch.len(), 51);
        assert!(batch.last().unwrap().name.contains("051"));
        let LabelTemplate::PortStrip { custom_labels, .. } = &mut samples[4] else {
            unreachable!()
        };
        let expected: Vec<_> = (1..=49).map(|i| format!("P{i}")).collect();
        custom_labels.clone_from(&expected);
        let strips = generate_template_tracks(&samples[4], 24, 180).unwrap();
        assert_eq!(strips.len(), 2);
        let names: Vec<_> = strips
            .iter()
            .flat_map(|t| &t.elements)
            .filter_map(|e| match &e.as_object()?.content {
                ObjectContent::Text { content, .. } => Some(content.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(names, expected);
        assert!(
            (strips
                .iter()
                .map(|t| t.manual_width_mm.unwrap())
                .sum::<f64>()
                - 49.0 * 13.8)
                .abs()
                < 1e-6
        );
    }

    #[test]
    fn narrow_tape_fits_codes_and_repeated_rows() {
        let templates = samples();
        for (i, mm) in [(0, 6), (1, 6), (3, 6), (3, 9), (6, 6), (7, 6)] {
            let tracks = generate_template_tracks(&templates[i], mm, 180).unwrap();
            assert_renders_nonempty(&tracks, mm, 180);
        }
    }

    #[test]
    fn all_eight_industry_templates_generate_and_render_cleanly() {
        let templates = samples();
        for tpl in &templates {
            let tracks = generate_template_tracks(tpl, 24, 180).unwrap();
            assert!(!tracks.is_empty());
            assert_renders_nonempty(&tracks, 24, 180);
        }

        // Verify exact RJ45 port strip pitch width: 6 × 13.8 mm = 82.8 mm.
        let rj45 = generate_template_tracks(&templates[4], 24, 180).unwrap();
        assert!((rj45[0].manual_width_mm.unwrap() - 82.8).abs() < 1e-6);
    }
}
