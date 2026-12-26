// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Clean-room importer for Brother P-touch Editor `.lbx` (ZIP + XML) label files.
//!
//! Translates `.lbx` sheets into native [`LabelDocument`] (format v15) layouts,
//! preserving millimeter geometry, text styles, vertical text, monochrome text
//! effects, embedded raster images (losslessly re-encoded to PNG), shapes,
//! printed lines, geometric/decorative frames, and native grid tables.

use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use flate2::read::DeflateDecoder;
use image::{DynamicImage, GenericImageView, ImageEncoder, RgbaImage};
use roxmltree::{Document as XmlDocument, Node};

use crate::{
    RenderError, Result,
    barcode::{BarcodeSpec, BarcodeSymbology, QrEccLevel},
    document::{DOCUMENT_VERSION, LabelDocument, LabelElement, LabelObject, ObjectContent},
    frame::{FrameFill, FrameKind, FrameStyle},
    layout::{ContentBox, PositionMode, TextBox, VerticalAlign},
    object_layout::{LayoutOptions, Placement, WidthSizing},
    scene::SceneOptions,
    shape::{ShapeFill, ShapeKind, ShapeStyle},
    stroke::{PatternKind, StrokePattern},
    styled_text::{StyleSpan, TextStyle},
    table::{TableCell, TableData},
    text::{DEFAULT_LINE_SPACING, TextAlign, TextEffect},
};

const PT_TO_MM: f64 = 25.4 / 72.0;
const IN_TO_MM: f64 = 25.4;
const CM_TO_MM: f64 = 10.0;

const OLE2_MAGIC: &[u8; 8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";
const ZIP_EOCD_SIG: [u8; 4] = [0x50, 0x4B, 0x05, 0x06];
const ZIP_CD_SIG: [u8; 4] = [0x50, 0x4B, 0x01, 0x02];
const ZIP_LFH_SIG: [u8; 4] = [0x50, 0x4B, 0x03, 0x04];

const MAX_ARCHIVE_BYTES: usize = 64 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 512;
const MAX_XML_BYTES: usize = 8 * 1024 * 1024;
const MAX_ENTRY_BYTES: usize = 32 * 1024 * 1024;
const MAX_TOTAL_DECOMPRESSED: usize = 64 * 1024 * 1024;
const MAX_IMAGE_DIMENSION: u32 = 16_384;
const MAX_IMAGE_PIXELS: u64 = 33_554_432;
const MAX_GROUP_DEPTH: usize = 16;
const MAX_IMPORTED_OBJECTS: usize = 512;

const NS_MAIN: &str = "http://schemas.brother.info/ptouch/2007/lbx/main";
const NS_STYLE: &str = "http://schemas.brother.info/ptouch/2007/lbx/style";
const NS_TEXT: &str = "http://schemas.brother.info/ptouch/2007/lbx/text";
const NS_DRAW: &str = "http://schemas.brother.info/ptouch/2007/lbx/draw";
const NS_IMAGE: &str = "http://schemas.brother.info/ptouch/2007/lbx/image";
const NS_BARCODE: &str = "http://schemas.brother.info/ptouch/2007/lbx/barcode";
const NS_TABLE: &str = "http://schemas.brother.info/ptouch/2007/lbx/table";

/// Options controlling `.lbx` import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LbxImportOptions {
    /// Optional sheet name to import (defaults to `currentSheet` or first sheet).
    pub sheet: Option<String>,
    /// Fallback font family name when the `.lbx` contains no font metadata.
    pub default_font: String,
}

impl Default for LbxImportOptions {
    fn default() -> Self {
        Self {
            sheet: None,
            default_font: "DejaVuSans".into(),
        }
    }
}

/// Output of importing a `.lbx` file.
#[derive(Debug, Clone)]
pub struct LbxImportResult {
    /// Native `.ptl` v15 document ready to render, edit, or save.
    pub document: LabelDocument,
    /// Non-fatal notices (substituted frames, skipped unsupported objects, snapped media width, etc.).
    pub warnings: Vec<String>,
    /// Name of the sheet that was imported.
    pub sheet_name: String,
    /// Names of all sheets present in `label.xml`.
    pub available_sheets: Vec<String>,
}

/// Import a `.lbx` file from disk using default options.
pub fn import_lbx_path(path: &Path) -> Result<LbxImportResult> {
    import_lbx_path_with_options(path, &LbxImportOptions::default())
}

/// Import a `.lbx` file from disk with explicit options.
pub fn import_lbx_path_with_options(
    path: &Path,
    options: &LbxImportOptions,
) -> Result<LbxImportResult> {
    let metadata = std::fs::metadata(path)
        .map_err(|e| RenderError::Layout(format!("failed to read '{}': {e}", path.display())))?;
    if metadata.len() > MAX_ARCHIVE_BYTES as u64 {
        return Err(RenderError::Layout(format!(
            "LBX archive exceeds maximum supported size ({} MiB)",
            MAX_ARCHIVE_BYTES / (1024 * 1024)
        )));
    }
    let bytes = std::fs::read(path)
        .map_err(|e| RenderError::Layout(format!("failed to read '{}': {e}", path.display())))?;
    import_lbx_bytes_with_options(&bytes, options)
}

/// Import `.lbx` bytes using default options.
pub fn import_lbx_bytes(bytes: &[u8]) -> Result<LbxImportResult> {
    import_lbx_bytes_with_options(bytes, &LbxImportOptions::default())
}

/// Import `.lbx` bytes with explicit options.
pub fn import_lbx_bytes_with_options(
    bytes: &[u8],
    options: &LbxImportOptions,
) -> Result<LbxImportResult> {
    if bytes.len() > MAX_ARCHIVE_BYTES {
        return Err(RenderError::Layout(format!(
            "LBX archive exceeds maximum supported size ({} MiB)",
            MAX_ARCHIVE_BYTES / (1024 * 1024)
        )));
    }
    if bytes.starts_with(OLE2_MAGIC) {
        return Err(RenderError::Layout(
            "legacy binary P-touch 3.x/4.x .lbx files (OLE2 format) are not supported; re-save in P-touch Editor 5.x or later"
                .into(),
        ));
    }

    let archive = ZipArchive::parse(bytes)?;
    let label_xml_bytes = archive
        .read_entry("label.xml", MAX_XML_BYTES)?
        .ok_or_else(|| RenderError::Layout("LBX archive is missing label.xml".into()))?;
    let label_xml = std::str::from_utf8(&label_xml_bytes)
        .map_err(|e| RenderError::Layout(format!("label.xml is not valid UTF-8: {e}")))?;

    let xml_doc = XmlDocument::parse(label_xml)
        .map_err(|e| RenderError::Layout(format!("invalid label.xml: {e}")))?;

    let root = xml_doc.root_element();
    let body = child_elem(root, NS_MAIN, "body").unwrap_or(root);
    let current_sheet = body.attribute("currentSheet").map(str::to_string);

    let sheets: Vec<(String, Node<'_, '_>)> = body
        .children()
        .filter(|n| is_elem(*n, NS_STYLE, "sheet"))
        .enumerate()
        .map(|(i, n)| {
            let name = n
                .attribute("name")
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("Sheet {}", i + 1));
            (name, n)
        })
        .collect();

    if sheets.is_empty() {
        return Err(RenderError::Layout(
            "label.xml does not contain any <style:sheet> elements".into(),
        ));
    }

    let available_sheets: Vec<String> = sheets.iter().map(|(name, _)| name.clone()).collect();
    let (sheet_name, sheet_node) = if let Some(requested) = &options.sheet {
        sheets
            .iter()
            .find(|(name, _)| name == requested)
            .cloned()
            .ok_or_else(|| {
                RenderError::Layout(format!(
                    "sheet '{requested}' not found in LBX (available: {})",
                    available_sheets.join(", ")
                ))
            })?
    } else if let Some(cur) = &current_sheet {
        sheets
            .iter()
            .find(|(name, _)| name == cur)
            .cloned()
            .unwrap_or_else(|| sheets[0].clone())
    } else {
        sheets[0].clone()
    };

    let mut ctx = ImportContext {
        archive: &archive,
        warnings: Vec::new(),
        next_id: 1,
        next_layer: 1,
        primary_font: None,
        printable_h_mm: 18.06,
        bg_x_mm: 0.0,
        bg_y_mm: 0.0,
        bg_w_mm: None,
        auto_length: true,
    };

    // Parse paper and background geometry.
    let paper = child_elem(sheet_node, NS_STYLE, "paper");
    let background = child_elem(sheet_node, NS_STYLE, "backGround");

    let orientation = paper
        .and_then(|p| p.attribute("orientation"))
        .unwrap_or("landscape");
    let is_portrait = orientation.eq_ignore_ascii_case("portrait");
    if is_portrait {
        ctx.warnings.push(
            "LBX sheet uses portrait orientation; imported onto horizontal continuous tape".into(),
        );
    }

    let auto_length = paper
        .and_then(|p| p.attribute("autoLength"))
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(true);
    ctx.auto_length = auto_length;

    let paper_width_mm = paper
        .and_then(|p| p.attribute("width"))
        .and_then(parse_length_mm);
    let paper_height_mm = paper
        .and_then(|p| p.attribute("height"))
        .and_then(parse_length_mm);
    let margin_left_mm = paper
        .and_then(|p| p.attribute("marginLeft"))
        .and_then(parse_length_mm)
        .unwrap_or(0.0);
    let margin_top_mm = paper
        .and_then(|p| p.attribute("marginTop"))
        .and_then(parse_length_mm)
        .unwrap_or(0.0);

    let requested_tape_mm = paper_width_mm.unwrap_or(24.0);
    let tape = snap_tape_width(requested_tape_mm, &mut ctx.warnings);
    let printable_h_mm = f64::from(tape.pixels) * IN_TO_MM / 180.0;
    ctx.printable_h_mm = printable_h_mm;

    if let Some(bg) = background {
        ctx.bg_x_mm = bg
            .attribute("x")
            .and_then(parse_length_mm)
            .unwrap_or(if is_portrait {
                margin_left_mm
            } else {
                margin_top_mm
            });
        ctx.bg_y_mm = bg
            .attribute("y")
            .and_then(parse_length_mm)
            .unwrap_or(if is_portrait {
                margin_top_mm
            } else {
                margin_left_mm
            });
        ctx.bg_w_mm = bg.attribute("width").and_then(parse_length_mm);
    } else {
        ctx.bg_x_mm = if is_portrait {
            margin_left_mm
        } else {
            margin_top_mm
        };
        ctx.bg_y_mm = if is_portrait {
            margin_top_mm
        } else {
            margin_left_mm
        };
        ctx.bg_w_mm = if is_portrait {
            paper_width_mm
        } else {
            paper_height_mm
        };
    }

    let mut elements = Vec::new();
    let mut max_right_mm: f64 = 0.0;

    if let Some(objects_node) = child_elem(sheet_node, NS_MAIN, "objects") {
        ctx.import_objects_into(objects_node, &mut elements, &mut max_right_mm, 0)?;
    }

    // Preserve fixed label length when autoLength="false" by appending an invisible
    // trailing padding allocation if content stops short of the printable width.
    if !auto_length
        && let Some(target_len_mm) = ctx.bg_w_mm
        && target_len_mm.is_finite()
        && target_len_mm > max_right_mm + 0.5
        && target_len_mm <= 2000.0
    {
        let pad_w = (target_len_mm - max_right_mm).max(0.1);
        let pad = LabelObject {
            scene: Some(ctx.alloc_scene()),
            sequence: None,
            border: None,
            frame: TextBox {
                width_mm: pad_w,
                height_mm: printable_h_mm,
                position: PositionMode::Absolute,
                x_mm: max_right_mm,
                y_mm: 0.0,
                gap_mm: 0.0,
                vertical_align: VerticalAlign::Center,
            },
            layout: Some(free_layout()),
            content_box: Some(ContentBox {
                width_mm: pad_w,
                height_mm: printable_h_mm,
                offset_x_mm: 0.0,
                offset_y_mm: 0.0,
            }),
            rotation: 0.0,
            flip_h: false,
            flip_v: false,
            content: ObjectContent::Padding,
        };
        elements.push(LabelElement::Object(pad));
    }

    let document = LabelDocument {
        version: DOCUMENT_VERSION,
        tape_width_mm: tape.width_mm,
        dpi: 180,
        font_name: ctx
            .primary_font
            .unwrap_or_else(|| options.default_font.clone()),
        font_margin: 0,
        flip_h: false,
        flip_v: false,
        elements,
    };

    for element in &document.elements {
        if let LabelElement::Object(obj) = element {
            obj.validate_features(document.version)?;
        }
    }

    Ok(LbxImportResult {
        document,
        warnings: ctx.warnings,
        sheet_name,
        available_sheets,
    })
}

struct ImportContext<'a> {
    archive: &'a ZipArchive<'a>,
    warnings: Vec<String>,
    next_id: u64,
    next_layer: i32,
    primary_font: Option<String>,
    printable_h_mm: f64,
    bg_x_mm: f64,
    bg_y_mm: f64,
    bg_w_mm: Option<f64>,
    auto_length: bool,
}

#[derive(Debug, Clone)]
struct ObjectStyle {
    x_mm: f64,
    y_mm: f64,
    width_mm: f64,
    height_mm: f64,
    rotation: f32,
    flip_h: bool,
    flip_v: bool,
    pen_visible: bool,
    pen_width_mm: f64,
    pen_pattern: StrokePattern,
    brush_fill: ShapeFill,
    object_name: Option<String>,
}

#[derive(Debug, Clone)]
struct ParsedFontInfo {
    family: Option<String>,
    size_pt: Option<f32>,
    bold: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
    effect: TextEffect,
}

impl Default for ParsedFontInfo {
    fn default() -> Self {
        Self {
            family: None,
            size_pt: None,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            effect: TextEffect::None,
        }
    }
}

impl<'a> ImportContext<'a> {
    fn alloc_scene(&mut self) -> Box<SceneOptions> {
        let scene = Box::new(SceneOptions {
            id: self.next_id,
            layer: self.next_layer,
            anchor: None,
        });
        self.next_id += 1;
        self.next_layer += 1;
        scene
    }

    fn record_font(&mut self, name: &str) {
        if self.primary_font.is_none() && !name.trim().is_empty() {
            self.primary_font = Some(name.trim().to_string());
        }
    }

    fn place_frame(&self, style: &ObjectStyle, clamp_edges: bool) -> (TextBox, ContentBox) {
        let raw_x = style.x_mm - self.bg_x_mm;
        let raw_y = style.y_mm - self.bg_y_mm;
        let raw_w = style.width_mm.max(0.2);
        let raw_h = style.height_mm.max(0.2);

        let x_mm = raw_x.max(0.0);
        let (y_mm, height_mm) = if clamp_edges {
            let top = raw_y.clamp(0.0, self.printable_h_mm);
            let bottom = (raw_y + raw_h).clamp(0.0, self.printable_h_mm);
            let h = (bottom - top).max(0.2).min(self.printable_h_mm);
            let y = top.min((self.printable_h_mm - h).max(0.0));
            (y, h)
        } else {
            let h = raw_h.min(self.printable_h_mm);
            let y = raw_y.clamp(0.0, (self.printable_h_mm - h).max(0.0));
            (y, h)
        };

        let frame = TextBox {
            width_mm: raw_w,
            height_mm,
            position: PositionMode::Absolute,
            x_mm,
            y_mm,
            gap_mm: 0.0,
            vertical_align: VerticalAlign::Center,
        };
        let content_box = ContentBox {
            width_mm: raw_w,
            height_mm,
            offset_x_mm: 0.0,
            offset_y_mm: 0.0,
        };
        (frame, content_box)
    }

    fn import_objects_into(
        &mut self,
        container: Node<'_, '_>,
        elements: &mut Vec<LabelElement>,
        max_right_mm: &mut f64,
        depth: usize,
    ) -> Result<()> {
        for obj in container.children().filter(|n| n.is_element()) {
            if is_elem(obj, NS_MAIN, "objectStyle") {
                continue;
            }
            if is_elem(obj, NS_MAIN, "group") {
                if depth >= MAX_GROUP_DEPTH {
                    return Err(RenderError::Layout(format!(
                        "LBX object groups exceed maximum nesting depth ({MAX_GROUP_DEPTH})"
                    )));
                }
                if let Some(style) = parse_object_style(obj)
                    && (style.rotation.abs() >= 0.5 || style.flip_h || style.flip_v)
                {
                    let hint = style
                        .object_name
                        .map(|n| format!(" '{n}'"))
                        .unwrap_or_default();
                    self.warnings.push(format!(
                        "Flattened rotated/flipped group{hint}; child positions kept in sheet coordinates"
                    ));
                }
                if let Some(inner) = child_elem(obj, NS_MAIN, "objects") {
                    self.import_objects_into(inner, elements, max_right_mm, depth + 1)?;
                } else {
                    self.import_objects_into(obj, elements, max_right_mm, depth + 1)?;
                }
                continue;
            }
            if let Some(imported) = self.import_object(obj)? {
                if elements.len() >= MAX_IMPORTED_OBJECTS {
                    return Err(RenderError::Layout(format!(
                        "LBX sheet exceeds maximum object count ({MAX_IMPORTED_OBJECTS})"
                    )));
                }
                let right = imported.frame.x_mm + imported.frame.width_mm;
                if right > *max_right_mm {
                    *max_right_mm = right;
                }
                elements.push(LabelElement::Object(imported));
            }
        }
        Ok(())
    }

    fn import_object(&mut self, node: Node<'_, '_>) -> Result<Option<LabelObject>> {
        let local = node.tag_name().name();
        let ns = node.tag_name().namespace();

        if is_elem(node, NS_TEXT, "text") {
            return self.import_text(node);
        }
        if is_elem(node, NS_IMAGE, "image") {
            return self.import_image(node);
        }
        if is_elem(node, NS_DRAW, "frame") {
            return self.import_frame(node);
        }
        if is_elem(node, NS_DRAW, "rectangle") {
            return self.import_shape(node, ShapeKind::Rectangle);
        }
        if is_elem(node, NS_DRAW, "roundRectangle") {
            return self.import_round_rectangle(node);
        }
        if is_elem(node, NS_DRAW, "ellipse") {
            return self.import_shape(node, ShapeKind::Ellipse);
        }
        if is_elem(node, NS_DRAW, "line") {
            return self.import_line(node);
        }
        if is_elem(node, NS_DRAW, "poly") {
            return self.import_poly(node);
        }
        if is_elem(node, NS_TABLE, "table") {
            return self.import_table(node);
        }
        if is_elem(node, NS_BARCODE, "barcode") {
            return self.import_barcode(node);
        }

        let name_hint = parse_object_style(node)
            .and_then(|s| s.object_name)
            .map(|n| format!(" '{n}'"))
            .unwrap_or_default();
        let kind = match ns {
            Some(uri) if uri.ends_with("/image") => format!("image:{local}"),
            Some(uri) if uri.ends_with("/draw") => format!("draw:{local}"),
            Some(uri) if uri.ends_with("/database") => format!("database:{local}"),
            _ => local.to_string(),
        };
        self.warnings.push(format!(
            "Skipped unsupported LBX object <{kind}>{name_hint}"
        ));
        Ok(None)
    }

    fn import_text(&mut self, node: Node<'_, '_>) -> Result<Option<LabelObject>> {
        let Some(style) = parse_object_style(node) else {
            self.warnings
                .push("Skipped text object without <pt:objectStyle>".into());
            return Ok(None);
        };

        let raw_text = child_elem(node, NS_MAIN, "data")
            .and_then(|n| n.text())
            .unwrap_or("");
        let content = normalize_newlines(raw_text);
        let base_font = child_elem(node, NS_TEXT, "ptFontInfo")
            .map(|n| parse_font_info(n, &mut self.warnings))
            .unwrap_or_default();
        if let Some(ref family) = base_font.family {
            self.record_font(family);
        }

        let text_align_node = child_elem(node, NS_TEXT, "textAlign");
        let text_style_node = child_elem(node, NS_TEXT, "textStyle");
        let text_control_node = child_elem(node, NS_TEXT, "textControl");

        let align_str = text_align_node
            .and_then(|n| n.attribute("horizontalAlignment"))
            .or_else(|| text_style_node.and_then(|n| n.attribute("align")))
            .unwrap_or("LEFT");
        let align = parse_text_align(align_str);

        let valign_str = text_align_node
            .and_then(|n| n.attribute("verticalAlignment"))
            .or_else(|| text_style_node.and_then(|n| n.attribute("verticalAlignment")))
            .unwrap_or("CENTER");
        let vertical_align = parse_vertical_align(valign_str);

        let vertical = text_style_node
            .and_then(|n| n.attribute("vertical"))
            .is_some_and(|v| v.eq_ignore_ascii_case("true"));

        let shrink = text_control_node
            .and_then(|n| n.attribute("shrink"))
            .is_some_and(|v| v.eq_ignore_ascii_case("true"));
        let control = text_control_node
            .and_then(|n| n.attribute("control"))
            .or_else(|| text_style_node.and_then(|n| n.attribute("control")))
            .unwrap_or("");
        let auto_size = shrink
            || control.eq_ignore_ascii_case("AUTOLEN")
            || control.eq_ignore_ascii_case("AUTOFIT");

        let font_size = if auto_size {
            None
        } else {
            base_font
                .size_pt
                .filter(|&s| s.is_finite() && (1.0..=512.0).contains(&s))
        };

        let mut styles = build_style_spans(
            node,
            &content,
            &base_font,
            self.primary_font.as_deref(),
            &mut self.warnings,
        );
        for span in &styles {
            if let Some(ref fam) = span.style.font_name {
                self.record_font(fam);
            }
        }
        // Drop redundant font_name equal to the document primary font.
        if let Some(ref primary) = self.primary_font {
            for span in &mut styles {
                if span.style.font_name.as_deref() == Some(primary.as_str()) {
                    span.style.font_name = None;
                }
            }
            styles.retain(|s| s.style != TextStyle::default());
        }

        let (mut frame, mut content_box) = self.place_frame(&style, false);
        // On fixed-length sheets, clamp shrink-to-fit text boxes that extend past
        // the printable area width so substituted fonts remain inside the label.
        if shrink
            && !self.auto_length
            && let Some(bg_w) = self.bg_w_mm
            && frame.x_mm < bg_w
            && frame.x_mm + frame.width_mm > bg_w
        {
            let clamped = (bg_w - frame.x_mm).max(0.5);
            frame.width_mm = clamped;
            content_box.width_mm = clamped;
        }
        frame.vertical_align = vertical_align;

        Ok(Some(LabelObject {
            scene: Some(self.alloc_scene()),
            sequence: None,
            border: None,
            frame,
            layout: Some(free_layout()),
            content_box: Some(content_box),
            rotation: style.rotation,
            flip_h: style.flip_h,
            flip_v: style.flip_v,
            content: ObjectContent::Text {
                content,
                font_size,
                line_spacing: DEFAULT_LINE_SPACING,
                styles,
                align,
                vertical,
                effect: base_font.effect,
            },
        }))
    }

    fn import_image(&mut self, node: Node<'_, '_>) -> Result<Option<LabelObject>> {
        let Some(style) = parse_object_style(node) else {
            self.warnings
                .push("Skipped image object without <pt:objectStyle>".into());
            return Ok(None);
        };

        let image_style = child_elem(node, NS_IMAGE, "imageStyle");
        let image_file = child_elem(node, NS_IMAGE, "imageFile");
        let file_name = image_style
            .and_then(|n| n.attribute("fileName"))
            .or_else(|| image_file.and_then(|n| n.attribute("fileName")))
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let Some(file_name) = file_name else {
            self.warnings
                .push("Skipped image object with no embedded fileName".into());
            return Ok(None);
        };

        let raw_bytes = match self
            .archive
            .read_entry_case_insensitive(file_name, MAX_ENTRY_BYTES)?
        {
            Some(bytes) => bytes,
            None => {
                self.warnings.push(format!(
                    "Skipped image '{file_name}': entry not found in LBX archive"
                ));
                return Ok(None);
            }
        };

        let mut img = image::load_from_memory(&raw_bytes).map_err(|e| {
            RenderError::Layout(format!("failed to decode LBX image '{file_name}': {e}"))
        })?;
        let (iw, ih) = img.dimensions();
        if iw == 0
            || ih == 0
            || iw > MAX_IMAGE_DIMENSION
            || ih > MAX_IMAGE_DIMENSION
            || u64::from(iw) * u64::from(ih) > MAX_IMAGE_PIXELS
        {
            return Err(RenderError::Layout(format!(
                "LBX image '{file_name}' has invalid dimensions ({iw}x{ih})"
            )));
        }

        // Apply optional trimming relative to <image:orgPos>.
        if let Some(istyle) = image_style
            && let Some(trim) = child_elem(istyle, NS_IMAGE, "trimming")
            && trim
                .attribute("flag")
                .is_some_and(|v| v.eq_ignore_ascii_case("true"))
            && let Some(org) = child_elem(istyle, NS_IMAGE, "orgPos")
        {
            img = apply_image_trimming(img, trim, org);
        }

        let mut rgba: RgbaImage = img.to_rgba8();

        // Apply optional color-key transparency.
        if let Some(istyle) = image_style
            && let Some(trans) = child_elem(istyle, NS_IMAGE, "transparent")
            && trans
                .attribute("flag")
                .is_some_and(|v| v.eq_ignore_ascii_case("true"))
            && let Some((kr, kg, kb)) = trans.attribute("color").and_then(parse_hex_rgb)
        {
            for px in rgba.pixels_mut() {
                let dr = px[0].abs_diff(kr);
                let dg = px[1].abs_diff(kg);
                let db = px[2].abs_diff(kb);
                if dr <= 8 && dg <= 8 && db <= 8 {
                    px[3] = 0;
                }
            }
        }

        // Apply optional reverse/invert flag.
        if let Some(istyle) = image_style
            && let Some(mono) = child_elem(istyle, NS_IMAGE, "mono")
            && mono
                .attribute("reverse")
                .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        {
            for px in rgba.pixels_mut() {
                if px[3] > 0 {
                    px[0] = 255 - px[0];
                    px[1] = 255 - px[1];
                    px[2] = 255 - px[2];
                }
            }
        }

        let mut png_bytes = Vec::new();
        let encoder = image::codecs::png::PngEncoder::new(Cursor::new(&mut png_bytes));
        encoder
            .write_image(
                rgba.as_raw(),
                rgba.width(),
                rgba.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| {
                RenderError::Layout(format!("failed to encode PNG for '{file_name}': {e}"))
            })?;

        let (frame, content_box) = self.place_frame(&style, false);
        let display_path = image_style
            .and_then(|n| n.attribute("originalName"))
            .and_then(|orig| orig.rsplit(['/', '\\']).next())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(file_name));

        Ok(Some(LabelObject {
            scene: Some(self.alloc_scene()),
            sequence: None,
            border: None,
            frame,
            layout: Some(free_layout()),
            content_box: Some(content_box),
            rotation: style.rotation,
            flip_h: style.flip_h,
            flip_v: style.flip_v,
            content: ObjectContent::Image {
                path: Some(display_path),
                image_data: png_bytes,
                bitmap: None,
                preserve_alpha: true,
                coverage: None,
                tone: Default::default(),
            },
        }))
    }

    fn import_frame(&mut self, node: Node<'_, '_>) -> Result<Option<LabelObject>> {
        let Some(style) = parse_object_style(node) else {
            self.warnings
                .push("Skipped frame object without <pt:objectStyle>".into());
            return Ok(None);
        };

        let frame_style_node = child_elem(node, NS_DRAW, "frameStyle");
        let category = frame_style_node
            .and_then(|n| n.attribute("category"))
            .unwrap_or("SIMPLE");
        let style_id = frame_style_node
            .and_then(|n| n.attribute("style"))
            .unwrap_or("0");
        let style_num: usize = style_id.parse().unwrap_or(0);

        let kind = match category.to_ascii_uppercase().as_str() {
            "SIMPLE" => match style_num {
                0 | 1 => FrameKind::Simple,
                2 => FrameKind::Double,
                3 => FrameKind::ThickThin,
                4 | 5 => FrameKind::Rounded,
                6 => FrameKind::Chamfered,
                7 => FrameKind::Notched,
                8 => FrameKind::Brackets,
                9 => FrameKind::Stitched,
                _ => {
                    self.warnings.push(format!(
                        "Frame style SIMPLE/{style_id} mapped to Simple frame"
                    ));
                    FrameKind::Simple
                }
            },
            _ => {
                // Clean-room decorative substitution (never copies Brother proprietary artwork).
                let decorative = [
                    FrameKind::CornerScrolls,
                    FrameKind::CornerStars,
                    FrameKind::CornerDiamonds,
                    FrameKind::PearlBorder,
                    FrameKind::Scalloped,
                    FrameKind::Badge,
                ];
                let picked = decorative[style_num % decorative.len()];
                self.warnings.push(format!(
                    "Decorative frame ({category} style {style_id}) uses Brother built-in artwork; substituted with clean-room '{}' frame",
                    picked.label()
                ));
                picked
            }
        };

        let (frame, content_box) = self.place_frame(&style, true);
        let corner_size_mm = (frame.height_mm * 0.18).clamp(1.2, 4.0);
        let stroke_width_mm = if style.pen_visible {
            style.pen_width_mm.clamp(0.15, 3.0)
        } else {
            0.35
        };

        Ok(Some(LabelObject {
            scene: Some(self.alloc_scene()),
            sequence: None,
            border: None,
            frame,
            layout: Some(free_layout()),
            content_box: Some(content_box),
            rotation: style.rotation,
            flip_h: style.flip_h,
            flip_v: style.flip_v,
            content: ObjectContent::Frame {
                style: FrameStyle {
                    kind,
                    fill: FrameFill::None,
                    stroke_width_mm,
                    corner_size_mm,
                },
            },
        }))
    }

    fn import_shape(&mut self, node: Node<'_, '_>, kind: ShapeKind) -> Result<Option<LabelObject>> {
        let Some(style) = parse_object_style(node) else {
            self.warnings
                .push("Skipped shape object without <pt:objectStyle>".into());
            return Ok(None);
        };
        let (frame, content_box) = self.place_frame(&style, false);
        let stroke_width_mm = if style.pen_visible {
            style.pen_width_mm.clamp(0.0, 20.0)
        } else {
            0.0
        };
        Ok(Some(LabelObject {
            scene: Some(self.alloc_scene()),
            sequence: None,
            border: None,
            frame,
            layout: Some(free_layout()),
            content_box: Some(content_box),
            rotation: style.rotation,
            flip_h: style.flip_h,
            flip_v: style.flip_v,
            content: ObjectContent::Shape {
                style: ShapeStyle {
                    kind,
                    fill: style.brush_fill,
                    stroke_width_mm,
                    pattern: style.pen_pattern,
                },
            },
        }))
    }

    fn import_round_rectangle(&mut self, node: Node<'_, '_>) -> Result<Option<LabelObject>> {
        let Some(style) = parse_object_style(node) else {
            self.warnings
                .push("Skipped rounded rectangle without <pt:objectStyle>".into());
            return Ok(None);
        };
        if style.brush_fill == ShapeFill::Ink {
            self.warnings
                .push("Filled rounded rectangle approximated as a solid rectangle".into());
            return self.import_shape(node, ShapeKind::Rectangle);
        }
        let rr_style = child_elem(node, NS_DRAW, "roundRectangleStyle");
        let radius_mm = rr_style
            .and_then(|n| n.attribute("rx").or_else(|| n.attribute("ry")))
            .and_then(parse_length_mm)
            .unwrap_or(2.0)
            .clamp(0.5, 50.0);
        let (frame, content_box) = self.place_frame(&style, false);
        let stroke_width_mm = if style.pen_visible {
            style.pen_width_mm.clamp(0.05, 20.0)
        } else {
            0.35
        };
        let fill = if style.brush_fill == ShapeFill::Paper {
            FrameFill::Paper
        } else {
            FrameFill::None
        };
        Ok(Some(LabelObject {
            scene: Some(self.alloc_scene()),
            sequence: None,
            border: None,
            frame,
            layout: Some(free_layout()),
            content_box: Some(content_box),
            rotation: style.rotation,
            flip_h: style.flip_h,
            flip_v: style.flip_v,
            content: ObjectContent::Frame {
                style: FrameStyle {
                    kind: FrameKind::Rounded,
                    fill,
                    stroke_width_mm,
                    corner_size_mm: radius_mm,
                },
            },
        }))
    }

    fn import_line(&mut self, node: Node<'_, '_>) -> Result<Option<LabelObject>> {
        let Some(mut style) = parse_object_style(node) else {
            self.warnings
                .push("Skipped line object without <pt:objectStyle>".into());
            return Ok(None);
        };

        let thickness_mm = if style.pen_visible {
            style.pen_width_mm.clamp(0.15, 20.0)
        } else {
            0.35
        };

        let (frame, content_box, rotation, flip_h, flip_v) = if let Some(((x1, y1), (x2, y2))) =
            extract_line_endpoints_mm(node, &style, thickness_mm)
        {
            let dx = x2 - x1;
            let dy = y2 - y1;
            let len = dx.hypot(dy).max(0.2);
            let angle_deg = dy.atan2(dx).to_degrees() as f32;
            let cx = (x1 + x2) / 2.0 - self.bg_x_mm;
            let cy = (y1 + y2) / 2.0 - self.bg_y_mm;
            let box_w = dx.abs().max(thickness_mm).max(0.2);
            let box_h = dy.abs().max(thickness_mm).max(0.2).min(self.printable_h_mm);
            let x_mm = (cx - box_w / 2.0).max(0.0);
            let y_mm = (cy - box_h / 2.0).clamp(0.0, (self.printable_h_mm - box_h).max(0.0));
            let frame = TextBox {
                width_mm: box_w,
                height_mm: box_h,
                position: PositionMode::Absolute,
                x_mm,
                y_mm,
                gap_mm: 0.0,
                vertical_align: VerticalAlign::Center,
            };
            let content_box = ContentBox {
                width_mm: len,
                height_mm: thickness_mm,
                offset_x_mm: 0.0,
                offset_y_mm: 0.0,
            };
            (frame, content_box, angle_deg, false, false)
        } else {
            style.height_mm = thickness_mm;
            let (frame, content_box) = self.place_frame(&style, false);
            (
                frame,
                content_box,
                style.rotation,
                style.flip_h,
                style.flip_v,
            )
        };

        Ok(Some(LabelObject {
            scene: Some(self.alloc_scene()),
            sequence: None,
            border: None,
            frame,
            layout: Some(free_layout()),
            content_box: Some(content_box),
            rotation,
            flip_h,
            flip_v,
            content: ObjectContent::Line {
                pattern: style.pen_pattern,
            },
        }))
    }

    fn import_poly(&mut self, node: Node<'_, '_>) -> Result<Option<LabelObject>> {
        if parse_object_style(node).is_none() {
            self.warnings
                .push("Skipped polygon object without <pt:objectStyle>".into());
            return Ok(None);
        }
        let point_count = node
            .descendants()
            .find(|n| is_elem(*n, NS_DRAW, "polyLinePoints"))
            .and_then(|n| n.attribute("points"))
            .map(|pts| pts.split_whitespace().count())
            .unwrap_or(0);
        match point_count {
            2 => self.import_line(node),
            3 => self.import_shape(node, ShapeKind::Triangle),
            _ => {
                self.warnings.push(format!(
                    "Polygon ({point_count} vertices) approximated as its bounding rectangle"
                ));
                self.import_shape(node, ShapeKind::Rectangle)
            }
        }
    }

    fn import_table(&mut self, node: Node<'_, '_>) -> Result<Option<LabelObject>> {
        let Some(style) = parse_object_style(node) else {
            self.warnings
                .push("Skipped table object without <pt:objectStyle>".into());
            return Ok(None);
        };

        let (frame, content_box) = self.place_frame(&style, true);
        let table_style = child_elem(node, NS_TABLE, "tableStyle");

        let mut col_positions: Vec<f64> = Vec::new();
        let mut row_positions: Vec<f64> = Vec::new();
        for gp in node
            .descendants()
            .filter(|n| is_elem(*n, NS_TABLE, "gridPosition"))
        {
            if let Some(x) = gp.attribute("x").and_then(parse_length_mm) {
                col_positions.push(x);
            }
            if let Some(y) = gp.attribute("y").and_then(parse_length_mm) {
                row_positions.push(y);
            }
        }

        let cell_nodes: Vec<Node<'_, '_>> = node
            .children()
            .filter(|n| is_elem(*n, NS_TABLE, "cell"))
            .collect();

        let declared_rows = table_style
            .and_then(|n| n.attribute("rows").or_else(|| n.attribute("row")))
            .and_then(|s| s.parse::<usize>().ok());
        let declared_cols = table_style
            .and_then(|n| n.attribute("columns").or_else(|| n.attribute("column")))
            .and_then(|s| s.parse::<usize>().ok());

        let max_cell_row = cell_nodes
            .iter()
            .filter_map(|c| {
                let r = c.attribute("row")?.parse::<usize>().ok()?;
                let span = c
                    .attribute("rowSpan")
                    .or_else(|| c.attribute("rowspan"))
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(1)
                    .max(1);
                Some(r + span)
            })
            .max()
            .unwrap_or(1);
        let max_cell_col = cell_nodes
            .iter()
            .filter_map(|c| {
                let col = c
                    .attribute("column")
                    .or_else(|| c.attribute("col"))?
                    .parse::<usize>()
                    .ok()?;
                let span = c
                    .attribute("colSpan")
                    .or_else(|| c.attribute("colspan"))
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(1)
                    .max(1);
                Some(col + span)
            })
            .max()
            .unwrap_or(1);

        let rows_count = declared_rows
            .unwrap_or(max_cell_row)
            .max(max_cell_row)
            .clamp(1, 64);
        let cols_count = declared_cols
            .unwrap_or(max_cell_col)
            .max(max_cell_col)
            .clamp(1, 64);

        let columns_mm = tracks_from_grid_positions(&col_positions, cols_count, frame.width_mm);
        let rows_mm = tracks_from_grid_positions(&row_positions, rows_count, frame.height_mm);

        let mut cells = Vec::new();
        for cell_node in cell_nodes {
            let row = cell_node
                .attribute("row")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            let col = cell_node
                .attribute("column")
                .or_else(|| cell_node.attribute("col"))
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            if row >= rows_count || col >= cols_count {
                continue;
            }
            let row_span = cell_node
                .attribute("rowSpan")
                .or_else(|| cell_node.attribute("rowspan"))
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(1)
                .clamp(1, rows_count - row);
            let col_span = cell_node
                .attribute("colSpan")
                .or_else(|| cell_node.attribute("colspan"))
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(1)
                .clamp(1, cols_count - col);

            let text_node = child_elem(cell_node, NS_TEXT, "text").unwrap_or(cell_node);
            let raw_text = child_elem(text_node, NS_MAIN, "data")
                .and_then(|n| n.text())
                .unwrap_or("");
            let content = normalize_newlines(raw_text);
            let base_font = child_elem(text_node, NS_TEXT, "ptFontInfo")
                .map(|n| parse_font_info(n, &mut self.warnings))
                .unwrap_or_default();
            if let Some(ref family) = base_font.family {
                self.record_font(family);
            }
            let text_align_node = child_elem(text_node, NS_TEXT, "textAlign");
            let text_style_node = child_elem(text_node, NS_TEXT, "textStyle");
            let align = parse_text_align(
                text_align_node
                    .and_then(|n| n.attribute("horizontalAlignment"))
                    .or_else(|| text_style_node.and_then(|n| n.attribute("align")))
                    .unwrap_or("CENTER"),
            );
            let vertical_align = parse_vertical_align(
                text_align_node
                    .and_then(|n| n.attribute("verticalAlignment"))
                    .or_else(|| text_style_node.and_then(|n| n.attribute("verticalAlignment")))
                    .unwrap_or("CENTER"),
            );
            let vertical = text_style_node
                .and_then(|n| n.attribute("vertical"))
                .is_some_and(|v| v.eq_ignore_ascii_case("true"));
            let mut styles = build_style_spans(
                text_node,
                &content,
                &base_font,
                self.primary_font.as_deref(),
                &mut self.warnings,
            );
            if let Some(ref primary) = self.primary_font {
                for span in &mut styles {
                    if span.style.font_name.as_deref() == Some(primary.as_str()) {
                        span.style.font_name = None;
                    }
                }
                styles.retain(|s| s.style != TextStyle::default());
            }

            cells.push(TableCell {
                row,
                col,
                row_span,
                col_span,
                content,
                font_size: None,
                align,
                vertical_align,
                line_spacing: DEFAULT_LINE_SPACING,
                styles,
                vertical,
                effect: base_font.effect,
            });
        }

        let outer_border_mm = if style.pen_visible {
            style.pen_width_mm.clamp(0.0, 20.0)
        } else {
            0.35
        };

        let table = TableData {
            columns_mm,
            rows_mm,
            outer_border_mm,
            outer_pattern: style.pen_pattern.clone(),
            inner_grid_mm: (outer_border_mm * 0.75).clamp(0.15, 20.0),
            inner_pattern: StrokePattern::default(),
            cell_padding_mm: 0.4,
            fill: if style.brush_fill == ShapeFill::Paper {
                FrameFill::Paper
            } else {
                FrameFill::None
            },
            cells,
        };
        table.validate()?;

        Ok(Some(LabelObject {
            scene: Some(self.alloc_scene()),
            sequence: None,
            border: None,
            frame,
            layout: Some(free_layout()),
            content_box: Some(content_box),
            rotation: style.rotation,
            flip_h: style.flip_h,
            flip_v: style.flip_v,
            content: ObjectContent::Table {
                table: Box::new(table),
            },
        }))
    }

    fn import_barcode(&mut self, node: Node<'_, '_>) -> Result<Option<LabelObject>> {
        let Some(style) = parse_object_style(node) else {
            self.warnings
                .push("Skipped barcode object without <pt:objectStyle>".into());
            return Ok(None);
        };
        let name_hint = style
            .object_name
            .as_deref()
            .map(|n| format!(" '{n}'"))
            .unwrap_or_default();

        let barcode_style = child_elem(node, NS_BARCODE, "barcodeStyle");
        let protocol = barcode_style
            .and_then(|n| n.attribute("protocol"))
            .unwrap_or("")
            .trim()
            .to_ascii_uppercase();
        let Some(symbology) = map_lbx_barcode_protocol(&protocol) else {
            self.warnings.push(format!(
                "Skipped unsupported barcode protocol '{protocol}'{name_hint}"
            ));
            return Ok(None);
        };

        let raw_data = child_elem(node, NS_MAIN, "data")
            .and_then(|n| n.text())
            .unwrap_or("")
            .trim()
            .to_string();
        if raw_data.is_empty() {
            self.warnings
                .push(format!("Skipped empty barcode object{name_hint}"));
            return Ok(None);
        }

        let human_readable = barcode_style
            .and_then(|n| n.attribute("humanReadable"))
            .map(|v| v.eq_ignore_ascii_case("true"))
            .unwrap_or(!symbology.is_2d());
        let quiet_zone = barcode_style
            .and_then(|n| n.attribute("margin"))
            .map(|v| v.eq_ignore_ascii_case("true"))
            .unwrap_or(true);
        let check_digit = barcode_style
            .and_then(|n| n.attribute("checkDigit"))
            .is_some_and(|v| v.eq_ignore_ascii_case("true"));
        let bearer_bar = barcode_style
            .and_then(|n| n.attribute("bearerBar"))
            .is_some_and(|v| v.eq_ignore_ascii_case("true"));

        let ecc_level = child_elem(node, NS_BARCODE, "qrcodeStyle")
            .and_then(|n| n.attribute("eccLevel"))
            .map(parse_lbx_qr_ecc)
            .unwrap_or(QrEccLevel::Medium);

        let spec = BarcodeSpec {
            symbology,
            data: raw_data,
            human_readable: if symbology.is_2d() {
                false
            } else {
                human_readable
            },
            quiet_zone,
            check_digit,
            bearer_bar,
            ecc_level,
            fill: FrameFill::Paper,
        };
        if let Err(err) = spec.validate() {
            self.warnings.push(format!(
                "Skipped invalid {protocol} barcode{name_hint}: {err}"
            ));
            return Ok(None);
        }

        let (frame, content_box) = self.place_frame(&style, false);
        Ok(Some(LabelObject {
            scene: Some(self.alloc_scene()),
            sequence: None,
            border: None,
            frame,
            layout: Some(free_layout()),
            content_box: Some(content_box),
            rotation: style.rotation,
            flip_h: style.flip_h,
            flip_v: style.flip_v,
            content: ObjectContent::Barcode {
                spec: Box::new(spec),
            },
        }))
    }
}

fn map_lbx_barcode_protocol(protocol: &str) -> Option<BarcodeSymbology> {
    match protocol {
        "CODE128" | "EAN128" | "GS1_128" | "GS1-128" => Some(BarcodeSymbology::Code128),
        "CODE39" => Some(BarcodeSymbology::Code39),
        "CODE93" => Some(BarcodeSymbology::Code93),
        "EAN13" | "EAN-13" | "ISBN" | "ISBN2" | "ISBN5" => Some(BarcodeSymbology::Ean13),
        "EAN8" | "EAN-8" => Some(BarcodeSymbology::Ean8),
        "UPCA" | "UPC-A" | "UPC_A" => Some(BarcodeSymbology::UpcA),
        "ITF" | "ITF25" | "I2OF5" => Some(BarcodeSymbology::Itf),
        "CODABAR" | "NW7" | "NW-7" => Some(BarcodeSymbology::Codabar),
        "QRCODE" | "QR" => Some(BarcodeSymbology::QrCode),
        "DATAMATRIX" | "DATA_MATRIX" => Some(BarcodeSymbology::DataMatrix),
        _ => None,
    }
}

fn parse_lbx_qr_ecc(raw: &str) -> QrEccLevel {
    match raw.trim().to_ascii_uppercase().as_str() {
        "7%" | "L" | "LOW" => QrEccLevel::Low,
        "25%" | "Q" | "QUARTILE" => QrEccLevel::Quartile,
        "30%" | "H" | "HIGH" => QrEccLevel::High,
        _ => QrEccLevel::Medium,
    }
}

fn free_layout() -> LayoutOptions {
    LayoutOptions {
        placement: Placement::Free,
        width: WidthSizing::Fixed,
        constrain: true,
        padding_mm: 0.0,
    }
}

fn is_elem(node: Node<'_, '_>, expected_ns: &str, expected_local: &str) -> bool {
    if !node.is_element() || node.tag_name().name() != expected_local {
        return false;
    }
    match node.tag_name().namespace() {
        Some(ns) => ns == expected_ns,
        None => true,
    }
}

fn child_elem<'a, 'input>(
    node: Node<'a, 'input>,
    expected_ns: &str,
    expected_local: &str,
) -> Option<Node<'a, 'input>> {
    node.children()
        .find(|n| is_elem(*n, expected_ns, expected_local))
}

fn parse_point_pair_mm(raw: &str) -> Option<(f64, f64)> {
    let mut parts = raw.split(',');
    let x = parse_length_mm(parts.next()?)?;
    let y = parse_length_mm(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some((x, y))
}

fn extract_line_endpoints_mm(
    node: Node<'_, '_>,
    style: &ObjectStyle,
    thickness_mm: f64,
) -> Option<((f64, f64), (f64, f64))> {
    // 1. Explicit 2-point polyline coordinates (<draw:polyLinePoints points="x1,y1 x2,y2"/>).
    if let Some(pts) = node
        .descendants()
        .find(|n| is_elem(*n, NS_DRAW, "polyLinePoints"))
        .and_then(|n| n.attribute("points"))
    {
        let parsed: Vec<(f64, f64)> = pts
            .split_whitespace()
            .filter_map(parse_point_pair_mm)
            .collect();
        if parsed.len() == 2 {
            return Some((parsed[0], parsed[1]));
        }
    }

    // 2. Explicit <draw:lineStyle> start/end attributes when present.
    let line_style = child_elem(node, NS_DRAW, "lineStyle");
    if let Some(ls) = line_style {
        if let (Some(p1), Some(p2)) = (
            ls.attribute("startPoint").and_then(parse_point_pair_mm),
            ls.attribute("endPoint").and_then(parse_point_pair_mm),
        ) {
            return Some((p1, p2));
        }
        if let (Some(x1), Some(y1), Some(x2), Some(y2)) = (
            ls.attribute("x1").and_then(parse_length_mm),
            ls.attribute("y1").and_then(parse_length_mm),
            ls.attribute("x2").and_then(parse_length_mm),
            ls.attribute("y2").and_then(parse_length_mm),
        ) {
            return Some(((x1, y1), (x2, y2)));
        }
    }

    // 3. Bounding-box vertical or diagonal inference when angle is not explicitly set.
    if style.rotation.abs() >= 0.5 {
        return None;
    }
    let threshold = (thickness_mm * 1.5).max(0.5);
    let has_w = style.width_mm > threshold;
    let has_h = style.height_mm > threshold;
    if !has_h {
        return None;
    }
    if !has_w {
        // Pure vertical line through bounding box center.
        let cx = style.x_mm + style.width_mm / 2.0;
        return Some(((cx, style.y_mm), (cx, style.y_mm + style.height_mm)));
    }
    // Diagonal line across the bounding box; respect direction/flip hints.
    let dir_up = line_style
        .and_then(|ls| ls.attribute("direction"))
        .is_some_and(|d| {
            let u = d.to_ascii_uppercase();
            u.contains("UP") || u.contains("BOTTOMLEFT") || u == "1"
        });
    let ascending = dir_up ^ style.flip_h ^ style.flip_v;
    if ascending {
        Some((
            (style.x_mm, style.y_mm + style.height_mm),
            (style.x_mm + style.width_mm, style.y_mm),
        ))
    } else {
        Some((
            (style.x_mm, style.y_mm),
            (style.x_mm + style.width_mm, style.y_mm + style.height_mm),
        ))
    }
}

fn parse_length_mm(raw: &str) -> Option<f64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let (num_str, factor) = if let Some(v) = s.strip_suffix("pt") {
        (v, PT_TO_MM)
    } else if let Some(v) = s.strip_suffix("mm") {
        (v, 1.0)
    } else if let Some(v) = s.strip_suffix("cm") {
        (v, CM_TO_MM)
    } else if let Some(v) = s.strip_suffix("in") {
        (v, IN_TO_MM)
    } else {
        (s, PT_TO_MM)
    };
    let val = num_str.trim().parse::<f64>().ok()?;
    val.is_finite().then_some(val * factor)
}

fn parse_points_f32(raw: &str) -> Option<f32> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let val = if let Some(v) = s.strip_suffix("pt") {
        v.trim().parse::<f64>().ok()?
    } else if let Some(v) = s.strip_suffix("mm") {
        v.trim().parse::<f64>().ok()? / PT_TO_MM
    } else {
        s.parse::<f64>().ok()?
    };
    val.is_finite().then_some(val as f32)
}

fn parse_hex_rgb(raw: &str) -> Option<(u8, u8, u8)> {
    let hex = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some((r, g, b))
}

fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn snap_tape_width(requested_mm: f64, warnings: &mut Vec<String>) -> ptouch_core::tape::TapeInfo {
    let supported = ptouch_core::tape::supported_tapes(180);
    let best = supported
        .iter()
        .copied()
        .min_by(|a, b| {
            let da = (f64::from(a.width_mm) - requested_mm).abs();
            let db = (f64::from(b.width_mm) - requested_mm).abs();
            da.total_cmp(&db)
        })
        .unwrap_or(ptouch_core::tape::TapeInfo {
            width_mm: 24,
            pixels: 128,
            margin_mm: 3.0,
        });

    if (f64::from(best.width_mm) - requested_mm).abs() > 1.5 {
        warnings.push(format!(
            "LBX media width {:.1} mm is not a standard TZe width; snapped to {} mm",
            requested_mm, best.width_mm
        ));
    }
    best
}

fn parse_object_style(node: Node<'_, '_>) -> Option<ObjectStyle> {
    let os = child_elem(node, NS_MAIN, "objectStyle")?;
    let x_mm = os.attribute("x").and_then(parse_length_mm).unwrap_or(0.0);
    let y_mm = os.attribute("y").and_then(parse_length_mm).unwrap_or(0.0);
    let width_mm = os
        .attribute("width")
        .and_then(parse_length_mm)
        .unwrap_or(10.0)
        .abs();
    let height_mm = os
        .attribute("height")
        .and_then(parse_length_mm)
        .unwrap_or(5.0)
        .abs();
    let rotation = os
        .attribute("angle")
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(0.0);
    let flip = os.attribute("flip").unwrap_or("NONE").to_ascii_uppercase();
    let (flip_h, flip_v) = match flip.as_str() {
        "HORIZONTAL" => (true, false),
        "VERTICAL" => (false, true),
        "BOTH" | "HORIZONTALVERTICAL" => (true, true),
        _ => (false, false),
    };

    let pen = child_elem(os, NS_MAIN, "pen");
    let pen_style = pen
        .and_then(|p| p.attribute("style"))
        .unwrap_or("NULL")
        .to_ascii_uppercase();
    let pen_visible = pen_style != "NULL" && pen_style != "NONE";
    let pen_width_mm = pen
        .and_then(|p| p.attribute("widthX").or_else(|| p.attribute("widthY")))
        .and_then(parse_length_mm)
        .unwrap_or(0.35);
    let pen_pattern = match pen_style.as_str() {
        "DASH" | "DASHDOT" | "DASHDOTDOT" => StrokePattern {
            kind: PatternKind::Dashed,
            ..Default::default()
        },
        "DOT" => StrokePattern {
            kind: PatternKind::Dotted,
            ..Default::default()
        },
        _ => StrokePattern::default(),
    };

    let brush = child_elem(os, NS_MAIN, "brush");
    let brush_style = brush
        .and_then(|b| b.attribute("style"))
        .unwrap_or("NULL")
        .to_ascii_uppercase();
    let brush_fill = if brush_style == "NULL" || brush_style == "NONE" {
        ShapeFill::None
    } else {
        match brush
            .and_then(|b| b.attribute("color"))
            .and_then(parse_hex_rgb)
        {
            Some((r, g, b)) if r > 220 && g > 220 && b > 220 => ShapeFill::Paper,
            _ => ShapeFill::Ink,
        }
    };

    let object_name = child_elem(os, NS_MAIN, "expanded")
        .and_then(|e| e.attribute("objectName"))
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    Some(ObjectStyle {
        x_mm,
        y_mm,
        width_mm,
        height_mm,
        rotation,
        flip_h,
        flip_v,
        pen_visible,
        pen_width_mm,
        pen_pattern,
        brush_fill,
        object_name,
    })
}

fn parse_font_info(node: Node<'_, '_>, warnings: &mut Vec<String>) -> ParsedFontInfo {
    let mut info = ParsedFontInfo::default();
    if let Some(lf) = child_elem(node, NS_TEXT, "logFont") {
        if let Some(name) = lf
            .attribute("name")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            info.family = Some(name.to_string());
        }
        info.italic = lf
            .attribute("italic")
            .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1");
        let weight: u32 = lf
            .attribute("weight")
            .and_then(|w| w.parse().ok())
            .unwrap_or(400);
        info.bold = weight >= 600;
    }
    if let Some(ext) = child_elem(node, NS_TEXT, "fontExt") {
        info.size_pt = ext
            .attribute("size")
            .or_else(|| ext.attribute("orgSize"))
            .and_then(parse_points_f32);
        let deco = ext
            .attribute("textDecoration")
            .unwrap_or("")
            .to_ascii_uppercase();
        info.underline = ext
            .attribute("underline")
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            || deco == "UNDERLINE";
        info.strikethrough = ext
            .attribute("strikeout")
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            || deco == "STRIKETHROUGH";
        if let Some(eff) = ext.attribute("effect") {
            info.effect = match eff.trim().to_ascii_uppercase().as_str() {
                "" | "NOEFFECT" | "NORMAL" | "NONE" => TextEffect::None,
                "OUTLINE" => TextEffect::Outline,
                "SHADOW" => TextEffect::Shadow,
                "SHADOWLIGHT" | "OUTLINESHADOW" | "OUTLINE_SHADOW" => TextEffect::OutlineShadow,
                "INVERT" | "REVERSE" => TextEffect::Invert,
                other => {
                    warnings.push(format!(
                        "Unsupported LBX text effect '{other}'; rendered without effect"
                    ));
                    TextEffect::None
                }
            };
        }
    }
    info
}

fn parse_text_align(raw: &str) -> TextAlign {
    match raw.trim().to_ascii_uppercase().as_str() {
        "CENTER" => TextAlign::Center,
        "RIGHT" => TextAlign::Right,
        _ => TextAlign::Left,
    }
}

fn parse_vertical_align(raw: &str) -> VerticalAlign {
    match raw.trim().to_ascii_uppercase().as_str() {
        "TOP" => VerticalAlign::Top,
        "BOTTOM" => VerticalAlign::Bottom,
        _ => VerticalAlign::Center,
    }
}

fn build_style_spans(
    text_node: Node<'_, '_>,
    content: &str,
    base: &ParsedFontInfo,
    primary_font: Option<&str>,
    warnings: &mut Vec<String>,
) -> Vec<StyleSpan> {
    let char_len = content.chars().count();
    if char_len == 0 {
        return Vec::new();
    }

    let items: Vec<Node<'_, '_>> = text_node
        .children()
        .filter(|n| is_elem(*n, NS_TEXT, "stringItem"))
        .collect();

    let mut spans = Vec::new();
    if !items.is_empty() {
        let mut cursor = 0usize;
        for item in items {
            if cursor >= char_len {
                break;
            }
            let len = item
                .attribute("charLen")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            if len == 0 {
                continue;
            }
            let end = (cursor + len).min(char_len);
            let run_font = child_elem(item, NS_TEXT, "ptFontInfo")
                .map(|n| parse_font_info(n, warnings))
                .unwrap_or_else(|| base.clone());
            let style = TextStyle {
                font_name: run_font.family.filter(|f| Some(f.as_str()) != primary_font),
                font_size: run_font.size_pt.filter(|s| {
                    Some(*s) != base.size_pt && s.is_finite() && (1.0..=512.0).contains(s)
                }),
                bold: run_font.bold,
                italic: run_font.italic,
                underline: run_font.underline,
                strikethrough: run_font.strikethrough,
            };
            if style != TextStyle::default() {
                spans.push(StyleSpan {
                    start: cursor,
                    end,
                    style,
                });
            }
            cursor = end;
        }
    } else {
        let style = TextStyle {
            font_name: base
                .family
                .clone()
                .filter(|f| Some(f.as_str()) != primary_font),
            font_size: None,
            bold: base.bold,
            italic: base.italic,
            underline: base.underline,
            strikethrough: base.strikethrough,
        };
        if style != TextStyle::default() {
            spans.push(StyleSpan {
                start: 0,
                end: char_len,
                style,
            });
        }
    }
    spans
}

fn apply_image_trimming(img: DynamicImage, trim: Node<'_, '_>, org: Node<'_, '_>) -> DynamicImage {
    let (Some(ox), Some(oy), Some(ow), Some(oh)) = (
        org.attribute("x").and_then(parse_length_mm),
        org.attribute("y").and_then(parse_length_mm),
        org.attribute("width").and_then(parse_length_mm),
        org.attribute("height").and_then(parse_length_mm),
    ) else {
        return img;
    };
    let (Some(tx), Some(ty), Some(tw), Some(th)) = (
        trim.attribute("trimOrgX").and_then(parse_length_mm),
        trim.attribute("trimOrgY").and_then(parse_length_mm),
        trim.attribute("trimOrgWidth").and_then(parse_length_mm),
        trim.attribute("trimOrgHeight").and_then(parse_length_mm),
    ) else {
        return img;
    };
    if ow <= 0.0 || oh <= 0.0 || tw <= 0.0 || th <= 0.0 {
        return img;
    }
    let (iw, ih) = img.dimensions();
    let rx = ((tx - ox) / ow).clamp(0.0, 1.0);
    let ry = ((ty - oy) / oh).clamp(0.0, 1.0);
    let rw = (tw / ow).clamp(0.0, 1.0 - rx);
    let rh = (th / oh).clamp(0.0, 1.0 - ry);
    let px = (rx * f64::from(iw)).round() as u32;
    let py = (ry * f64::from(ih)).round() as u32;
    let pw = ((rw * f64::from(iw)).round() as u32)
        .max(1)
        .min(iw.saturating_sub(px));
    let ph = ((rh * f64::from(ih)).round() as u32)
        .max(1)
        .min(ih.saturating_sub(py));
    if px == 0 && py == 0 && pw == iw && ph == ih {
        return img;
    }
    img.crop_imm(px, py, pw, ph)
}

fn tracks_from_grid_positions(positions: &[f64], count: usize, total_mm: f64) -> Vec<f64> {
    if positions.len() > count {
        let mut sorted = positions.to_vec();
        sorted.sort_by(f64::total_cmp);
        let mut tracks = Vec::with_capacity(count);
        for i in 0..count {
            let delta = (sorted[i + 1] - sorted[i]).clamp(0.5, 1000.0);
            tracks.push(delta);
        }
        return tracks;
    }
    let each = (total_mm / count as f64).clamp(0.5, 1000.0);
    vec![each; count]
}

// ---------------------------------------------------------------------------
// Minimal, hardened, zero-extra-dependency PKZIP reader (Store + Deflate)
// ---------------------------------------------------------------------------

struct ZipEntryMeta {
    compression_method: u16,
    crc32: u32,
    compressed_size: usize,
    uncompressed_size: usize,
    local_header_offset: usize,
}

struct ZipArchive<'a> {
    data: &'a [u8],
    entries: HashMap<String, ZipEntryMeta>,
}

impl<'a> ZipArchive<'a> {
    fn parse(data: &'a [u8]) -> Result<Self> {
        if data.len() < 22 {
            return Err(RenderError::Layout(
                "file is too small to be a valid .lbx ZIP archive".into(),
            ));
        }

        // Locate End of Central Directory (EOCD) scanning backwards up to 64 KiB + 22 bytes.
        let min_pos = data.len().saturating_sub(65_535 + 22);
        let mut eocd_pos = None;
        let mut pos = data.len() - 22;
        loop {
            if data[pos..pos + 4] == ZIP_EOCD_SIG {
                let comment_len = read_u16_le(data, pos + 20) as usize;
                if pos + 22 + comment_len == data.len() {
                    eocd_pos = Some(pos);
                    break;
                }
            }
            if pos == min_pos {
                break;
            }
            pos -= 1;
        }
        let eocd = eocd_pos.ok_or_else(|| {
            RenderError::Layout("not a valid .lbx ZIP archive (missing EOCD record)".into())
        })?;

        let disk_no = read_u16_le(data, eocd + 4);
        let cd_disk = read_u16_le(data, eocd + 6);
        if disk_no != 0 || cd_disk != 0 {
            return Err(RenderError::Layout(
                "multi-disk ZIP archives are not supported".into(),
            ));
        }
        let entry_count = read_u16_le(data, eocd + 10) as usize;
        if entry_count > MAX_ZIP_ENTRIES {
            return Err(RenderError::Layout(format!(
                "LBX archive has too many entries ({entry_count} > {MAX_ZIP_ENTRIES})"
            )));
        }
        let cd_size = read_u32_le(data, eocd + 12) as usize;
        let cd_offset = read_u32_le(data, eocd + 16) as usize;
        let cd_end = cd_offset
            .checked_add(cd_size)
            .ok_or_else(|| RenderError::Layout("corrupt ZIP central directory bounds".into()))?;
        if cd_end > eocd {
            return Err(RenderError::Layout(
                "ZIP central directory extends past EOCD".into(),
            ));
        }

        let mut entries = HashMap::with_capacity(entry_count);
        let mut total_uncompressed: usize = 0;
        let mut cursor = cd_offset;
        for _ in 0..entry_count {
            if cursor + 46 > cd_end || data[cursor..cursor + 4] != ZIP_CD_SIG {
                return Err(RenderError::Layout(
                    "corrupt ZIP central directory header".into(),
                ));
            }
            let flags = read_u16_le(data, cursor + 8);
            if flags & 0x0001 != 0 {
                return Err(RenderError::Layout(
                    "encrypted .lbx archives are not supported".into(),
                ));
            }
            let compression_method = read_u16_le(data, cursor + 10);
            let crc32 = read_u32_le(data, cursor + 16);
            let compressed_size = read_u32_le(data, cursor + 20) as usize;
            let uncompressed_size = read_u32_le(data, cursor + 24) as usize;
            let name_len = read_u16_le(data, cursor + 28) as usize;
            let extra_len = read_u16_le(data, cursor + 30) as usize;
            let comment_len = read_u16_le(data, cursor + 32) as usize;
            let local_header_offset = read_u32_le(data, cursor + 42) as usize;

            let name_start = cursor + 46;
            let next = name_start
                .checked_add(name_len)
                .and_then(|v| v.checked_add(extra_len))
                .and_then(|v| v.checked_add(comment_len))
                .ok_or_else(|| RenderError::Layout("corrupt ZIP central directory entry".into()))?;
            if next > cd_end {
                return Err(RenderError::Layout(
                    "ZIP central directory entry exceeds directory bounds".into(),
                ));
            }

            let raw_name = &data[name_start..name_start + name_len];
            let name = String::from_utf8_lossy(raw_name).into_owned();
            validate_entry_name(&name)?;

            total_uncompressed = total_uncompressed
                .checked_add(uncompressed_size)
                .filter(|&v| v <= MAX_TOTAL_DECOMPRESSED)
                .ok_or_else(|| {
                    RenderError::Layout(
                        "LBX archive exceeds maximum total uncompressed size".into(),
                    )
                })?;

            entries.insert(
                name,
                ZipEntryMeta {
                    compression_method,
                    crc32,
                    compressed_size,
                    uncompressed_size,
                    local_header_offset,
                },
            );
            cursor = next;
        }

        Ok(Self { data, entries })
    }

    fn read_entry(&self, name: &str, max_bytes: usize) -> Result<Option<Vec<u8>>> {
        let Some(meta) = self.entries.get(name) else {
            return Ok(None);
        };
        self.extract(name, meta, max_bytes).map(Some)
    }

    fn read_entry_case_insensitive(&self, name: &str, max_bytes: usize) -> Result<Option<Vec<u8>>> {
        if let Some(meta) = self.entries.get(name) {
            return self.extract(name, meta, max_bytes).map(Some);
        }
        let target = name.to_ascii_lowercase();
        let found = self
            .entries
            .iter()
            .find(|(k, _)| k.to_ascii_lowercase() == target);
        match found {
            Some((k, meta)) => self.extract(k, meta, max_bytes).map(Some),
            None => Ok(None),
        }
    }

    fn extract(&self, name: &str, meta: &ZipEntryMeta, max_bytes: usize) -> Result<Vec<u8>> {
        if meta.uncompressed_size > max_bytes {
            return Err(RenderError::Layout(format!(
                "LBX entry '{name}' exceeds maximum size ({max_bytes} bytes)"
            )));
        }
        let lfh = meta.local_header_offset;
        if lfh + 30 > self.data.len() || self.data[lfh..lfh + 4] != ZIP_LFH_SIG {
            return Err(RenderError::Layout(format!(
                "corrupt ZIP local file header for '{name}'"
            )));
        }
        let lfh_name_len = read_u16_le(self.data, lfh + 26) as usize;
        let lfh_extra_len = read_u16_le(self.data, lfh + 28) as usize;
        let data_start = lfh
            .checked_add(30)
            .and_then(|v| v.checked_add(lfh_name_len))
            .and_then(|v| v.checked_add(lfh_extra_len))
            .ok_or_else(|| RenderError::Layout("corrupt ZIP data offset".into()))?;
        let data_end = data_start
            .checked_add(meta.compressed_size)
            .ok_or_else(|| RenderError::Layout("corrupt ZIP compressed size".into()))?;
        if data_end > self.data.len() {
            return Err(RenderError::Layout(format!(
                "LBX entry '{name}' data exceeds archive bounds"
            )));
        }
        let slice = &self.data[data_start..data_end];

        let out = match meta.compression_method {
            0 => slice.to_vec(),
            8 => {
                let mut decoder = DeflateDecoder::new(slice);
                let mut buf = Vec::with_capacity(meta.uncompressed_size.min(65_536));
                let mut limited = (&mut decoder).take((max_bytes as u64) + 1);
                limited.read_to_end(&mut buf).map_err(|e| {
                    RenderError::Layout(format!("failed to decompress '{name}': {e}"))
                })?;
                if buf.len() > max_bytes {
                    return Err(RenderError::Layout(format!(
                        "decompressed LBX entry '{name}' exceeds maximum size ({max_bytes} bytes)"
                    )));
                }
                buf
            }
            other => {
                return Err(RenderError::Layout(format!(
                    "unsupported ZIP compression method {other} for '{name}'"
                )));
            }
        };

        if out.len() != meta.uncompressed_size {
            return Err(RenderError::Layout(format!(
                "LBX entry '{name}' size mismatch (expected {}, got {})",
                meta.uncompressed_size,
                out.len()
            )));
        }
        let mut hasher = crc32fast::Hasher::new();
        hasher.update(&out);
        let actual_crc = hasher.finalize();
        if actual_crc != meta.crc32 {
            return Err(RenderError::Layout(format!(
                "LBX entry '{name}' CRC-32 mismatch"
            )));
        }
        Ok(out)
    }
}

fn validate_entry_name(name: &str) -> Result<()> {
    if name.contains('\0')
        || name.starts_with('/')
        || name.starts_with('\\')
        || name.split(['/', '\\']).any(|seg| seg == "..")
    {
        return Err(RenderError::Layout(format!(
            "unsafe path in LBX archive: '{name}'"
        )));
    }
    Ok(())
}

fn read_u16_le(data: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([data[offset], data[offset + 1]])
}

fn read_u32_le(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::DeflateEncoder};
    use std::io::Write;

    /// Build a minimal valid PKZIP archive in memory for deterministic unit tests.
    fn build_zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for &(name, payload, deflate) in entries {
            let local_offset = out.len() as u32;
            let mut hasher = crc32fast::Hasher::new();
            hasher.update(payload);
            let crc = hasher.finalize();

            let (method, body): (u16, Vec<u8>) = if deflate {
                let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
                enc.write_all(payload).unwrap();
                (8, enc.finish().unwrap())
            } else {
                (0, payload.to_vec())
            };

            let name_bytes = name.as_bytes();
            // Local file header.
            out.extend_from_slice(&ZIP_LFH_SIG);
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(body.len() as u32).to_le_bytes());
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(&body);

            // Central directory entry.
            cd.extend_from_slice(&ZIP_CD_SIG);
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&method.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&crc.to_le_bytes());
            cd.extend_from_slice(&(body.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&local_offset.to_le_bytes());
            cd.extend_from_slice(name_bytes);
        }

        let cd_offset = out.len() as u32;
        let cd_size = cd.len() as u32;
        out.extend_from_slice(&cd);
        // EOCD.
        out.extend_from_slice(&ZIP_EOCD_SIG);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn tiny_tiff_bytes() -> Vec<u8> {
        let img = RgbaImage::from_fn(8, 8, |x, y| {
            if (x + y) % 2 == 0 {
                image::Rgba([0, 0, 0, 255])
            } else {
                image::Rgba([255, 255, 255, 0])
            }
        });
        let mut buf = Vec::new();
        let enc = image::codecs::tiff::TiffEncoder::new(Cursor::new(&mut buf));
        enc.write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
        buf
    }

    #[test]
    fn rejects_legacy_ole2_and_path_traversal() {
        let mut ole = Vec::from(OLE2_MAGIC.as_slice());
        ole.extend_from_slice(&[0u8; 64]);
        let err = import_lbx_bytes(&ole).unwrap_err().to_string();
        assert!(err.contains("OLE2"), "{err}");

        let evil = build_zip(&[("../evil.xml", b"<x/>", false)]);
        let err = import_lbx_bytes(&evil).unwrap_err().to_string();
        assert!(err.contains("unsafe path"), "{err}");
    }

    #[test]
    fn imports_frame_text_image_table_vertical_effects_and_warns_on_unsupported() {
        let xml = r##"<?xml version="1.0" encoding="UTF-8"?>
<pt:document xmlns:pt="http://schemas.brother.info/ptouch/2007/lbx/main"
             xmlns:style="http://schemas.brother.info/ptouch/2007/lbx/style"
             xmlns:text="http://schemas.brother.info/ptouch/2007/lbx/text"
             xmlns:draw="http://schemas.brother.info/ptouch/2007/lbx/draw"
             xmlns:image="http://schemas.brother.info/ptouch/2007/lbx/image"
             xmlns:barcode="http://schemas.brother.info/ptouch/2007/lbx/barcode"
             xmlns:table="http://schemas.brother.info/ptouch/2007/lbx/table"
             version="1.1">
  <pt:body currentSheet="Sheet 1">
    <style:sheet name="Sheet 1">
      <style:paper width="68.0pt" height="180.0pt" orientation="landscape" autoLength="false"/>
      <style:backGround x="5.7pt" y="8.4pt" width="168.0pt" height="51.2pt"/>
      <pt:objects>
        <draw:frame>
          <pt:objectStyle x="6.2pt" y="6.9pt" width="108.0pt" height="54.0pt" angle="0" flip="NONE">
            <pt:pen style="NULL" widthX="1.0pt" color="#000000"/>
          </pt:objectStyle>
          <draw:frameStyle category="SPECIAL2" style="10"/>
        </draw:frame>
        <text:text>
          <pt:objectStyle x="12.0pt" y="10.0pt" width="40.0pt" height="40.0pt" angle="0" flip="NONE"/>
          <text:ptFontInfo>
            <text:logFont name="TestFont" italic="false" weight="400"/>
            <text:fontExt effect="OUTLINE" underline="0" strikeout="0" size="12.0pt"/>
          </text:ptFontInfo>
          <text:textControl shrink="true"/>
          <text:textAlign horizontalAlignment="CENTER" verticalAlignment="CENTER"/>
          <text:textStyle vertical="true"/>
          <text:stringItem charLen="2">
            <text:ptFontInfo>
              <text:logFont name="TestFont" italic="false" weight="700"/>
              <text:fontExt effect="OUTLINE" underline="0" strikeout="0" size="12.0pt"/>
            </text:ptFontInfo>
          </text:stringItem>
          <pt:data>AB</pt:data>
        </text:text>
        <image:image>
          <pt:objectStyle x="60.0pt" y="12.0pt" width="24.0pt" height="24.0pt" angle="0" flip="NONE"/>
          <image:imageStyle originalName="/tmp/icon.png" fileName="Object1.tif">
            <image:transparent flag="false" color="#FFFFFF"/>
            <image:trimming flag="false"/>
            <image:mono reverse="0"/>
          </image:imageStyle>
        </image:image>
        <table:table>
          <pt:objectStyle x="90.0pt" y="10.0pt" width="60.0pt" height="40.0pt" angle="0" flip="NONE">
            <pt:pen style="INSIDEFRAME" widthX="1.0pt" color="#000000"/>
          </pt:objectStyle>
          <table:tableStyle rows="2" columns="2"/>
          <table:cell row="0" column="0" colSpan="2">
            <text:text>
              <text:ptFontInfo>
                <text:logFont name="TestFont" weight="700"/>
                <text:fontExt effect="INVERT" size="10.0pt"/>
              </text:ptFontInfo>
              <pt:data>HDR</pt:data>
            </text:text>
          </table:cell>
          <table:cell row="1" column="0">
            <text:text><pt:data>C1</pt:data></text:text>
          </table:cell>
          <table:cell row="1" column="1">
            <text:text><pt:data>C2</pt:data></text:text>
          </table:cell>
        </table:table>
        <barcode:barcode>
          <pt:objectStyle x="152.0pt" y="12.0pt" width="14.0pt" height="14.0pt">
            <pt:expanded objectName="QR1"/>
          </pt:objectStyle>
          <barcode:barcodeStyle protocol="QRCODE" margin="true"/>
          <barcode:qrcodeStyle eccLevel="25%"/>
          <pt:data>https://example.com</pt:data>
        </barcode:barcode>
        <barcode:barcode>
          <pt:objectStyle x="155.0pt" y="28.0pt" width="10.0pt" height="10.0pt">
            <pt:expanded objectName="UnsupportedBarcode"/>
          </pt:objectStyle>
          <barcode:barcodeStyle protocol="PDF417"/>
          <pt:data>DATA</pt:data>
        </barcode:barcode>
      </pt:objects>
    </style:sheet>
  </pt:body>
</pt:document>"##;

        let tiff = tiny_tiff_bytes();
        let zip = build_zip(&[
            ("label.xml", xml.as_bytes(), true),
            ("Object1.tif", &tiff, true),
        ]);

        let result = import_lbx_bytes(&zip).unwrap();
        assert_eq!(result.sheet_name, "Sheet 1");
        assert_eq!(result.document.version, DOCUMENT_VERSION);
        assert_eq!(result.document.tape_width_mm, 24);
        assert_eq!(result.document.font_name, "TestFont");

        // Expect: Frame, Text, Image, Table, QR Barcode, plus trailing fixed-length Padding.
        assert_eq!(result.document.elements.len(), 6);
        assert!(matches!(
            result.document.elements[0].as_object().unwrap().content,
            ObjectContent::Frame { .. }
        ));
        assert!(matches!(
            &result.document.elements[1].as_object().unwrap().content,
            ObjectContent::Text {
                content,
                vertical: true,
                effect: TextEffect::Outline,
                styles,
                ..
            } if content == "AB" && styles.len() == 1 && styles[0].style.bold
        ));
        assert!(matches!(
            &result.document.elements[2].as_object().unwrap().content,
            ObjectContent::Image {
                image_data,
                preserve_alpha: true,
                ..
            } if image_data.starts_with(b"\x89PNG\r\n\x1a\n")
        ));
        assert!(matches!(
            &result.document.elements[3].as_object().unwrap().content,
            ObjectContent::Table { table }
                if table.rows_mm.len() == 2
                && table.columns_mm.len() == 2
                && table.cells.len() == 3
                && table.cells[0].col_span == 2
                && table.cells[0].effect == TextEffect::Invert
        ));
        assert!(matches!(
            &result.document.elements[4].as_object().unwrap().content,
            ObjectContent::Barcode { spec }
                if spec.symbology == BarcodeSymbology::QrCode
                && spec.data == "https://example.com"
                && spec.ecc_level == QrEccLevel::Quartile
        ));
        assert!(matches!(
            result.document.elements[5].as_object().unwrap().content,
            ObjectContent::Padding
        ));

        // Expect warnings for decorative frame substitution and unsupported PDF417 barcode.
        assert!(
            result
                .warnings
                .iter()
                .any(|w| w.contains("Decorative frame")),
            "{:?}",
            result.warnings
        );
        assert!(
            result
                .warnings
                .iter()
                .any(|w| w.contains("PDF417") && w.contains("UnsupportedBarcode")),
            "{:?}",
            result.warnings
        );

        // Must serialize to TOML and round-trip cleanly!
        let toml = result.document.to_toml_string().unwrap();
        let reparsed = LabelDocument::from_toml_str(&toml).unwrap();
        assert_eq!(reparsed.elements.len(), 6);
    }

    #[test]
    fn recursively_unpacks_groups_and_computes_diagonal_line_angles() {
        let xml = r##"<?xml version="1.0" encoding="UTF-8"?>
<pt:document xmlns:pt="http://schemas.brother.info/ptouch/2007/lbx/main"
             xmlns:style="http://schemas.brother.info/ptouch/2007/lbx/style"
             xmlns:text="http://schemas.brother.info/ptouch/2007/lbx/text"
             xmlns:draw="http://schemas.brother.info/ptouch/2007/lbx/draw"
             version="1.1">
  <pt:body currentSheet="Sheet 1">
    <style:sheet name="Sheet 1">
      <style:paper width="68.0pt" height="140.0pt" orientation="landscape" autoLength="true"/>
      <style:backGround x="0pt" y="0pt" width="140pt" height="51.2pt"/>
      <pt:objects>
        <pt:group>
          <pt:objectStyle x="5pt" y="5pt" width="100pt" height="40pt" angle="0" flip="NONE"/>
          <pt:objects>
            <text:text>
              <pt:objectStyle x="10pt" y="10pt" width="30pt" height="14pt"/>
              <pt:data>Grouped</pt:data>
            </text:text>
            <pt:group>
              <pt:objectStyle x="45pt" y="5pt" width="50pt" height="40pt" angle="0" flip="NONE"/>
              <pt:objects>
                <draw:line>
                  <pt:objectStyle x="50pt" y="10pt" width="20pt" height="20pt" angle="0" flip="NONE">
                    <pt:pen style="INSIDEFRAME" widthX="1.0pt" color="#000000"/>
                  </pt:objectStyle>
                </draw:line>
                <draw:line>
                  <pt:objectStyle x="75pt" y="10pt" width="20pt" height="20pt" angle="0" flip="HORIZONTAL">
                    <pt:pen style="INSIDEFRAME" widthX="1.0pt" color="#000000"/>
                  </pt:objectStyle>
                </draw:line>
              </pt:objects>
            </pt:group>
          </pt:objects>
        </pt:group>
        <draw:poly>
          <pt:objectStyle x="100pt" y="10pt" width="20pt" height="20pt" angle="0" flip="NONE">
            <pt:pen style="INSIDEFRAME" widthX="1.0pt" color="#000000"/>
          </pt:objectStyle>
          <draw:polyStyle shape="POLYLINE">
            <draw:polyLinePoints points="100pt,30pt 120pt,10pt"/>
          </draw:polyStyle>
        </draw:poly>
      </pt:objects>
    </style:sheet>
  </pt:body>
</pt:document>"##;

        let zip = build_zip(&[("label.xml", xml.as_bytes(), true)]);
        let result = import_lbx_bytes(&zip).unwrap();
        assert_eq!(result.document.elements.len(), 4);
        assert!(matches!(
            &result.document.elements[0].as_object().unwrap().content,
            ObjectContent::Text { content, .. } if content == "Grouped"
        ));

        // Downward 45-degree diagonal line (width == height == 20pt).
        let diag_down = result.document.elements[1].as_object().unwrap();
        assert!(matches!(diag_down.content, ObjectContent::Line { .. }));
        assert!(
            (diag_down.rotation - 45.0).abs() < 0.1,
            "got {}",
            diag_down.rotation
        );
        let expected_len = (20.0 * PT_TO_MM) * 2.0_f64.sqrt();
        assert!((diag_down.content_box.as_ref().unwrap().width_mm - expected_len).abs() < 0.05);

        // Horizontally flipped diagonal slopes upward (-45 degrees).
        let diag_up = result.document.elements[2].as_object().unwrap();
        assert!(
            (diag_up.rotation - (-45.0)).abs() < 0.1,
            "got {}",
            diag_up.rotation
        );

        // 2-point polyline from (100pt,30pt) to (120pt,10pt) also slopes upward (-45 degrees).
        let poly_line = result.document.elements[3].as_object().unwrap();
        assert!(matches!(poly_line.content, ObjectContent::Line { .. }));
        assert!(
            (poly_line.rotation - (-45.0)).abs() < 0.1,
            "got {}",
            poly_line.rotation
        );
    }

    #[test]
    fn rejects_excessively_nested_groups() {
        let mut inner = String::new();
        for _ in 0..=MAX_GROUP_DEPTH {
            inner.push_str("<pt:group><pt:objects>");
        }
        for _ in 0..=MAX_GROUP_DEPTH {
            inner.push_str("</pt:objects></pt:group>");
        }
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<pt:document xmlns:pt="http://schemas.brother.info/ptouch/2007/lbx/main"
             xmlns:style="http://schemas.brother.info/ptouch/2007/lbx/style" version="1.1">
  <pt:body currentSheet="Sheet 1">
    <style:sheet name="Sheet 1">
      <style:paper width="68.0pt" height="100.0pt" orientation="landscape" autoLength="true"/>
      <style:backGround x="0pt" y="0pt" width="100pt" height="51.2pt"/>
      <pt:objects>{inner}</pt:objects>
    </style:sheet>
  </pt:body>
</pt:document>"#
        );
        let zip = build_zip(&[("label.xml", xml.as_bytes(), false)]);
        let err = import_lbx_bytes(&zip).unwrap_err().to_string();
        assert!(err.contains("maximum nesting depth"), "{err}");
    }
}
