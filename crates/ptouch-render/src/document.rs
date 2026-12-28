// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Label document model and shared element rendering.
//!
//! A [`LabelDocument`] is the serializable description of a label: global tape
//! and font settings plus an ordered list of [`LabelElement`]s. The same model
//! drives both the GUI canvas and command-line rendering, so a design composed
//! in one can be reproduced exactly in the other.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::path::PathBuf;

use log::error;
use serde::{Deserialize, Serialize};

use crate::RenderError;
use crate::Result;
use crate::bitmap::LabelBitmap;
use crate::compose;
use crate::image_loader::{self, ImageLoadOptions};
use crate::text::{TextAlign, TextRenderer};

pub use crate::layout::{
    ContentBox, ContentGeometry, ElementBounds, PositionMode, RenderedLabel, TextBox,
    VerticalAlign, render_document, render_document_with_margins, render_document_with_width,
};

/// Newest supported on-disk layout format version.
pub const DOCUMENT_VERSION: u32 = 16;
/// Empty layouts start at v4; content features raise the version when needed.
pub const DEFAULT_DOCUMENT_VERSION: u32 = 4;

/// Default design resolution for layouts saved before the dpi field existed.
fn default_dpi() -> u16 {
    180
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// A complete label design: global settings plus an ordered element list.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LabelDocument {
    /// Layout format version. See [`DOCUMENT_VERSION`].
    pub version: u32,
    /// Tape width in millimeters the design was created for.
    pub tape_width_mm: u8,
    /// Resolution used for offline rendering. Physical object frames are
    /// converted at the output device's DPI when printing. Legacy pixel
    /// dimensions retain their original behavior. Defaults to 180 dpi.
    #[serde(default = "default_dpi")]
    pub dpi: u16,
    /// Font family name used for text elements.
    pub font_name: String,
    /// Font top/bottom margin in pixels.
    pub font_margin: u32,
    /// Mirror the whole composed label left-right (horizontal). Applied once,
    /// after all elements are composed, independently of per-element flips.
    #[serde(default)]
    pub flip_h: bool,
    /// Mirror the whole composed label top-bottom (vertical). Applied once,
    /// after all elements are composed, independently of per-element flips.
    #[serde(default)]
    pub flip_v: bool,
    /// Elements in composition order; relative placement follows this order.
    pub elements: Vec<LabelElement>,
}

impl LabelDocument {
    /// Serialize the document to a TOML string.
    pub fn to_toml_string(&self) -> Result<String> {
        // Never write positioning fields under v1: older builds would silently
        // ignore them. Ordinary v1 documents can still round-trip as v1.
        let mut doc = self.clone();
        for element in &doc.elements {
            if let Some(LabelObject {
                content:
                    ObjectContent::Text {
                        content, styles, ..
                    },
                ..
            }) = element.as_object()
            {
                crate::styled_text::validate_spans(content, styles)?;
            }
            doc.version = doc.version.max(element.minimum_version());
        }
        for object in doc.elements.iter().filter_map(LabelElement::as_object) {
            object.validate_features(doc.version)?;
        }
        crate::sequence::validate(&doc.elements, doc.version)?;
        crate::scene::validate(&doc.elements, doc.version)?;
        Ok(toml::to_string(&doc)?)
    }

    /// Parse a document from a TOML string.
    ///
    /// Rejects an unsupported format version and decodes every embedded image
    /// into its render cache, so the returned document is ready to render.
    pub fn from_toml_str(text: &str) -> Result<Self> {
        let mut doc: LabelDocument = toml::from_str(text)?;
        doc.validate_and_decode()?;
        Ok(doc)
    }

    pub(crate) fn validate_and_decode(&mut self) -> Result<()> {
        let doc = self;
        if doc.version == 0 || doc.version > DOCUMENT_VERSION {
            return Err(RenderError::Layout(format!(
                "unsupported layout version {} (this build supports up to {})",
                doc.version, DOCUMENT_VERSION
            )));
        }
        if doc.version < 2 && doc.has_text_boxes() {
            return Err(RenderError::Layout(
                "text boxes require layout version 2".into(),
            ));
        }
        if doc.version < 3
            && doc
                .elements
                .iter()
                .any(|element| element.as_object().is_some())
        {
            return Err(RenderError::Layout(
                "free-layout objects require layout version 3".into(),
            ));
        }
        if doc.dpi == 0 {
            return Err(RenderError::Layout(
                "design dpi must be greater than zero".into(),
            ));
        }
        if doc.version < 4 && doc.has_content_boxes() {
            return Err(RenderError::Layout(
                "independent content boxes require layout version 4".into(),
            ));
        }
        for object in doc.elements.iter().filter_map(LabelElement::as_object) {
            object.validate_features(doc.version)?;
            crate::object_layout::validate(object, doc.version)?;
            if let ObjectContent::Text {
                content,
                styles,
                line_spacing,
                ..
            } = &object.content
            {
                crate::styled_text::validate_spans(content, styles)?;
                crate::styled_text::validate_version(styles, doc.version)?;
                crate::text::validate_line_spacing(*line_spacing)?;
                if *line_spacing != crate::text::DEFAULT_LINE_SPACING && doc.version < 5 {
                    return Err(RenderError::Layout(
                        "custom line spacing requires layout version 5".into(),
                    ));
                }
            }
            if let Some(content_box) = &object.content_box {
                content_box.validate()?;
            }
        }
        crate::sequence::validate(&doc.elements, doc.version)?;
        crate::scene::validate(&doc.elements, doc.version)?;
        doc.decode_image_caches()?;
        Ok(())
    }

    fn has_text_boxes(&self) -> bool {
        self.elements.iter().any(|element| {
            matches!(
                element,
                LabelElement::Text {
                    text_box: Some(_),
                    ..
                }
            )
        })
    }

    fn has_content_boxes(&self) -> bool {
        self.elements
            .iter()
            .filter_map(LabelElement::as_object)
            .any(|object| object.content_box.is_some())
    }

    /// Decode every image element's embedded bytes into its render cache.
    ///
    /// Returns an error if any embedded image cannot be decoded, so a corrupt
    /// layout fails loudly rather than rendering blank.
    pub fn decode_image_caches(&mut self) -> Result<()> {
        for element in &mut self.elements {
            if let Some(LabelObject {
                content:
                    ObjectContent::Image {
                        image_data,
                        bitmap,
                        preserve_alpha,
                        coverage,
                        tone,
                        ..
                    },
                ..
            }) = element.as_object_mut()
            {
                let opts = tone.to_load_options(None);
                if *preserve_alpha {
                    if coverage.is_none() || bitmap.is_none() {
                        let layer = image_loader::load_layer_from_reader(
                            Cursor::new(image_data.as_slice()),
                            &opts,
                        )?;
                        *bitmap = Some(layer.ink);
                        *coverage = layer.coverage.map(Box::new);
                    }
                } else if bitmap.is_none() && !image_data.is_empty() {
                    let decoded = image_loader::load_image_from_reader(
                        Cursor::new(image_data.as_slice()),
                        &opts,
                    )?;
                    *bitmap = Some(decoded);
                }
                continue;
            }
            if let Some((image_data, bitmap)) = element.image_data_and_cache_mut()
                && bitmap.is_none()
                && !image_data.is_empty()
            {
                let decoded = image_loader::load_image_from_reader(
                    Cursor::new(image_data.as_slice()),
                    &ImageLoadOptions::default(),
                )?;
                *bitmap = Some(decoded);
            }
        }
        Ok(())
    }

    /// Collect the unique `{{name}}` placeholder names used in text elements
    /// and table cells.
    ///
    /// The result is sorted for stable display and de-duplication.
    pub fn placeholders(&self) -> Vec<String> {
        let mut names = BTreeSet::new();
        for element in &self.elements {
            if let Some(content) = element.text_content() {
                collect_placeholder_names(content, &mut names);
            }
            if let Some(LabelObject {
                content: ObjectContent::Table { table },
                ..
            }) = element.as_object()
            {
                for cell in &table.cells {
                    collect_placeholder_names(&cell.content, &mut names);
                }
            }
            if let Some(LabelObject {
                content: ObjectContent::Barcode { spec },
                ..
            }) = element.as_object()
            {
                collect_placeholder_names(&spec.data, &mut names);
            }
        }
        names.into_iter().collect()
    }

    /// Replace `{{name}}` placeholders in all text elements and table cells
    /// using `values`.
    ///
    /// A placeholder with no matching value is replaced with an empty string;
    /// callers that want to reject missing values should check
    /// [`LabelDocument::placeholders`] against the provided keys first.
    pub fn apply_values(&mut self, values: &BTreeMap<String, String>) {
        for element in &mut self.elements {
            if let Some(LabelObject {
                content:
                    ObjectContent::Text {
                        content, styles, ..
                    },
                ..
            }) = element.as_object_mut()
                && !styles.is_empty()
            {
                apply_values_to_styled(content, styles, values);
                continue;
            }
            if let Some(LabelObject {
                content: ObjectContent::Table { table },
                ..
            }) = element.as_object_mut()
            {
                for cell in &mut table.cells {
                    if !cell.styles.is_empty() {
                        apply_values_to_styled(&mut cell.content, &mut cell.styles, values);
                    } else {
                        cell.content = substitute_placeholders(&cell.content, |name| {
                            values.get(name).cloned()
                        });
                    }
                }
                continue;
            }
            if let Some(LabelObject {
                content: ObjectContent::Barcode { spec },
                ..
            }) = element.as_object_mut()
            {
                spec.data = substitute_placeholders(&spec.data, |name| values.get(name).cloned());
                continue;
            }
            if let Some(content) = element.text_content_mut() {
                *content = substitute_placeholders(content, |name| values.get(name).cloned());
            }
        }
    }

    /// Explicitly convert the current layout into editable physical objects.
    ///
    /// Existing physical geometry is preserved exactly; legacy pixel positions
    /// and sizes (including padding) are frozen at the supplied output DPI.
    /// Text and image content stays editable; legacy auto
    /// sizing and image cropping can change under the new fixed-frame fitting
    /// rules. Opening or saving an old document never invokes this conversion.
    /// Empty legacy text and zero-width padding receive selectable frames
    /// inside the existing extent, preserving whole-label mirror positions.
    /// If the original label has no extent, empty text gets a default frame.
    pub fn convert_to_free_layout(
        &mut self,
        tape_width_px: u32,
        target_dpi: u16,
        renderer: &mut TextRenderer,
    ) -> Result<()> {
        *self = crate::layout::convert_to_objects(self, tape_width_px, target_dpi, renderer)?;
        Ok(())
    }
}

/// Substitute `{{name}}` placeholders in a rich-styled string while preserving
/// span boundaries.
fn apply_values_to_styled(
    content: &mut String,
    styles: &mut Vec<crate::styled_text::StyleSpan>,
    values: &BTreeMap<String, String>,
) {
    let mut rich = crate::styled_text::StyledText {
        text: content.clone(),
        spans: styles.clone(),
    };
    let mut replacements = Vec::new();
    let mut rest = content.as_str();
    let mut base = 0;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            break;
        };
        let name = after[..end].trim();
        if is_valid_placeholder(name) {
            let from = content[..base + start].chars().count();
            let to = content[..base + start + 2 + end + 2].chars().count();
            replacements.push((from..to, values.get(name).cloned().unwrap_or_default()));
        }
        base += start + 2 + end + 2;
        rest = &content[base..];
    }
    for (range, value) in replacements.into_iter().rev() {
        let style = rich.style_at(range.start);
        rich.replace(range, &value, &style);
    }
    *content = rich.text;
    *styles = rich.spans;
}

/// True if `name` is a valid placeholder identifier: non-empty and made of
/// ASCII letters, digits, or underscores.
fn is_valid_placeholder(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Collect placeholder names from `content` into `names`.
fn collect_placeholder_names(content: &str, names: &mut BTreeSet<String>) {
    let mut rest = content;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            break;
        };
        let name = after[..end].trim();
        if is_valid_placeholder(name) {
            names.insert(name.to_string());
        }
        rest = &after[end + 2..];
    }
}

/// Replace every valid `{{name}}` in `content`. `lookup` returns the value for a
/// name, or `None` to substitute an empty string. Text that is not a valid
/// placeholder is left untouched.
fn substitute_placeholders(content: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut result = String::with_capacity(content.len());
    let mut rest = content;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            break;
        };
        let name = after[..end].trim();
        if is_valid_placeholder(name) {
            result.push_str(&rest[..start]);
            if let Some(value) = lookup(name) {
                result.push_str(&value);
            }
            rest = &after[end + 2..];
        } else {
            // Not a placeholder; keep the literal "{{" and continue past it.
            result.push_str(&rest[..start + 2]);
            rest = after;
        }
    }
    result.push_str(rest);
    result
}

/// A single element in the label composition.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LabelElement {
    /// A physical object; v4 optionally separates content geometry from its slot.
    Object(LabelObject),
    /// A text block with content, optional font size, alignment, and rotation.
    Text {
        /// Text content; newlines separate lines.
        content: String,
        /// Explicit font size: points for a text box, legacy raster pixels
        /// otherwise. `None` auto-fits the box or legacy tape height.
        #[serde(skip_serializing_if = "Option::is_none")]
        font_size: Option<f32>,
        /// Optional fixed physical container. Absent preserves v1 layout.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text_box: Option<TextBox>,
        /// Horizontal alignment of the text block.
        align: TextAlign,
        /// Rotation angle in degrees (clockwise). 0.0 = horizontal.
        rotation: f32,
        /// Mirror this element left-right (horizontal). Applied to the element's
        /// own bitmap, before it is composed into the label.
        #[serde(default)]
        flip_h: bool,
        /// Mirror this element top-bottom (vertical). Applied to the element's
        /// own bitmap, before it is composed into the label.
        #[serde(default)]
        flip_v: bool,
    },
    /// An image embedded as its original source bytes.
    Image {
        /// Original file path, kept for display only. Never required to exist.
        #[serde(skip_serializing_if = "Option::is_none")]
        path: Option<PathBuf>,
        /// Source image bytes (PNG/JPEG/SVG/...), stored as base64 in the file.
        #[serde(with = "crate::base64_bytes")]
        image_data: Vec<u8>,
        /// Decoded render cache; rebuilt from `image_data`, never serialized.
        #[serde(skip)]
        bitmap: Option<LabelBitmap>,
        /// Rotation angle in degrees (clockwise). 0.0 = horizontal.
        rotation: f32,
        /// Target height in pixels. `None` = auto (fit to tape height).
        #[serde(skip_serializing_if = "Option::is_none")]
        target_height: Option<u32>,
        /// Mirror this element left-right (horizontal). Applied to the element's
        /// own bitmap, before it is composed into the label.
        #[serde(default)]
        flip_h: bool,
        /// Mirror this element top-bottom (vertical). Applied to the element's
        /// own bitmap, before it is composed into the label.
        #[serde(default)]
        flip_v: bool,
    },
    /// A cut mark separator.
    CutMark,
    /// Horizontal padding in pixels.
    Padding {
        /// Padding width in pixels.
        pixels: u32,
    },
}

/// A physical object with a fixed, axis-aligned template slot. Without a
/// `content_box`, content rotates and fits inside that slot. With one, content
/// rotates independently and may extend beyond it. Object mirroring reflects
/// the content and its offset around the slot center afterwards.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct LabelObject {
    /// Persistent painting identity/order and optional frame attachment (v12).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<Box<crate::scene::SceneOptions>>,
    /// Stable sequence membership (v11); independent objects may interleave.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u64>,
    pub frame: TextBox,
    /// Explicit sizing/containment policy. Absent preserves v1–v6 geometry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<crate::object_layout::LayoutOptions>,
    /// Independent, unrotated content dimensions and offset from the slot center.
    /// Absent in v3: retain the original fit-to-slot rendering behavior.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_box: Option<ContentBox>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border: Option<crate::stroke::BorderStyle>,
    #[serde(default)]
    pub rotation: f32,
    #[serde(default)]
    pub flip_h: bool,
    #[serde(default)]
    pub flip_v: bool,
    pub content: ObjectContent,
}

/// Editable content of a physical object. Geometry and transforms are stored
/// only on the containing [`LabelObject`], never recursively on the content.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ObjectContent {
    Text {
        content: String,
        /// Font size in typographic points; absent means fit to the frame.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        font_size: Option<f32>,
        align: TextAlign,
        /// Baseline distance in multiples of font size; custom values require v5.
        #[serde(
            default = "crate::text::default_line_spacing",
            skip_serializing_if = "crate::text::is_default_line_spacing"
        )]
        line_spacing: f32,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        styles: Vec<crate::styled_text::StyleSpan>,
        /// Stack glyphs top-to-bottom (upright vertical column layout).
        #[serde(default, skip_serializing_if = "is_false")]
        vertical: bool,
        /// Monochrome decoration effect applied to rendered text.
        #[serde(default, skip_serializing_if = "crate::text::TextEffect::is_none")]
        effect: crate::text::TextEffect,
    },
    Image {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<PathBuf>,
        #[serde(with = "crate::base64_bytes")]
        image_data: Vec<u8>,
        #[serde(skip)]
        bitmap: Option<LabelBitmap>,
        /// Transparent pixels pass through; opaque paper pixels can cover ink.
        #[serde(default, skip_serializing_if = "is_false")]
        preserve_alpha: bool,
        #[serde(skip)]
        coverage: Option<Box<LabelBitmap>>,
        /// Non-destructive binarization, blackpoint threshold, dither, and halftone controls.
        #[serde(
            default,
            skip_serializing_if = "crate::image_loader::ImageToneOptions::is_default"
        )]
        tone: crate::image_loader::ImageToneOptions,
    },
    /// Printed horizontal stroke. Its content-box height is its physical width.
    Line {
        #[serde(default)]
        pattern: crate::stroke::StrokePattern,
    },
    Shape {
        style: crate::shape::ShapeStyle,
    },
    Frame {
        style: crate::frame::FrameStyle,
    },
    Table {
        table: Box<crate::table::TableData>,
    },
    Barcode {
        spec: Box<crate::barcode::BarcodeSpec>,
    },
    CutMark,
    /// An empty physical frame which still occupies its full width.
    Padding,
}

impl LabelObject {
    /// Validate content features against the saved document format.
    pub fn validate_features(&self, version: u32) -> Result<()> {
        if let ObjectContent::Image { tone, .. } = &self.content
            && !tone.is_default()
            && version < 16
        {
            return Err(RenderError::Layout(
                "custom image shading requires layout version 16".into(),
            ));
        }
        if let Some(gap_center) = self
            .scene
            .as_ref()
            .and_then(|scene| scene.anchor.as_ref())
            .and_then(|anchor| anchor.gap_center.as_ref())
        {
            if version < 14 {
                return Err(RenderError::Layout(
                    "Gap center attachments require layout version 14.".into(),
                ));
            }
            gap_center.validate()?;
        }
        if (self.scene.is_some()
            || matches!(
                self.content,
                ObjectContent::Shape { .. }
                    | ObjectContent::Image {
                        preserve_alpha: true,
                        ..
                    }
            ))
            && version < 12
        {
            return Err(RenderError::Layout(
                "shapes, layers and image transparency require layout version 12".into(),
            ));
        }
        if let ObjectContent::Shape { style } = &self.content {
            if self.content_box.is_none() {
                return Err(RenderError::Layout(
                    "shapes require independent content geometry".into(),
                ));
            }
            style.validate()?;
        }
        if let ObjectContent::Text {
            vertical, effect, ..
        } = &self.content
            && (*vertical || *effect != crate::text::TextEffect::None)
            && version < 15
        {
            return Err(RenderError::Layout(
                "vertical text and text effects require layout version 15".into(),
            ));
        }
        if let ObjectContent::Frame { style } = &self.content {
            if version < 15 {
                return Err(RenderError::Layout(
                    "decorative frames require layout version 15".into(),
                ));
            }
            if self.content_box.is_none() {
                return Err(RenderError::Layout(
                    "frames require independent content geometry".into(),
                ));
            }
            style.validate()?;
        }
        if let ObjectContent::Table { table } = &self.content {
            if version < 15 {
                return Err(RenderError::Layout(
                    "tables require layout version 15".into(),
                ));
            }
            if self.content_box.is_none() {
                return Err(RenderError::Layout(
                    "tables require independent content geometry".into(),
                ));
            }
            table.validate()?;
        }
        if let ObjectContent::Barcode { spec } = &self.content {
            if version < 15 {
                return Err(RenderError::Layout(
                    "barcodes require layout version 15".into(),
                ));
            }
            if self.content_box.is_none() {
                return Err(RenderError::Layout(
                    "barcodes require independent content geometry".into(),
                ));
            }
            spec.validate()?;
        }
        if let Some(border) = &self.border {
            if version < 10 {
                return Err(RenderError::Layout(
                    "printed borders require layout version 10".into(),
                ));
            }
            if self.content_box.is_none()
                || !matches!(
                    self.content,
                    ObjectContent::Text { .. } | ObjectContent::Image { .. }
                )
            {
                return Err(RenderError::Layout(
                    "printed borders require a text/image object with independent content geometry"
                        .into(),
                ));
            }
            border.validate()?;
        }
        if let ObjectContent::Line { pattern } = &self.content {
            if version < 9 {
                return Err(RenderError::Layout(
                    "printed lines require layout version 9".into(),
                ));
            }
            if self.content_box.is_none() {
                return Err(RenderError::Layout(
                    "printed lines require independent content geometry".into(),
                ));
            }
            pattern.validate()?;
        }
        Ok(())
    }

    pub fn text(content: impl Into<String>, frame: TextBox) -> Self {
        Self {
            scene: None,
            sequence: None,
            border: None,
            frame,
            layout: None,
            content_box: None,
            rotation: 0.0,
            flip_h: false,
            flip_v: false,
            content: ObjectContent::Text {
                content: content.into(),
                font_size: None,
                line_spacing: crate::text::DEFAULT_LINE_SPACING,
                styles: Vec::new(),
                align: TextAlign::Left,
                vertical: false,
                effect: crate::text::TextEffect::None,
            },
        }
    }

    pub fn image_from_bytes(path: Option<PathBuf>, image_data: Vec<u8>, frame: TextBox) -> Self {
        let bitmap = image_loader::load_image_from_reader(
            Cursor::new(&image_data),
            &ImageLoadOptions::default(),
        )
        .ok();
        Self {
            scene: None,
            sequence: None,
            border: None,
            frame,
            layout: None,
            content_box: None,
            rotation: 0.0,
            flip_h: false,
            flip_v: false,
            content: ObjectContent::Image {
                path,
                image_data,
                bitmap,
                preserve_alpha: false,
                coverage: None,
                tone: Default::default(),
            },
        }
    }
}

impl LabelElement {
    /// Minimum reader version needed to preserve this element's rendering.
    pub fn minimum_version(&self) -> u32 {
        match self {
            Self::Object(object) => {
                let mut required = if object.sequence.is_some() { 11 } else { 3 };
                if object.scene.is_some()
                    || matches!(
                        object.content,
                        ObjectContent::Shape { .. }
                            | ObjectContent::Image {
                                preserve_alpha: true,
                                ..
                            }
                    )
                {
                    required = 12;
                }
                if object
                    .scene
                    .as_ref()
                    .and_then(|scene| scene.anchor.as_ref())
                    .is_some_and(|anchor| anchor.gap_center.is_some())
                {
                    required = 14;
                }
                if matches!(
                    object.content,
                    ObjectContent::Frame { .. }
                        | ObjectContent::Table { .. }
                        | ObjectContent::Barcode { .. }
                ) {
                    required = required.max(15);
                }
                if let ObjectContent::Image { tone, .. } = &object.content
                    && !tone.is_default()
                {
                    required = required.max(16);
                }
                if object.border.is_some() {
                    required = required.max(10);
                }
                if matches!(object.content, ObjectContent::Line { .. }) {
                    required = required.max(9);
                }
                if object.layout.is_some() {
                    required = required.max(7);
                }
                if object.content_box.is_some() {
                    required = required.max(4);
                }
                if let ObjectContent::Text {
                    styles,
                    line_spacing,
                    vertical,
                    effect,
                    ..
                } = &object.content
                {
                    required = required.max(crate::styled_text::minimum_version(styles));
                    if *line_spacing != crate::text::DEFAULT_LINE_SPACING {
                        required = required.max(5);
                    }
                    if *vertical || *effect != crate::text::TextEffect::None {
                        required = required.max(15);
                    }
                }
                required
            }
            Self::Text {
                text_box: Some(_), ..
            } => 2,
            _ => 1,
        }
    }

    pub fn as_object(&self) -> Option<&LabelObject> {
        match self {
            Self::Object(object) => Some(object),
            _ => None,
        }
    }

    pub fn as_object_mut(&mut self) -> Option<&mut LabelObject> {
        match self {
            Self::Object(object) => Some(object),
            _ => None,
        }
    }

    fn text_content(&self) -> Option<&str> {
        match self {
            Self::Text { content, .. }
            | Self::Object(LabelObject {
                content: ObjectContent::Text { content, .. },
                ..
            }) => Some(content),
            _ => None,
        }
    }

    fn text_content_mut(&mut self) -> Option<&mut String> {
        match self {
            Self::Text { content, .. }
            | Self::Object(LabelObject {
                content: ObjectContent::Text { content, .. },
                ..
            }) => Some(content),
            _ => None,
        }
    }

    fn image_data_and_cache_mut(&mut self) -> Option<(&mut Vec<u8>, &mut Option<LabelBitmap>)> {
        match self {
            Self::Image {
                image_data, bitmap, ..
            }
            | Self::Object(LabelObject {
                content:
                    ObjectContent::Image {
                        image_data, bitmap, ..
                    },
                ..
            }) => Some((image_data, bitmap)),
            _ => None,
        }
    }
    /// Build an image element from decoded source bytes, decoding a render
    /// cache eagerly so previews and rendering are fast.
    pub fn image_from_bytes(path: Option<PathBuf>, image_data: Vec<u8>) -> Self {
        let bitmap = image_loader::load_image_from_reader(
            Cursor::new(&image_data),
            &ImageLoadOptions::default(),
        )
        .ok();
        LabelElement::Image {
            path,
            image_data,
            bitmap,
            rotation: 0.0,
            target_height: None,
            flip_h: false,
            flip_v: false,
        }
    }

    /// Set the decoded render cache for an image element.
    pub fn set_image_bitmap(&mut self, decoded: Option<LabelBitmap>) {
        if let Some((_, bitmap)) = self.image_data_and_cache_mut() {
            *bitmap = decoded;
        }
    }

    /// Returns a short display name for the element list.
    pub fn display_name(&self) -> String {
        match self {
            LabelElement::Text { content, .. }
            | LabelElement::Object(LabelObject {
                content: ObjectContent::Text { content, .. },
                ..
            }) => {
                let single_line = content.split_whitespace().collect::<Vec<_>>().join(" ");
                let mut chars = single_line.chars();
                let preview: String = chars.by_ref().take(20).collect();
                if chars.next().is_some() {
                    format!("Text: {}...", preview)
                } else {
                    format!("Text: {}", preview)
                }
            }
            LabelElement::Image { path, .. }
            | LabelElement::Object(LabelObject {
                content: ObjectContent::Image { path, .. },
                ..
            }) => {
                let name = path
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "embedded".to_string());
                format!("Image: {}", name)
            }
            LabelElement::Object(LabelObject {
                content: ObjectContent::Line { .. },
                ..
            }) => "Printed line".into(),
            LabelElement::Object(LabelObject {
                content: ObjectContent::Shape { style },
                content_box,
                ..
            }) => match style.kind {
                crate::shape::ShapeKind::Rectangle => "Rectangle".into(),
                crate::shape::ShapeKind::Ellipse
                    if content_box
                        .as_ref()
                        .is_some_and(|size| (size.width_mm - size.height_mm).abs() < 1e-9) =>
                {
                    "Circle".into()
                }
                crate::shape::ShapeKind::Ellipse => "Ellipse".into(),
                crate::shape::ShapeKind::Triangle => "Triangle".into(),
            },
            LabelElement::Object(LabelObject {
                content: ObjectContent::Frame { style },
                ..
            }) => format!("Frame: {}", style.kind.label()),
            LabelElement::Object(LabelObject {
                content: ObjectContent::Table { table },
                ..
            }) => format!("Table ({}x{})", table.rows_mm.len(), table.columns_mm.len()),
            LabelElement::Object(LabelObject {
                content: ObjectContent::Barcode { spec },
                ..
            }) => {
                let mut chars = spec.data.chars();
                let preview: String = chars.by_ref().take(16).collect();
                if chars.next().is_some() {
                    format!("{}: {}...", spec.symbology.label(), preview)
                } else {
                    format!("{}: {}", spec.symbology.label(), preview)
                }
            }
            LabelElement::CutMark
            | LabelElement::Object(LabelObject {
                content: ObjectContent::CutMark,
                ..
            }) => "Cut Mark".to_string(),
            LabelElement::Padding { pixels } => format!("Padding: {} px", pixels),
            LabelElement::Object(LabelObject {
                frame,
                content: ObjectContent::Padding,
                ..
            }) => format!("Padding: {:.2} mm", frame.width_mm),
        }
    }
}

/// Font settings shared across all text elements in a document.
struct FontSettings<'a> {
    /// Font family name.
    name: &'a str,
    /// Top/bottom margin in pixels.
    margin: u32,
}

/// Render an ordered element list into a single label bitmap.
///
/// Elements are rendered to `tape_width_px` tall segments and concatenated left
/// to right. Per-element rendering failures (empty text, undecodable image) are
/// logged and skipped rather than aborting the whole label. Returns `None` when
/// no element produced any output.
/// Physical text boxes must use [`render_document`] with a target DPI instead.
pub fn render_elements(
    elements: &[LabelElement],
    tape_width_px: u32,
    font_name: &str,
    font_margin: u32,
    renderer: &mut TextRenderer,
) -> Result<Option<LabelBitmap>> {
    let mut result: Option<LabelBitmap> = None;

    for element in elements {
        let segment = match element {
            LabelElement::Object(_) => {
                return Err(RenderError::Layout(
                    "free-layout objects require render_document with a target DPI".into(),
                ));
            }
            LabelElement::Text {
                content,
                font_size,
                align,
                rotation,
                flip_h,
                flip_v,
                text_box,
            } => {
                if text_box.is_some() {
                    return Err(RenderError::Layout(
                        "text boxes require render_document with a target DPI".into(),
                    ));
                }
                match render_text_segment(
                    renderer,
                    content,
                    *font_size,
                    *align,
                    *rotation,
                    tape_width_px,
                    &FontSettings {
                        name: font_name,
                        margin: font_margin,
                    },
                ) {
                    Some(seg) => seg.mirrored(*flip_h, *flip_v),
                    None => continue,
                }
            }
            LabelElement::Image {
                image_data,
                bitmap,
                rotation,
                target_height,
                flip_h,
                flip_v,
                ..
            } => match render_image_segment(
                bitmap.as_ref(),
                image_data,
                *rotation,
                *target_height,
                tape_width_px,
            ) {
                Some(seg) => seg.mirrored(*flip_h, *flip_v),
                None => continue,
            },
            LabelElement::CutMark => compose::cutmark(tape_width_px),
            LabelElement::Padding { pixels } => compose::padding(tape_width_px, *pixels),
        };

        result = Some(match result {
            Some(prev) => prev.append(&segment),
            None => segment,
        });
    }

    Ok(result)
}

/// Render a single text element to a tape-height bitmap, or `None` to skip it.
fn render_text_segment(
    renderer: &mut TextRenderer,
    content: &str,
    font_size: Option<f32>,
    align: TextAlign,
    rotation: f32,
    tape_width_px: u32,
    font: &FontSettings,
) -> Option<LabelBitmap> {
    if content.is_empty() {
        return None;
    }
    let lines: Vec<&str> = content.lines().collect();
    let is_rotated = is_rotated(rotation);

    // For rotated text with auto size, pick a size whose rotated bounding box
    // fits within the tape height.
    let effective_font_size = rotation_aware_font_size(font_size, rotation, &lines, tape_width_px);

    // Rotated text needs a taller render area so all lines stay visible; the
    // height becomes tape length after rotation.
    let render_height = if is_rotated {
        if let Some(fs) = effective_font_size {
            let line_h = (fs * 1.2).ceil();
            let text_h = (lines.len() as f32 * line_h).ceil() as u32 + font.margin * 2;
            text_h.max(tape_width_px)
        } else {
            tape_width_px
        }
    } else {
        tape_width_px
    };

    let bmp = match renderer.render_text(
        &lines,
        render_height,
        font.name,
        effective_font_size,
        font.margin,
        align,
    ) {
        Ok(bmp) => bmp,
        Err(e) => {
            error!("Text render failed: {}", e);
            return None;
        }
    };

    if is_rotated {
        // Trim whitespace so the rotated bounding box reflects actual content,
        // not full tape-height padding.
        Some(
            bmp.trim_vertical()
                .rotate(rotation)
                .fit_height(tape_width_px),
        )
    } else {
        Some(bmp)
    }
}

/// Render a single image element to a tape-height bitmap, or `None` to skip it.
fn render_image_segment(
    cached: Option<&LabelBitmap>,
    image_data: &[u8],
    rotation: f32,
    target_height: Option<u32>,
    tape_width_px: u32,
) -> Option<LabelBitmap> {
    let bmp = if let Some(bmp) = cached {
        bmp.clone()
    } else if !image_data.is_empty() {
        match image_loader::load_image_from_reader(
            Cursor::new(image_data),
            &ImageLoadOptions::default(),
        ) {
            Ok(bmp) => bmp,
            Err(e) => {
                error!("Image decode failed: {}", e);
                return None;
            }
        }
    } else {
        error!("Image element has no data");
        return None;
    };

    // Scale to target height (auto = tape height, manual = specified).
    let bmp = bmp.scale_to_height(target_height.unwrap_or(tape_width_px));

    if is_rotated(rotation) {
        Some(bmp.rotate(rotation).fit_height(tape_width_px))
    } else {
        Some(bmp.fit_height(tape_width_px))
    }
}

/// Returns true if the angle is not effectively a multiple of 360 degrees.
fn is_rotated(rotation_deg: f32) -> bool {
    let norm = ((rotation_deg % 360.0) + 360.0) % 360.0;
    !(norm.abs() < 0.5 || (norm - 360.0).abs() < 0.5)
}

/// Calculate a font size that fits within `tape_height` after rotation.
///
/// For 0 degrees, returns `font_size` unchanged (`None` lets the renderer
/// auto-size). For other angles, estimates the largest font size whose rotated
/// bounding box fits within the tape height.
fn rotation_aware_font_size(
    font_size: Option<f32>,
    rotation_deg: f32,
    lines: &[&str],
    tape_height: u32,
) -> Option<f32> {
    // User-specified font size: use it directly, no auto-adjustment.
    if font_size.is_some() {
        return font_size;
    }
    if !is_rotated(rotation_deg) {
        return None;
    }

    let norm = ((rotation_deg % 360.0) + 360.0) % 360.0;
    let angle_rad = norm.to_radians();
    let sin_a = angle_rad.sin().abs();
    let cos_a = angle_rad.cos().abs();
    let num_lines = lines.len().max(1) as f32;
    let max_chars = lines.iter().map(|l| l.chars().count()).max().unwrap_or(1) as f32;
    let available = tape_height as f32;

    // Rotated bounding-box height:
    //   bbox_h = text_width * |sin| + text_height * |cos|
    // with text_width  ~ max_chars * font_size * 0.6
    //      text_height ~ num_lines * font_size * 1.2
    // Solve for font_size.
    let denom = max_chars * 0.6 * sin_a + num_lines * 1.2 * cos_a;
    if denom > 0.01 {
        Some((available / denom).max(4.0))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ellipse_name_follows_content_dimensions() {
        let mut object = LabelObject::text("", TextBox::default());
        object.content = ObjectContent::Shape {
            style: crate::shape::ShapeStyle {
                kind: crate::shape::ShapeKind::Ellipse,
                ..Default::default()
            },
        };
        let mut element = LabelElement::Object(object);
        assert_eq!(element.display_name(), "Ellipse");
        for (width_mm, expected) in [
            (7.0, "Circle"),
            (7.0 + 1e-12, "Circle"),
            (7.001, "Ellipse"),
            (6.999, "Ellipse"),
        ] {
            element.as_object_mut().unwrap().content_box = Some(ContentBox {
                width_mm,
                height_mm: 7.0,
                offset_x_mm: 0.0,
                offset_y_mm: 0.0,
            });
            assert_eq!(element.display_name(), expected);
        }
    }

    #[test]
    fn multiline_names_identify_objects_on_one_line() {
        let object =
            LabelElement::Object(LabelObject::text("K\nAlarm-\r\nanlage", TextBox::default()));
        assert_eq!(object.display_name(), "Text: K Alarm- anlage");
        let unicode =
            LabelElement::Object(LabelObject::text("端口 ".repeat(10), TextBox::default()));
        assert!(!unicode.display_name().contains('\n'));
        assert!(unicode.display_name().ends_with("..."));
    }

    /// Encode a solid black image of the given size as PNG bytes.
    fn png_bytes(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([0, 0, 0, 255]));
        let mut buf = Vec::new();
        let encoder = image::codecs::png::PngEncoder::new(Cursor::new(&mut buf));
        image::ImageEncoder::write_image(
            encoder,
            img.as_raw(),
            w,
            h,
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
        buf
    }

    /// Encode a PNG whose left half is black and right half is white.
    fn png_left_black(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_fn(w, h, |x, _| {
            if x < w / 2 {
                image::Rgba([0, 0, 0, 255])
            } else {
                image::Rgba([255, 255, 255, 255])
            }
        });
        let mut buf = Vec::new();
        let encoder = image::codecs::png::PngEncoder::new(Cursor::new(&mut buf));
        image::ImageEncoder::write_image(
            encoder,
            img.as_raw(),
            w,
            h,
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
        buf
    }

    /// Build an image element with an explicit horizontal flip.
    fn flipped_image_element(image_data: Vec<u8>, flip_h: bool) -> LabelElement {
        match LabelElement::image_from_bytes(None, image_data) {
            LabelElement::Image {
                path,
                image_data,
                bitmap,
                rotation,
                target_height,
                flip_v,
                ..
            } => LabelElement::Image {
                path,
                image_data,
                bitmap,
                rotation,
                target_height,
                flip_h,
                flip_v,
            },
            other => other,
        }
    }

    #[test]
    fn v3_objects_round_trip_embedded_images_geometry_and_template_content() {
        let frame = TextBox {
            x_mm: 5.0,
            y_mm: 1.0,
            width_mm: 10.0,
            height_mm: 8.0,
            position: PositionMode::Relative,
            gap_mm: 3.0,
            vertical_align: VerticalAlign::Bottom,
        };
        let mut text = LabelObject::text("{{port}}", frame.clone());
        text.rotation = 45.0;
        text.flip_h = true;
        text.flip_v = true;
        let mut doc = LabelDocument {
            version: 3,
            tape_width_mm: 12,
            dpi: 360,
            font_name: String::new(),
            font_margin: 1,
            flip_h: true,
            flip_v: false,
            elements: vec![
                LabelElement::Object(text),
                LabelElement::Object(LabelObject::image_from_bytes(
                    Some("missing-original-image.png".into()),
                    png_left_black(12, 8),
                    frame.clone(),
                )),
                LabelElement::Object(LabelObject {
                    scene: None,
                    sequence: None,
                    border: None,
                    frame: frame.clone(),
                    content_box: None,
                    layout: None,
                    rotation: 90.0,
                    flip_h: false,
                    flip_v: false,
                    content: ObjectContent::CutMark,
                }),
                LabelElement::Object(LabelObject {
                    scene: None,
                    sequence: None,
                    border: None,
                    frame: frame.clone(),
                    content_box: None,
                    layout: None,
                    rotation: 0.0,
                    flip_h: false,
                    flip_v: false,
                    content: ObjectContent::Padding,
                }),
            ],
        };
        let encoded = doc.to_toml_string().unwrap();
        let decoded = LabelDocument::from_toml_str(&encoded).unwrap();
        assert_eq!(decoded.to_toml_string().unwrap(), encoded);
        assert_eq!(decoded.placeholders(), vec!["port"]);
        assert!(matches!(
            &decoded.elements[1].as_object().unwrap().content,
            ObjectContent::Image {
                bitmap: Some(_),
                ..
            }
        ));
        for object in &decoded.elements {
            assert_eq!(object.as_object().unwrap().frame, frame);
        }
        for invalid_version in [1, 2] {
            assert!(
                LabelDocument::from_toml_str(&encoded.replacen(
                    "version = 3",
                    &format!("version = {invalid_version}"),
                    1
                ))
                .is_err()
            );
        }
        doc.apply_values(&BTreeMap::from([("port".into(), String::new())]));
        assert_eq!(doc.elements[0].text_content(), Some(""));
        assert_eq!(doc.elements[0].as_object().unwrap().frame, frame);
        doc.version = 1;
        assert!(doc.to_toml_string().unwrap().contains("version = 3"));
    }

    #[test]
    fn custom_spacing_round_trips_templates_and_only_upgrades_when_needed() {
        let mut doc = LabelDocument {
            version: 3,
            tape_width_mm: 12,
            dpi: 180,
            font_name: String::new(),
            font_margin: 0,
            flip_h: false,
            flip_v: false,
            elements: vec![LabelElement::Object(LabelObject::text(
                "{{port}}\nLAN\nSWITCH",
                TextBox::default(),
            ))],
        };
        let old = doc.to_toml_string().unwrap();
        assert!(old.contains("version = 3"));
        assert!(!old.contains("line_spacing"));
        if let ObjectContent::Text { line_spacing, .. } =
            &mut doc.elements[0].as_object_mut().unwrap().content
        {
            *line_spacing = 0.9;
        }
        let encoded = doc.to_toml_string().unwrap();
        assert!(encoded.contains("version = 5"));
        assert!(encoded.contains("line_spacing = 0.9"));
        assert!(
            LabelDocument::from_toml_str(&encoded.replace("version = 5", "version = 4")).is_err()
        );
        let mut restored = LabelDocument::from_toml_str(&encoded).unwrap();
        assert_eq!(restored.to_toml_string().unwrap(), encoded);
        restored.apply_values(&BTreeMap::from([("port".into(), "PORT 1".into())]));
        assert_eq!(
            restored.elements[0].text_content(),
            Some("PORT 1\nLAN\nSWITCH")
        );
        assert!(
            matches!(restored.elements[0].as_object().unwrap().content, ObjectContent::Text { line_spacing, .. } if line_spacing == 0.9)
        );
        assert!(
            LabelDocument::from_toml_str(
                &encoded.replace("line_spacing = 0.9", "line_spacing = nan")
            )
            .is_err()
        );
    }

    #[test]
    fn independent_content_boxes_require_v4_and_preserve_v3_without_them() {
        let mut object = LabelObject::text("{{port}}", TextBox::default());
        let mut doc = LabelDocument {
            version: 3,
            tape_width_mm: 12,
            dpi: 180,
            font_name: String::new(),
            font_margin: 0,
            flip_h: false,
            flip_v: false,
            elements: vec![LabelElement::Object(object.clone())],
        };
        let old = doc.to_toml_string().unwrap();
        assert!(old.contains("version = 3"));
        assert!(!old.contains("content_box"));
        object.content_box = Some(ContentBox {
            width_mm: 12.0,
            height_mm: 3.5,
            offset_x_mm: -2.25,
            offset_y_mm: 1.0,
        });
        doc.elements[0] = LabelElement::Object(object.clone());
        let saved = doc.to_toml_string().unwrap();
        assert!(saved.contains("version = 4"));
        let decoded = LabelDocument::from_toml_str(&saved).unwrap();
        assert_eq!(
            decoded.elements[0].as_object().unwrap().content_box,
            object.content_box
        );
        assert!(
            LabelDocument::from_toml_str(&saved.replace("version = 4", "version = 3")).is_err()
        );
        assert!(
            LabelDocument::from_toml_str(&saved.replace("width_mm = 12.0", "width_mm = -12.0"))
                .is_err()
        );
        assert_eq!(
            LabelDocument::from_toml_str(&old)
                .unwrap()
                .to_toml_string()
                .unwrap(),
            old
        );
    }

    #[test]
    fn saving_legacy_layouts_keeps_their_version_and_element_representation() {
        for version in [1, 2] {
            let text = format!(
                "version = {version}\ntape_width_mm = 12\nfont_name = \"\"\nfont_margin = 0\n[[elements]]\ntype = \"padding\"\npixels = 17\n"
            );
            let doc = LabelDocument::from_toml_str(&text).unwrap();
            let saved = doc.to_toml_string().unwrap();
            assert!(saved.contains(&format!("version = {version}")));
            assert!(!saved.contains("object"));
            assert!(matches!(
                doc.elements[0],
                LabelElement::Padding { pixels: 17 }
            ));
        }
    }

    #[test]
    fn test_per_element_flip_h_mirrors_image() {
        let mut renderer = TextRenderer::new();
        let data = png_left_black(40, 40);

        let plain = render_elements(
            &[flipped_image_element(data.clone(), false)],
            64,
            "",
            0,
            &mut renderer,
        )
        .unwrap()
        .unwrap();
        let flipped = render_elements(
            &[flipped_image_element(data, true)],
            64,
            "",
            0,
            &mut renderer,
        )
        .unwrap()
        .unwrap();

        assert_eq!(plain.width(), flipped.width());
        assert_eq!(plain.height(), flipped.height());
        let w = plain.width();

        // The flipped element is the plain one mirrored left-right: pixel (x,y)
        // in the flip equals (w-1-x, y) in the plain. This holds whichever side
        // binarization decided was black.
        let mut differs = false;
        for y in 0..plain.height() {
            for x in 0..w {
                assert_eq!(
                    flipped.get_pixel(x, y),
                    plain.get_pixel(w - 1 - x, y),
                    "mirror mismatch at ({}, {})",
                    x,
                    y
                );
                if plain.get_pixel(x, y) != plain.get_pixel(w - 1 - x, y) {
                    differs = true;
                }
            }
        }
        // The source is asymmetric, so the flip must actually change something.
        assert!(
            differs,
            "expected an asymmetric image so the flip is visible"
        );
    }

    #[test]
    fn test_flip_fields_round_trip() {
        let mut doc = sample_document();
        doc.flip_h = true;
        if let LabelElement::Text { flip_v, .. } = &mut doc.elements[0] {
            *flip_v = true;
        }
        let parsed = LabelDocument::from_toml_str(&doc.to_toml_string().unwrap()).unwrap();
        assert!(parsed.flip_h);
        assert!(!parsed.flip_v);
        match &parsed.elements[0] {
            LabelElement::Text { flip_h, flip_v, .. } => {
                assert!(!flip_h);
                assert!(flip_v);
            }
            _ => panic!("expected text element"),
        }
    }

    #[test]
    fn test_old_layout_without_flip_defaults_false() {
        // A v1 layout written before the mirror feature has no flip fields.
        let text = "version = 1\ntape_width_mm = 12\nfont_name = \"x\"\n\
                    font_margin = 0\n\n[[elements]]\ntype = \"text\"\n\
                    content = \"hi\"\nalign = \"left\"\nrotation = 0.0\n";
        let doc = LabelDocument::from_toml_str(text).unwrap();
        assert!(!doc.flip_h);
        assert!(!doc.flip_v);
        match &doc.elements[0] {
            LabelElement::Text { flip_h, flip_v, .. } => {
                assert!(!flip_h);
                assert!(!flip_v);
            }
            _ => panic!("expected text element"),
        }
    }

    #[test]
    fn test_empty_elements_returns_none() {
        let mut renderer = TextRenderer::new();
        let result = render_elements(&[], 64, "", 0, &mut renderer).unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn test_padding_and_cutmark_dimensions() {
        let mut renderer = TextRenderer::new();
        let elements = vec![LabelElement::Padding { pixels: 10 }, LabelElement::CutMark];
        let bmp = render_elements(&elements, 64, "", 0, &mut renderer)
            .unwrap()
            .unwrap();
        assert_eq!(bmp.height(), 64);
        // Padding (10) followed by the 9-pixel cut mark.
        assert_eq!(bmp.width(), 19);
    }

    #[test]
    fn test_empty_text_is_skipped() {
        let mut renderer = TextRenderer::new();
        let elements = vec![LabelElement::Text {
            content: String::new(),
            font_size: Some(24.0),
            text_box: None,
            align: TextAlign::Left,
            rotation: 0.0,
            flip_h: false,
            flip_v: false,
        }];
        let result = render_elements(&elements, 64, "", 0, &mut renderer).unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn test_image_element_fits_tape_height() {
        let mut renderer = TextRenderer::new();
        let element = LabelElement::image_from_bytes(None, png_bytes(40, 40));
        let bmp = render_elements(&[element], 64, "", 0, &mut renderer)
            .unwrap()
            .unwrap();
        assert_eq!(bmp.height(), 64);
        assert!(bmp.width() > 0);
    }

    #[test]
    fn test_rotated_image_fits_tape_height() {
        let mut renderer = TextRenderer::new();
        let element = match LabelElement::image_from_bytes(None, png_bytes(40, 20)) {
            LabelElement::Image {
                path,
                image_data,
                bitmap,
                target_height,
                ..
            } => LabelElement::Image {
                path,
                image_data,
                bitmap,
                rotation: 90.0,
                target_height,
                flip_h: false,
                flip_v: false,
            },
            other => other,
        };
        let bmp = render_elements(&[element], 64, "", 0, &mut renderer)
            .unwrap()
            .unwrap();
        assert_eq!(bmp.height(), 64);
    }

    /// Build a small document containing one of each element kind.
    fn sample_document() -> LabelDocument {
        LabelDocument {
            version: DOCUMENT_VERSION,
            tape_width_mm: 12,
            dpi: 180,
            font_name: "DejaVuSans".into(),
            font_margin: 2,
            flip_h: false,
            flip_v: false,
            elements: vec![
                LabelElement::Text {
                    content: "Hi".into(),
                    font_size: Some(24.0),
                    text_box: None,
                    align: TextAlign::Center,
                    rotation: 0.0,
                    flip_h: false,
                    flip_v: false,
                },
                LabelElement::image_from_bytes(Some("logo.png".into()), png_bytes(8, 8)),
                LabelElement::CutMark,
                LabelElement::Padding { pixels: 20 },
            ],
        }
    }

    #[test]
    fn test_document_round_trip_all_kinds() {
        let doc = sample_document();
        let text = doc.to_toml_string().unwrap();
        let parsed = LabelDocument::from_toml_str(&text).unwrap();

        assert_eq!(parsed.elements.len(), 4);
        assert_eq!(parsed.tape_width_mm, 12);
        assert_eq!(parsed.font_name, "DejaVuSans");

        // Embedded image bytes survive the round-trip exactly.
        match (&doc.elements[1], &parsed.elements[1]) {
            (
                LabelElement::Image { image_data: a, .. },
                LabelElement::Image {
                    image_data: b,
                    bitmap,
                    ..
                },
            ) => {
                assert_eq!(a, b);
                // The render cache is rebuilt on load.
                assert!(bitmap.is_some());
            }
            _ => panic!("expected image elements"),
        }
    }

    #[test]
    fn test_cutmark_serializes_as_tagged_table() {
        let doc = sample_document();
        let text = doc.to_toml_string().unwrap();
        assert!(text.contains("cut_mark"));
    }

    #[test]
    fn test_newer_version_is_rejected() {
        let doc = LabelDocument {
            version: DOCUMENT_VERSION + 1,
            tape_width_mm: 12,
            dpi: 180,
            font_name: "x".into(),
            font_margin: 0,
            flip_h: false,
            flip_v: false,
            elements: vec![LabelElement::CutMark],
        };
        let text = doc.to_toml_string().unwrap();
        assert!(LabelDocument::from_toml_str(&text).is_err());
    }

    #[test]
    fn test_corrupt_image_data_is_rejected() {
        let doc = LabelDocument {
            version: DOCUMENT_VERSION,
            tape_width_mm: 12,
            dpi: 180,
            font_name: "x".into(),
            font_margin: 0,
            flip_h: false,
            flip_v: false,
            elements: vec![LabelElement::Image {
                path: None,
                image_data: b"not a real image".to_vec(),
                bitmap: None,
                rotation: 0.0,
                target_height: None,
                flip_h: false,
                flip_v: false,
            }],
        };
        let text = doc.to_toml_string().unwrap();
        assert!(LabelDocument::from_toml_str(&text).is_err());
    }

    #[test]
    fn test_invalid_base64_is_rejected() {
        let text = "version = 1\ntape_width_mm = 12\nfont_name = \"x\"\n\
                    font_margin = 0\n\n[[elements]]\ntype = \"image\"\n\
                    image_data = \"not valid base64 !!!\"\nrotation = 0.0\n";
        assert!(LabelDocument::from_toml_str(text).is_err());
    }

    fn text_doc(content: &str) -> LabelDocument {
        LabelDocument {
            version: DOCUMENT_VERSION,
            tape_width_mm: 12,
            dpi: 180,
            font_name: "x".into(),
            font_margin: 0,
            flip_h: false,
            flip_v: false,
            elements: vec![LabelElement::Text {
                content: content.into(),
                font_size: Some(24.0),
                text_box: None,
                align: TextAlign::Left,
                rotation: 0.0,
                flip_h: false,
                flip_v: false,
            }],
        }
    }

    fn text_of(doc: &LabelDocument) -> &str {
        match &doc.elements[0] {
            LabelElement::Text { content, .. } => content,
            _ => panic!("expected text"),
        }
    }

    #[test]
    fn test_placeholders_unique_sorted() {
        let doc = text_doc("{{name}} {{id}}\n{{name}}");
        assert_eq!(
            doc.placeholders(),
            vec!["id".to_string(), "name".to_string()]
        );
    }

    #[test]
    fn test_placeholders_ignore_invalid() {
        // Spaces make it not a placeholder; it stays literal and is not listed.
        let doc = text_doc("{{ not a var }} {{ok}}");
        assert_eq!(doc.placeholders(), vec!["ok".to_string()]);
    }

    #[test]
    fn test_apply_values_substitutes() {
        let mut doc = text_doc("Hi {{name}} ({{id}})");
        let mut values = BTreeMap::new();
        values.insert("name".to_string(), "Alice".to_string());
        values.insert("id".to_string(), "A001".to_string());
        doc.apply_values(&values);
        assert_eq!(text_of(&doc), "Hi Alice (A001)");
    }

    #[test]
    fn test_apply_values_blanks_unresolved() {
        let mut doc = text_doc("Hi {{name}}!");
        doc.apply_values(&BTreeMap::new());
        assert_eq!(text_of(&doc), "Hi !");
    }

    #[test]
    fn test_apply_values_trims_and_keeps_literals() {
        let mut doc = text_doc("{{ name }} {{bad var}}");
        let mut values = BTreeMap::new();
        values.insert("name".to_string(), "Bob".to_string());
        doc.apply_values(&values);
        // Whitespace inside braces is tolerated; the invalid one stays literal.
        assert_eq!(text_of(&doc), "Bob {{bad var}}");
    }

    #[test]
    fn test_unterminated_placeholder_left_intact() {
        let mut doc = text_doc("price {{name");
        doc.apply_values(&BTreeMap::new());
        assert_eq!(text_of(&doc), "price {{name");
    }

    #[test]
    fn test_image_from_bytes_decodes_cache() {
        let element = LabelElement::image_from_bytes(Some("logo.png".into()), png_bytes(8, 8));
        match element {
            LabelElement::Image { bitmap, path, .. } => {
                assert!(bitmap.is_some());
                assert_eq!(path.unwrap().file_name().unwrap(), "logo.png");
            }
            _ => panic!("expected image element"),
        }
    }

    #[test]
    fn rich_text_requires_v6_and_substitution_crosses_style_boundaries() {
        use crate::styled_text::{StyleSpan, TextStyle};
        let mut object = LabelObject::text("端{{port}}-A", TextBox::default());
        if let ObjectContent::Text { styles, .. } = &mut object.content {
            styles.push(StyleSpan {
                start: 1,
                end: 4,
                style: TextStyle {
                    bold: true,
                    font_size: Some(18.0),
                    ..Default::default()
                },
            });
            styles.push(StyleSpan {
                start: 5,
                end: 8,
                style: TextStyle {
                    italic: true,
                    ..Default::default()
                },
            });
        }
        let mut doc = LabelDocument {
            version: 4,
            tape_width_mm: 12,
            dpi: 180,
            font_name: String::new(),
            font_margin: 0,
            flip_h: false,
            flip_v: false,
            elements: vec![LabelElement::Object(object)],
        };
        let encoded = doc.to_toml_string().unwrap();
        assert!(encoded.contains("version = 6"));
        assert!(
            LabelDocument::from_toml_str(&encoded.replace("version = 6", "version = 5")).is_err()
        );
        doc = LabelDocument::from_toml_str(&encoded).unwrap();
        assert_eq!(doc.to_toml_string().unwrap(), encoded);
        assert_eq!(doc.placeholders(), vec!["port".to_string()]);
        doc.apply_values(&BTreeMap::from([("port".into(), "网口02".into())]));
        let ObjectContent::Text {
            content, styles, ..
        } = &doc.elements[0].as_object().unwrap().content
        else {
            unreachable!()
        };
        assert_eq!(content, "端网口02-A");
        assert_eq!(styles.len(), 1);
        assert_eq!((styles[0].start, styles[0].end), (1, 5));
        assert!(styles[0].style.bold);
        assert!(!styles[0].style.italic);
        crate::styled_text::validate_spans(content, styles).unwrap();
    }

    #[test]
    fn strikethrough_version_survives_layout_policy_and_template_replacement() {
        use crate::styled_text::{StyleSpan, TextStyle};
        let mut item = LabelObject::text("旧{{name}}", TextBox::default());
        item.content_box = Some(ContentBox {
            width_mm: 10.0,
            height_mm: 8.0,
            offset_x_mm: 0.0,
            offset_y_mm: 0.0,
        });
        item.layout = Some(crate::object_layout::LayoutOptions {
            width: crate::object_layout::WidthSizing::Fixed,
            ..Default::default()
        });
        let ObjectContent::Text { styles, .. } = &mut item.content else {
            unreachable!()
        };
        styles.push(StyleSpan {
            start: 1,
            end: 3,
            style: TextStyle {
                strikethrough: true,
                ..Default::default()
            },
        });
        let mut doc = text_doc("");
        doc.version = 7;
        doc.elements = vec![LabelElement::Object(item)];
        let encoded = doc.to_toml_string().unwrap();
        assert!(encoded.contains("version = 8"));
        assert!(
            LabelDocument::from_toml_str(&encoded.replace("version = 8", "version = 7")).is_err()
        );
        let mut renderer = TextRenderer::with_test_font();
        assert!(render_document(&doc, 76, 180, &mut renderer).is_err());
        let mut restored = LabelDocument::from_toml_str(&encoded).unwrap();
        assert_eq!(restored.to_toml_string().unwrap(), encoded);
        restored.apply_values(&BTreeMap::from([("name".into(), "新".into())]));
        let ObjectContent::Text {
            content, styles, ..
        } = &restored.elements[0].as_object().unwrap().content
        else {
            unreachable!()
        };
        assert_eq!(content, "旧新");
        assert_eq!((styles[0].start, styles[0].end), (1, 2));
        assert!(styles[0].style.strikethrough);
    }

    #[test]
    fn borders_are_optional_and_require_v10_for_roundtrips_and_direct_rendering() {
        let mut item = LabelObject::text("PORT", TextBox::default());
        item.content_box = Some(ContentBox {
            width_mm: 10.0,
            height_mm: 8.0,
            offset_x_mm: 0.0,
            offset_y_mm: 0.0,
        });
        item.layout = Some(crate::object_layout::LayoutOptions {
            width: crate::object_layout::WidthSizing::Fixed,
            ..Default::default()
        });
        let mut doc = text_doc("");
        doc.version = 7;
        doc.elements = vec![LabelElement::Object(item)];
        let plain = doc.to_toml_string().unwrap();
        assert!(plain.contains("version = 7") && !plain.contains("border"));
        doc.elements[0].as_object_mut().unwrap().border = Some(Default::default());
        let saved = doc.to_toml_string().unwrap();
        assert!(saved.contains("version = 10"));
        assert!(
            LabelDocument::from_toml_str(&saved.replace("version = 10", "version = 9")).is_err()
        );
        assert!(render_document(&doc, 76, 180, &mut TextRenderer::with_test_font()).is_err());
        assert_eq!(
            LabelDocument::from_toml_str(&saved)
                .unwrap()
                .to_toml_string()
                .unwrap(),
            saved
        );
        doc.elements[0].as_object_mut().unwrap().border = None;
        assert_eq!(doc.to_toml_string().unwrap(), plain);
    }
}
