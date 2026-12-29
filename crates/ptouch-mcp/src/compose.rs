// SPDX-License-Identifier: MIT

//! High-level declarative multi-label composer and contact-sheet PNG renderer.

use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use image::{ImageBuffer, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};

use ptouch_core::tape;
use ptouch_render::barcode::{BarcodeSpec, BarcodeSymbology};
use ptouch_render::bitmap::LabelBitmap;
use ptouch_render::document::{
    ContentBox, DOCUMENT_VERSION, LabelDocument, LabelElement, LabelObject, ObjectContent,
    PositionMode, TextBox, VerticalAlign, render_document_with_margins,
};
use ptouch_render::frame::FrameKind;
use ptouch_render::icons::find_icon;
use ptouch_render::image_loader::{BinarizeMode, ImageToneOptions, load_layer_from_reader};
use ptouch_render::object_layout::{LayoutOptions, resolve as resolve_object_layout};
use ptouch_render::stroke::{BorderStyle, PatternKind, StrokePattern};
use ptouch_render::studio_project::{
    LoadedProject, LoadedTrack, MIN_MANUAL_WIDTH_MM, parse_studio_project, serialize_studio_project,
};
use ptouch_render::styled_text::{StyleSpan, TextStyle};
use ptouch_render::templates::{
    make_barcode_object, make_outer_frame_object, parse_frame_kind, parse_qr_ecc, parse_symbology,
    wifi_qr_payload,
};
use ptouch_render::text::{DEFAULT_LINE_SPACING, TextAlign, TextEffect, TextRenderer};

/// Declarative input for composing a batch of labels in one tool call.
#[derive(Debug, Clone, Deserialize)]
pub struct ComposeRequest {
    #[serde(default = "default_tape_width")]
    pub tape_width_mm: u8,
    #[serde(default = "default_dpi")]
    pub dpi: u16,
    #[serde(default)]
    pub high_res_180x360: bool,
    #[serde(default = "default_font_name")]
    pub font_name: String,
    /// Optional uniform width across all labels:
    /// - `"auto_match"`: measure all labels and match every track to the widest label
    /// - numeric mm (e.g. `65.0`): fixed width for every track
    #[serde(default)]
    pub uniform_width_mm: Option<serde_json::Value>,
    /// Optional maximum label width cap in mm (auto-sized text shrinks cleanly
    /// to fit inside `max_width_mm` alongside any icon and margins).
    #[serde(default)]
    pub max_width_mm: Option<f64>,
    #[serde(default)]
    pub labels: Vec<LabelSpec>,
    #[serde(default)]
    pub save_path: Option<String>,
    #[serde(default = "default_true")]
    pub push_to_gui: bool,
    #[serde(default = "default_true")]
    pub append_to_gui: bool,
    #[serde(default)]
    pub launch_gui_if_closed: bool,
    #[serde(default)]
    pub open_print_preview: bool,
    #[serde(default = "default_true")]
    pub render_previews: bool,
    #[serde(default)]
    pub cut_mode: Option<String>,
    #[serde(default)]
    pub margin: Option<String>,
}

fn default_tape_width() -> u8 {
    24
}
fn default_dpi() -> u16 {
    180
}
fn default_font_name() -> String {
    "DejaVuSans".to_string()
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
pub struct BarcodeInput {
    /// Symbology: `"qr_code"`, `"data_matrix"`, `"code128"`, `"code39"`, `"code93"`,
    /// `"ean13"`, `"ean8"`, `"upc_a"`, `"itf"`, `"codabar"`.
    pub symbology: String,
    pub data: String,
    /// `"right"` (default) or `"left"`.
    #[serde(default)]
    pub position: Option<String>,
    /// Height fraction of usable tape height (`0.45..=0.96`, default `0.90`).
    #[serde(default)]
    pub scale: Option<f64>,
    #[serde(default)]
    pub ecc_level: Option<String>,
    #[serde(default)]
    pub human_readable: Option<bool>,
    #[serde(default)]
    pub check_digit: Option<bool>,
    #[serde(default)]
    pub bearer_bar: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WifiQrInput {
    pub ssid: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub security: Option<String>,
    #[serde(default)]
    pub hidden: bool,
    /// `"left"` (default for Wi-Fi cards) or `"right"`.
    #[serde(default)]
    pub position: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LabelSpec {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub font_name: Option<String>,
    #[serde(default)]
    pub font_size_pt: Option<f32>,
    #[serde(default)]
    pub align: Option<String>,
    /// Built-in vector icon ID from `ptouch_list_icons` (e.g. `"tool_wrench"`).
    #[serde(default)]
    pub icon_id: Option<String>,
    /// Custom inline monochrome SVG markup (`<svg ...>...</svg>`).
    #[serde(default)]
    pub icon_svg: Option<String>,
    /// Path to a local PNG/JPEG/SVG image on disk.
    #[serde(default)]
    pub image_path: Option<String>,
    /// `"right"` (default) or `"left"`.
    #[serde(default)]
    pub icon_position: Option<String>,
    /// Fraction of printable tape height (`0.35..=0.96`, default `0.82`).
    #[serde(default)]
    pub icon_scale: Option<f64>,
    /// Image shading mode: `"threshold"`, `"hybrid"`, `"floyd_steinberg"`, `"atkinson"`, `"bayer4x4"`, `"halftone"`.
    #[serde(default)]
    pub image_shading: Option<String>,
    #[serde(default)]
    pub image_threshold: Option<u8>,
    /// Optional native 1D/2D barcode or QR code attached to this label.
    #[serde(default)]
    pub barcode: Option<BarcodeInput>,
    /// Convenience structured Wi-Fi QR code (`WIFI:T:WPA;S:...;P:...;;`).
    #[serde(default)]
    pub wifi_qr: Option<WifiQrInput>,
    /// Text outline border: `"none"`, `"solid"`, `"dashed"`, `"dotted"`.
    #[serde(default)]
    pub border: Option<String>,
    /// Full outer label frame wrapping text + icon + barcode together:
    /// `"none"`, `"simple"`, `"double"`, `"thick_thin"`, `"rounded"`, `"chamfered"`,
    /// `"notched"`, `"brackets"`, `"stitched"`, `"corner_stars"`, `"corner_diamonds"`,
    /// `"corner_scrolls"`, `"pearl_border"`, `"scalloped"`, `"badge"`.
    #[serde(default)]
    pub label_frame: Option<String>,
    #[serde(default)]
    pub width_mm: Option<f64>,
    #[serde(default)]
    pub margin_left_mm: Option<f64>,
    #[serde(default)]
    pub margin_right_mm: Option<f64>,
    #[serde(default)]
    pub double_height: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ComposedTrackSummary {
    pub index: usize,
    pub name: String,
    pub width_mm: f64,
    pub manual_width_mm: Option<f64>,
    pub element_count: usize,
    pub double_height: bool,
    pub warnings: Vec<String>,
}

pub struct ComposeOutput {
    pub toml: String,
    pub summaries: Vec<ComposedTrackSummary>,
    pub contact_sheet_png: Option<Vec<u8>>,
}

fn parse_align(s: Option<&str>) -> TextAlign {
    match s.unwrap_or("left").trim().to_ascii_lowercase().as_str() {
        "center" | "centre" | "middle" => TextAlign::Center,
        "right" => TextAlign::Right,
        _ => TextAlign::Left,
    }
}

fn parse_border(s: Option<&str>) -> Option<BorderStyle> {
    match s.unwrap_or("none").trim().to_ascii_lowercase().as_str() {
        "" | "none" => None,
        "solid" | "box" | "rect" | "rounded" | "double" => Some(BorderStyle {
            width_mm: 0.35,
            padding_mm: 0.6,
            pattern: StrokePattern {
                kind: PatternKind::Solid,
                ..StrokePattern::default()
            },
        }),
        "dashed" | "dash" => Some(BorderStyle {
            width_mm: 0.35,
            padding_mm: 0.6,
            pattern: StrokePattern {
                kind: PatternKind::Dashed,
                dash_mm: 2.0,
                gap_mm: 1.0,
            },
        }),
        "dotted" | "dot" => Some(BorderStyle {
            width_mm: 0.35,
            padding_mm: 0.6,
            pattern: StrokePattern {
                kind: PatternKind::Dotted,
                dash_mm: 1.0,
                gap_mm: 1.0,
            },
        }),
        _ => None,
    }
}

fn parse_shading(s: Option<&str>) -> BinarizeMode {
    match s
        .unwrap_or("threshold")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "hybrid" => BinarizeMode::Hybrid,
        "floyd_steinberg" | "floyd" | "fs" | "dither" => BinarizeMode::Dither,
        "atkinson" => BinarizeMode::Atkinson,
        "bayer4x4" | "bayer" => BinarizeMode::Bayer,
        "halftone" => BinarizeMode::Halftone,
        "auto" => BinarizeMode::Auto,
        _ => BinarizeMode::Threshold,
    }
}

pub fn printable_height(
    tape_mm: u8,
    dpi: u16,
    live: Option<&serde_json::Value>,
) -> Result<u32, String> {
    if !matches!(dpi, 180 | 360) {
        return Err("Choose 180 or 360 DPI".into());
    }
    let standard = tape::tape_pixels(tape_mm, dpi)
        .ok_or_else(|| format!("Unknown {tape_mm} mm tape at {dpi} dpi"))?;
    Ok(live
        .filter(|s| s["media_width_mm"] == tape_mm && s["dpi"] == dpi)
        .and_then(|s| s["tape_width_px"].as_u64())
        .filter(|px| (1..=1024).contains(px))
        .map_or(u32::from(standard), |px| px as u32))
}

fn build_graphic_object(
    spec: &LabelSpec,
    printable_h_mm: f64,
    dpi: u16,
) -> Result<Option<(LabelObject, f64, f64)>, String> {
    let (bytes, path): (Vec<u8>, Option<PathBuf>) = if let Some(icon_id) = spec.icon_id.as_deref() {
        let icon = find_icon(icon_id).ok_or_else(|| {
            format!(
                "Unknown built-in icon_id '{icon_id}'. Call ptouch_list_icons to see valid IDs."
            )
        })?;
        (
            icon.to_svg().into_bytes(),
            Some(PathBuf::from(format!("{}.svg", icon.id))),
        )
    } else if let Some(svg) = spec.icon_svg.as_deref() {
        let trimmed = svg.trim();
        if !trimmed.contains("<svg") {
            return Err("icon_svg must be a complete <svg ...>...</svg> document".into());
        }
        (
            trimmed.as_bytes().to_vec(),
            Some(PathBuf::from("ai_icon.svg")),
        )
    } else if let Some(img_path) = spec.image_path.as_deref() {
        let p = PathBuf::from(img_path);
        let data = std::fs::read(&p)
            .map_err(|e| format!("Failed to read image_path '{}': {e}", p.display()))?;
        (data, Some(p))
    } else {
        return Ok(None);
    };

    let mut tone = ImageToneOptions::default();
    if spec.image_path.is_some() {
        tone.binarize = parse_shading(spec.image_shading.as_deref());
        tone.threshold = spec.image_threshold;
        tone.clean_background = true;
    }
    let opts = tone.to_load_options(None);
    let layer = load_layer_from_reader(Cursor::new(&bytes), &opts)
        .map_err(|e| format!("Failed to decode graphic: {e}"))?;
    let aspect = f64::from(layer.ink.width()) / f64::from(layer.ink.height().max(1));
    let scale = spec.icon_scale.unwrap_or(0.82).clamp(0.35, 0.96);
    let min_px_mm = 25.4 / f64::from(dpi.max(90));
    let height_mm = (printable_h_mm * scale).max(min_px_mm);
    let width_mm = (height_mm * aspect).clamp(min_px_mm, printable_h_mm * 2.5);

    let frame = TextBox {
        position: PositionMode::Absolute,
        x_mm: 0.0,
        y_mm: (printable_h_mm - height_mm) * 0.5,
        width_mm,
        height_mm,
        gap_mm: 0.0,
        vertical_align: VerticalAlign::Center,
    };
    let mut obj = LabelObject::text("", frame);
    obj.content = ObjectContent::Image {
        path,
        image_data: bytes,
        bitmap: Some(layer.ink),
        preserve_alpha: true,
        coverage: layer.coverage.map(Box::new),
        tone,
    };
    obj.content_box = Some(ContentBox {
        width_mm,
        height_mm,
        offset_x_mm: 0.0,
        offset_y_mm: 0.0,
    });
    obj.layout = Some(LayoutOptions::default());
    Ok(Some((obj, width_mm, height_mm)))
}

fn default_text_height_mm(text: &str, printable_h_mm: f64, batch_has_multiline: bool) -> f64 {
    let lines: Vec<&str> = text.lines().collect();
    let line_count = lines.len().max(1);
    let max_chars = lines
        .iter()
        .map(|l| l.trim().chars().count())
        .max()
        .unwrap_or(0);
    let ratio = if line_count >= 2 {
        0.88
    } else if max_chars <= 5 {
        if batch_has_multiline { 0.72 } else { 0.84 }
    } else if max_chars <= 10 {
        if batch_has_multiline { 0.60 } else { 0.68 }
    } else {
        // Keep long single-line labels balanced alongside 2-line siblings
        // instead of blowing out to ~200mm wide at 45pt.
        0.52
    };
    (printable_h_mm * ratio).max(2.5)
}

fn resolve_text_with_height(
    spec: &LabelSpec,
    text: &str,
    content_h: f64,
    printable_h_mm: f64,
    doc: &LabelDocument,
    renderer: &mut TextRenderer,
) -> Result<(LabelObject, f64), String> {
    let mut styles = Vec::new();
    let has_custom_style = spec.bold || spec.italic || spec.font_name.is_some();
    let char_count = text.chars().count();
    if has_custom_style && char_count > 0 {
        styles.push(StyleSpan {
            start: 0,
            end: char_count,
            style: TextStyle {
                bold: spec.bold,
                italic: spec.italic,
                underline: false,
                strikethrough: false,
                font_name: spec.font_name.clone(),
                font_size: None,
            },
        });
    }

    let border = parse_border(spec.border.as_deref());
    let frame = TextBox {
        position: PositionMode::Absolute,
        x_mm: 0.0,
        y_mm: ((printable_h_mm - content_h).max(0.0)) * 0.5,
        width_mm: 20.0,
        height_mm: content_h,
        gap_mm: 0.0,
        vertical_align: VerticalAlign::Center,
    };
    let mut obj = LabelObject {
        frame,
        content_box: Some(ContentBox {
            width_mm: 20.0,
            height_mm: content_h,
            offset_x_mm: 0.0,
            offset_y_mm: 0.0,
        }),
        layout: Some(LayoutOptions::default()),
        sequence: None,
        scene: None,
        rotation: 0.0,
        flip_h: false,
        flip_v: false,
        border,
        content: ObjectContent::Text {
            content: text.to_string(),
            font_size: spec.font_size_pt,
            align: parse_align(spec.align.as_deref()),
            styles,
            line_spacing: DEFAULT_LINE_SPACING,
            vertical: false,
            effect: TextEffect::default(),
        },
    };

    // Resolve natural content width with the real text renderer so our text and
    // icon sit side-by-side cleanly with zero overlap.
    let mut probe_doc = doc.clone();
    probe_doc.elements = vec![LabelElement::Object(obj.clone())];
    resolve_object_layout(&mut probe_doc, renderer)
        .map_err(|e| format!("Text layout failed: {e}"))?;
    if let Some(LabelElement::Object(resolved)) = probe_doc.elements.into_iter().next() {
        obj = resolved;
    }
    let width_mm = obj.frame.width_mm.max(4.0);
    obj.frame.y_mm = ((printable_h_mm - obj.frame.height_mm).max(0.0)) * 0.5;
    Ok((obj, width_mm))
}

fn build_text_object(
    spec: &LabelSpec,
    text: &str,
    printable_h_mm: f64,
    batch_has_multiline: bool,
    max_text_width_mm: Option<f64>,
    doc: &LabelDocument,
    renderer: &mut TextRenderer,
) -> Result<(LabelObject, f64), String> {
    let initial_h = default_text_height_mm(text, printable_h_mm, batch_has_multiline);
    let (mut obj, mut width_mm) =
        resolve_text_with_height(spec, text, initial_h, printable_h_mm, doc, renderer)?;

    // When a width budget exists (from explicit width_mm, numeric uniform_width_mm,
    // or max_width_mm) and font_size_pt is auto, proportionally shrink text height
    // so text never overflows the label or collides with its icon.
    if spec.font_size_pt.is_none()
        && let Some(limit_w) = max_text_width_mm
        && width_mm > limit_w
        && limit_w >= 8.0
    {
        let scale = (limit_w / width_mm) * 0.96;
        let shrunk_h = (initial_h * scale).max(2.5);
        let (shrunk_obj, shrunk_w) =
            resolve_text_with_height(spec, text, shrunk_h, printable_h_mm, doc, renderer)?;
        obj = shrunk_obj;
        width_mm = shrunk_w;
    }
    Ok((obj, width_mm))
}

fn build_barcode_for_spec(
    spec: &LabelSpec,
    inner_h_mm: f64,
    printable_h_mm: f64,
) -> Result<Option<(LabelObject, f64, bool)>, String> {
    if let Some(wifi) = &spec.wifi_qr {
        let mut bc = BarcodeSpec::for_symbology(BarcodeSymbology::QrCode);
        bc.data = wifi_qr_payload(
            &wifi.ssid,
            &wifi.password,
            wifi.security.as_deref().unwrap_or("WPA"),
            wifi.hidden,
        );
        bc.quiet_zone = true;
        let side = (inner_h_mm * 0.92).clamp(6.0, 30.0);
        let obj = make_barcode_object(bc, 0.0, (printable_h_mm - side) * 0.5, side, side)?;
        let on_left = !wifi
            .position
            .as_deref()
            .is_some_and(|p| p.trim().eq_ignore_ascii_case("right"));
        return Ok(Some((obj, side, on_left)));
    }
    let Some(bc_in) = &spec.barcode else {
        return Ok(None);
    };
    let sym = parse_symbology(&bc_in.symbology).ok_or_else(|| {
        format!(
            "Unknown barcode symbology '{}'. Valid: qr_code, data_matrix, code128, code39, code93, ean13, ean8, upc_a, itf, codabar",
            bc_in.symbology
        )
    })?;
    let mut bc = BarcodeSpec::for_symbology(sym);
    bc.data = bc_in.data.clone();
    if let Some(hr) = bc_in.human_readable {
        bc.human_readable = hr;
    }
    if let Some(cd) = bc_in.check_digit {
        bc.check_digit = cd;
    }
    if let Some(bb) = bc_in.bearer_bar {
        bc.bearer_bar = bb;
    }
    if let Some(ecc) = bc_in.ecc_level.as_deref() {
        bc.ecc_level = parse_qr_ecc(ecc);
    }
    let scale = bc_in.scale.unwrap_or(0.90).clamp(0.45, 0.96);
    let bh = (inner_h_mm * scale).max(5.0);
    let bw = if sym.is_2d() {
        bh
    } else {
        (bh * 2.4).clamp(22.0, 56.0)
    };
    let obj = make_barcode_object(bc, 0.0, (printable_h_mm - bh) * 0.5, bw, bh)?;
    let on_left = bc_in
        .position
        .as_deref()
        .is_some_and(|p| p.trim().eq_ignore_ascii_case("left"));
    Ok(Some((obj, bw, on_left)))
}

/// Compose a complete multi-track studio project from a declarative request.
pub fn compose_batch(
    req: &ComposeRequest,
    live: Option<&serde_json::Value>,
) -> Result<ComposeOutput, String> {
    if req.labels.is_empty() {
        return Err("labels array must contain at least one label".into());
    }
    if req.labels.len() > 1000 {
        return Err("Choose up to 1000 labels per batch.".into());
    }
    let dpi = req.dpi;
    let tape_mm = req.tape_width_mm;
    let single_px = printable_height(tape_mm, dpi, live)?;
    let single_h_mm = f64::from(single_px) * 25.4 / f64::from(dpi);
    let base_doc = LabelDocument {
        version: DOCUMENT_VERSION,
        tape_width_mm: tape_mm,
        dpi,
        font_name: req.font_name.clone(),
        font_margin: 0,
        flip_h: false,
        flip_v: false,
        elements: Vec::new(),
    };

    let mut renderer = TextRenderer::new();
    let gap_mm = 3.0_f64;
    let batch_has_multiline = req.labels.iter().any(|s| {
        s.text
            .as_deref()
            .is_some_and(|t| t.trim().lines().count() >= 2)
    });
    let explicit_uniform_mm = match &req.uniform_width_mm {
        Some(serde_json::Value::Number(n)) => n.as_f64().map(|w| w.max(MIN_MANUAL_WIDTH_MM)),
        _ => None,
    };

    struct BuiltTrack {
        track: LoadedTrack,
        natural_width_mm: f64,
        right_elem_idx: Option<usize>,
        outer_frame: Option<FrameKind>,
        frame_inset_mm: f64,
        track_h_mm: f64,
        double_height: bool,
    }

    let mut built: Vec<BuiltTrack> = Vec::new();
    for (idx, spec) in req.labels.iter().enumerate() {
        let name = spec
            .name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| format!("Label {}", idx + 1));
        let h_mm = if spec.double_height {
            single_h_mm * 2.0
        } else {
            single_h_mm
        };
        let outer_frame = spec.label_frame.as_deref().and_then(parse_frame_kind);
        let frame_inset_mm = if outer_frame.is_some() { 1.5 } else { 0.0 };
        let inner_h_mm = (h_mm - 2.0 * frame_inset_mm).max(4.0);

        let icon_on_left = spec
            .icon_position
            .as_deref()
            .is_some_and(|p| p.trim().eq_ignore_ascii_case("left"));

        let custom_margins = spec.margin_left_mm.is_some() || spec.margin_right_mm.is_some();
        let margin_l = spec.margin_left_mm.unwrap_or(2.0).clamp(0.0, 50.0);
        let margin_r = spec.margin_right_mm.unwrap_or(margin_l).clamp(0.0, 50.0);
        let equal_margins = (margin_l - margin_r).abs() < 1e-4;
        let extra_m = if custom_margins {
            margin_l + margin_r
        } else {
            0.0
        };

        let mut graphic = build_graphic_object(spec, inner_h_mm, dpi)?;
        if let Some((ref mut ico, _, ih)) = graphic {
            ico.frame.y_mm = ((h_mm - ih) * 0.5).max(0.0);
        }
        let barcode = build_barcode_for_spec(spec, inner_h_mm, h_mm)?;

        let mut reserved_w = frame_inset_mm * 2.0;
        if let Some((_, iw, _)) = &graphic {
            reserved_w += *iw + gap_mm;
        }
        if let Some((_, bw, _)) = &barcode {
            reserved_w += *bw + gap_mm;
        }
        let width_budget = spec
            .width_mm
            .or(explicit_uniform_mm)
            .or(req.max_width_mm)
            .map(|budget| (budget - extra_m - reserved_w).max(8.0));

        let text_str = spec
            .text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let mut text_obj = match text_str {
            Some(t) => Some(build_text_object(
                spec,
                t,
                inner_h_mm,
                batch_has_multiline,
                width_budget,
                &base_doc,
                &mut renderer,
            )?),
            None => None,
        };
        if let Some((ref mut txt, _)) = text_obj {
            txt.frame.y_mm = ((h_mm - txt.frame.height_mm) * 0.5).max(0.0);
        }

        if graphic.is_none() && text_obj.is_none() && barcode.is_none() {
            return Err(format!(
                "Label {} ('{name}') must specify text, icon_id, icon_svg, image_path, barcode, or wifi_qr",
                idx + 1
            ));
        }

        // Order elements left-to-right: [left barcode] [left icon] [text] [right icon] [right barcode]
        let mut left_items: Vec<(LabelObject, f64)> = Vec::new();
        let mut center_items: Vec<(LabelObject, f64)> = Vec::new();
        let mut right_items: Vec<(LabelObject, f64)> = Vec::new();

        if let Some((bc, bw, on_left)) = barcode {
            if on_left {
                left_items.push((bc, bw));
            } else {
                right_items.push((bc, bw));
            }
        }
        if let Some((ico, iw, _)) = graphic {
            if icon_on_left {
                left_items.push((ico, iw));
            } else {
                right_items.push((ico, iw));
            }
        }
        if let Some((txt, tw)) = text_obj {
            center_items.push((txt, tw));
        }

        let mut elements: Vec<LabelElement> = Vec::new();
        let mut cursor_x = frame_inset_mm;
        let mut first = true;
        let mut right_elem_idx = None;

        for (mut obj, w) in left_items.into_iter().chain(center_items) {
            if !first {
                cursor_x += gap_mm;
            }
            obj.frame.x_mm = cursor_x;
            cursor_x += w;
            first = false;
            elements.push(LabelElement::Object(obj));
        }
        for (mut obj, w) in right_items {
            if !first {
                cursor_x += gap_mm;
            }
            obj.frame.x_mm = cursor_x;
            cursor_x += w;
            first = false;
            right_elem_idx = Some(elements.len());
            elements.push(LabelElement::Object(obj));
        }

        let inner_total_w = cursor_x + frame_inset_mm;
        let natural_w = (inner_total_w + extra_m).max(MIN_MANUAL_WIDTH_MM);

        let track = LoadedTrack {
            name,
            manual_width_mm: spec.width_mm.map(|w| w.max(MIN_MANUAL_WIDTH_MM)),
            custom_margins,
            equal_margins,
            margin_left_mm: margin_l,
            margin_right_mm: margin_r,
            joined_with_next: spec.double_height,
            flip_h: false,
            flip_v: false,
            elements,
        };
        built.push(BuiltTrack {
            track,
            natural_width_mm: natural_w,
            right_elem_idx,
            outer_frame,
            frame_inset_mm,
            track_h_mm: h_mm,
            double_height: spec.double_height,
        });
    }

    // Apply uniform_width_mm ("auto_match" or explicit mm) so drawer labels
    // match in length and right-aligned icons/barcodes line up cleanly across every track!
    let uniform_target: Option<f64> = match &req.uniform_width_mm {
        Some(serde_json::Value::String(s)) if s.trim().eq_ignore_ascii_case("auto_match") => {
            let max_w = built
                .iter()
                .map(|b| b.track.manual_width_mm.unwrap_or(b.natural_width_mm))
                .fold(MIN_MANUAL_WIDTH_MM, f64::max);
            Some((max_w + 1.0).ceil())
        }
        Some(serde_json::Value::Number(n)) => n.as_f64().map(|w| w.max(MIN_MANUAL_WIDTH_MM)),
        _ => None,
    };

    let mut final_tracks: Vec<LoadedTrack> = Vec::new();
    for mut item in built {
        let target_w = item.track.manual_width_mm.or(uniform_target);
        let (ml, mr) = item.track.effective_margins_mm();
        let final_total_w = match target_w {
            Some(tw) => {
                let tw = tw.max(item.natural_width_mm);
                item.track.manual_width_mm = Some(tw);
                tw
            }
            None => {
                if item.outer_frame.is_some() {
                    let tw = item.natural_width_mm.ceil();
                    item.track.manual_width_mm = Some(tw);
                    tw
                } else {
                    item.natural_width_mm
                }
            }
        };
        let usable_w = (final_total_w - ml - mr).max(4.0);

        // Push rightmost icon/barcode flush to the right usable edge (minus frame inset)
        // so every label's right badge lines up vertically across the whole batch.
        if target_w.is_some()
            && let Some(idx) = item.right_elem_idx
            && let Some(LabelElement::Object(right_obj)) = item.track.elements.get_mut(idx)
        {
            let new_x = (usable_w - item.frame_inset_mm - right_obj.frame.width_mm)
                .max(right_obj.frame.x_mm);
            right_obj.frame.x_mm = new_x;
        }

        // Insert optional full outer label frame behind all elements (index 0).
        if let Some(fk) = item.outer_frame {
            item.track.elements.insert(
                0,
                LabelElement::Object(make_outer_frame_object(
                    fk,
                    0.0,
                    0.0,
                    usable_w,
                    item.track_h_mm,
                    0.4,
                )),
            );
        }

        let is_double = item.double_height;
        let companion_name = format!("{} (Bottom)", item.track.name);
        final_tracks.push(item.track);
        if is_double {
            final_tracks.push(LoadedTrack {
                name: companion_name,
                manual_width_mm: None,
                custom_margins: false,
                equal_margins: true,
                margin_left_mm: 2.0,
                margin_right_mm: 2.0,
                joined_with_next: false,
                flip_h: false,
                flip_v: false,
                elements: Vec::new(),
            });
        }
    }

    let toml = serialize_studio_project(&base_doc, &final_tracks, 0)?;

    // Render every track to measure exact printed lengths + build contact sheet PNG.
    let project = parse_studio_project(&toml)?;
    let (summaries, png) = render_project_contact_sheet(
        &project,
        single_px,
        req.high_res_180x360 && dpi == 180,
        req.render_previews,
    )?;

    Ok(ComposeOutput {
        toml,
        summaries,
        contact_sheet_png: png,
    })
}

/// Render all tracks in a [`LoadedProject`] into per-track summaries and an
/// optional high-contrast PNG contact sheet for visual VLM verification.
pub fn render_project_contact_sheet(
    project: &LoadedProject,
    single_px: u32,
    high_res_180x360: bool,
    build_png: bool,
) -> Result<(Vec<ComposedTrackSummary>, Option<Vec<u8>>), String> {
    let mut renderer = TextRenderer::new();
    let base_dpi = project.document.dpi;
    let render_dpi = if high_res_180x360 { 360 } else { base_dpi };
    let mut summaries = Vec::new();
    // Scale each proof before stacking it. A full 1000-label sheet at printer
    // resolution can otherwise allocate several gigabytes for one RGBA buffer.
    let mut proofs = Vec::new();
    let stretch = if high_res_180x360 { 2 } else { 1 };
    let row_budget = (8192 / project.tracks.len().max(1) as u32).max(1);
    let scale = (f64::from(row_budget) / f64::from(single_px * stretch + 18)).min(1.0);
    let gap = (14.0 * scale).round().max(1.0) as u32;

    let count = project.tracks.len();
    for (idx, track) in project.tracks.iter().enumerate() {
        if idx > 0 && project.tracks[idx - 1].joined_with_next {
            continue;
        }
        let joined = track.joined_with_next && idx + 1 < count;
        let tape_px = if joined { single_px * 2 } else { single_px };
        let render_h_px = if high_res_180x360 {
            tape_px * 2
        } else {
            tape_px
        };
        let mut doc = project.document.clone();
        doc.elements = track.elements.clone();
        doc.flip_h = track.flip_h;
        doc.flip_v = track.flip_v;
        let (ml, mr) = track.effective_margins_mm();
        let rendered = render_document_with_margins(
            &doc,
            render_h_px,
            render_dpi,
            &mut renderer,
            track.manual_width_mm,
            ml,
            mr,
        )
        .map_err(|e| format!("Render error on track {}: {e}", idx + 1))?;

        let raw_bmp = rendered
            .bitmap
            .unwrap_or_else(|| LabelBitmap::new(32, render_h_px));
        let bmp = if high_res_180x360 {
            raw_bmp.downsample_vertical_2x(tape_px)
        } else {
            raw_bmp
        };
        let width_mm = f64::from(bmp.width()) * 25.4 / f64::from(render_dpi);
        let warnings: Vec<String> = rendered.diagnostics;
        summaries.push(ComposedTrackSummary {
            index: idx,
            name: track.name.clone(),
            width_mm: (width_mm * 10.0).round() / 10.0,
            manual_width_mm: track.manual_width_mm,
            element_count: track.elements.len(),
            double_height: joined,
            warnings,
        });
        if build_png {
            let width = bmp.width().max(1);
            let height = bmp.height() * stretch;
            let size = scale.min(1564.0 / f64::from(width));
            let image = bmp.to_rgba_image_stretched_y(stretch);
            let proof = if size < 1.0 {
                image::imageops::resize(
                    &image,
                    (f64::from(width) * size).round().max(1.) as u32,
                    (f64::from(height) * size).round().max(1.) as u32,
                    image::imageops::FilterType::Triangle,
                )
            } else {
                image
            };
            proofs.push(proof);
        }
    }
    if proofs.is_empty() {
        return Ok((summaries, None));
    }
    let sheet_w = proofs.iter().map(|p| p.width()).max().unwrap_or_default() + 36;
    let sheet_h = 32 + proofs.iter().map(|p| p.height() + gap + 4).sum::<u32>();
    let mut final_img: RgbaImage =
        ImageBuffer::from_pixel(sheet_w, sheet_h, Rgba([0x1e, 0x22, 0x2a, 0xff]));
    let mut y = 16;
    for proof in proofs {
        let frame: RgbaImage = ImageBuffer::from_pixel(
            proof.width() + 4,
            proof.height() + 4,
            Rgba([0x64, 0x88, 0xc8, 0xff]),
        );
        image::imageops::replace(&mut final_img, &frame, 16, y);
        image::imageops::replace(&mut final_img, &proof, 18, y + 2);
        y += i64::from(proof.height() + gap + 4);
    }

    let mut png_bytes = Vec::new();
    image::DynamicImage::ImageRgba8(final_img)
        .write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
        .map_err(|e| format!("Failed to encode contact sheet PNG: {e}"))?;

    Ok((summaries, Some(png_bytes)))
}

/// Default persistent directory for AI-generated `.ptl` batch files & previews.
pub fn default_batch_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .or_else(|| std::env::var_os("LOCALAPPDATA"))
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".local").join("share"))
        })
        .unwrap_or_else(std::env::temp_dir);
    base.join("io.github.vowstar.ptouch-gui").join("ai_batches")
}

pub fn save_new(path: Option<&str>, ext: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let explicit = path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let mut file_path = if let Some(path) = &explicit {
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        {
            return Err(format!("Choose a .{ext} output file"));
        }
        path.clone()
    } else {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        default_batch_dir().join(format!("batch_{ts}_{}.{ext}", std::process::id()))
    };
    if let Some(parent) = file_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Cannot create {}: {e}", parent.display()))?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&file_path).map_err(|e| {
        format!(
            "Cannot create {}: {e}. Choose a new path.",
            file_path.display()
        )
    })?;
    file.write_all(bytes)
        .map_err(|e| format!("Cannot save {}: {e}", file_path.display()))?;
    if file_path.is_relative() {
        file_path = std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(file_path);
    }
    Ok(file_path)
}

pub fn preview_png_path_for(ptl_path: &Path) -> PathBuf {
    ptl_path.with_extension("preview.png")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn use_actual_head_height_only_for_matching_media() {
        let status = serde_json::json!({"media_width_mm":12,"dpi":180,"tape_width_px":64});
        assert_eq!(printable_height(12, 180, Some(&status)).unwrap(), 64);
        assert_eq!(printable_height(24, 180, Some(&status)).unwrap(), 128);
        assert!(printable_height(12, 0, None).is_err());
        assert!(printable_height(255, 180, None).is_err());
    }

    #[test]
    fn output_does_not_overwrite_existing_files() {
        let path = std::env::temp_dir().join(format!("ptouch-mcp-test-{}.ptl", std::process::id()));
        let name = path.to_str().unwrap();
        save_new(Some(name), "ptl", b"first").unwrap();
        assert!(save_new(Some(name), "ptl", b"second").is_err());
        assert!(save_new(Some(name), "png", b"image").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn compose_toolbox_drawer_batch_with_uniform_widths_and_icons_renders_cleanly() {
        let req = ComposeRequest {
            tape_width_mm: 24,
            dpi: 180,
            high_res_180x360: true,
            font_name: "DejaVuSans".into(),
            uniform_width_mm: Some(serde_json::json!("auto_match")),
            max_width_mm: None,
            labels: vec![
                LabelSpec {
                    name: Some("Drawer 1".into()),
                    text: Some("METRIC WRENCHES\n8mm - 19mm".into()),
                    bold: true,
                    italic: false,
                    font_name: None,
                    font_size_pt: None,
                    align: Some("left".into()),
                    icon_id: Some("tool_wrench".into()),
                    icon_svg: None,
                    image_path: None,
                    icon_position: Some("right".into()),
                    icon_scale: Some(0.85),
                    image_shading: None,
                    image_threshold: None,
                    barcode: None,
                    wifi_qr: None,
                    border: Some("solid".into()),
                    label_frame: None,
                    width_mm: None,
                    margin_left_mm: Some(2.0),
                    margin_right_mm: Some(2.0),
                    double_height: false,
                },
                LabelSpec {
                    name: Some("Drawer 2".into()),
                    text: Some("SOCKETS\n1/4 & 3/8".into()),
                    bold: true,
                    italic: false,
                    font_name: None,
                    font_size_pt: None,
                    align: Some("left".into()),
                    icon_id: Some("tool_socket".into()),
                    icon_svg: None,
                    image_path: None,
                    icon_position: Some("right".into()),
                    icon_scale: Some(0.85),
                    image_shading: None,
                    image_threshold: None,
                    barcode: None,
                    wifi_qr: None,
                    border: Some("solid".into()),
                    label_frame: None,
                    width_mm: None,
                    margin_left_mm: Some(2.0),
                    margin_right_mm: Some(2.0),
                    double_height: false,
                },
            ],
            save_path: None,
            push_to_gui: false,
            append_to_gui: false,
            launch_gui_if_closed: false,
            open_print_preview: false,
            render_previews: true,
            cut_mode: None,
            margin: None,
        };

        let out = compose_batch(&req, None).unwrap();
        assert_eq!(out.summaries.len(), 2);
        assert_eq!(
            out.summaries[0].manual_width_mm,
            out.summaries[1].manual_width_mm
        );
        assert!(out.summaries[0].manual_width_mm.unwrap() > 30.0);
        let png = out.contact_sheet_png.as_ref().unwrap();
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));
        assert!(png.len() > 500);
        let parsed = parse_studio_project(&out.toml).unwrap();
        assert_eq!(parsed.tracks.len(), 2);
        assert_eq!(parsed.tracks[0].elements.len(), 2);
        assert_eq!(parsed.tracks[1].elements.len(), 2);
    }

    #[test]
    fn max_width_mm_shrinks_long_single_line_text_to_fit_drawer_budget() {
        let req = ComposeRequest {
            tape_width_mm: 24,
            dpi: 180,
            high_res_180x360: true,
            font_name: "DejaVuSans".into(),
            uniform_width_mm: Some(serde_json::json!(90.0)),
            max_width_mm: Some(90.0),
            labels: vec![LabelSpec {
                name: Some("Drawer".into()),
                text: Some("PLIERS & WIRE CUTTERS".into()),
                bold: true,
                italic: false,
                font_name: None,
                font_size_pt: None,
                align: Some("left".into()),
                icon_id: Some("tool_pliers".into()),
                icon_svg: None,
                image_path: None,
                icon_position: Some("right".into()),
                icon_scale: Some(0.82),
                image_shading: None,
                image_threshold: None,
                barcode: None,
                wifi_qr: None,
                border: None,
                label_frame: Some("rounded".into()),
                width_mm: None,
                margin_left_mm: Some(2.0),
                margin_right_mm: Some(2.0),
                double_height: false,
            }],
            save_path: None,
            push_to_gui: false,
            append_to_gui: false,
            launch_gui_if_closed: false,
            open_print_preview: false,
            render_previews: false,
            cut_mode: None,
            margin: None,
        };
        let out = compose_batch(&req, None).unwrap();
        assert!(
            out.summaries[0].width_mm <= 92.0,
            "expected label <= 92mm, got {}",
            out.summaries[0].width_mm
        );
    }
}
