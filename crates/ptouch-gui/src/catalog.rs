// SPDX-License-Identifier: MIT
//! Insert an embedded icon or create editable labels from a template.

use crate::state::AppState;
use ptouch_render::{
    bitmap::LabelBitmap,
    document::render_document_with_margins,
    icons::{SymbolCategory, UNICODE_SYMBOLS, search_icons},
    studio_project::LoadedTrack,
    templates::{LabelTemplate, PORT_PITCH_PRESETS, generate_with_renderer},
    text::TextRenderer,
};

pub enum Catalog {
    Icons(IconPicker),
    Templates(Box<Templates>),
}

#[derive(Default)]
pub struct IconPicker {
    query: String,
    category: SymbolCategory,
    tiles: std::collections::HashMap<&'static str, egui::TextureHandle>,
}

fn texture(ctx: &egui::Context, id: &str, bmp: &LabelBitmap) -> egui::TextureHandle {
    let mut image = bmp.to_rgba_image();
    let limit = ctx.input(|i| i.max_texture_side as u32);
    if image.width() > limit {
        let height =
            (image.height() as f64 * f64::from(limit) / f64::from(image.width())).round() as u32;
        image = image::imageops::resize(
            &image,
            limit,
            height.max(1),
            image::imageops::FilterType::Nearest,
        );
    }
    let size = [image.width() as usize, image.height() as usize];
    ctx.load_texture(
        id,
        egui::ColorImage::from_rgba_unmultiplied(size, &image),
        egui::TextureOptions::NEAREST,
    )
}

impl IconPicker {
    fn ui(&mut self, ui: &mut egui::Ui, state: &mut AppState) -> bool {
        let first_frame = self.tiles.is_empty() && self.query.is_empty();
        ui.heading("Icons & symbols");
        ui.horizontal_wrapped(|ui| {
            let search = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .desired_width(245.)
                    .hint_text("Search by name or keyword"),
            );
            if first_frame {
                search.request_focus();
            }
            egui::ComboBox::from_id_salt("icon_category")
                .selected_text(self.category.label())
                .show_ui(ui, |ui| {
                    for c in SymbolCategory::ALL {
                        ui.selectable_value(&mut self.category, c, c.label());
                    }
                });
            if ui.button("Clear").clicked() {
                self.query.clear();
                self.category = SymbolCategory::All;
            }
        });
        let icons = search_icons(&self.query, self.category);
        let query = self.query.to_lowercase();
        let symbols = UNICODE_SYMBOLS
            .iter()
            .filter(|s| {
                (self.category == SymbolCategory::All || self.category == s.category)
                    && query.split_whitespace().all(|q| {
                        s.glyph.contains(q)
                            || s.name.to_lowercase().contains(q)
                            || s.keywords.contains(q)
                    })
            })
            .collect::<Vec<_>>();
        let mut close = false;
        ui.separator();

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .max_height((ui.ctx().content_rect().height() * 0.58).min(406.))
            .show(ui, |ui| {
                if icons.is_empty() && symbols.is_empty() {
                    ui.label("No matches. Clear the filters or try another word.");
                }
                if !icons.is_empty() {
                    ui.label(format!("Icons ({}) · click to add an image", icons.len()));
                    ui.horizontal_wrapped(|ui| {
                        for icon in icons {
                            let tile = self.tiles.entry(icon.id).or_insert_with(|| {
                                let bmp = ptouch_render::image_loader::icon_thumbnail(icon)
                                    .expect("tested built-in SVG");
                                texture(ui.ctx(), icon.id, &bmp)
                            });
                            let button = egui::Button::image((tile.id(), egui::vec2(40., 40.)));
                            if ui
                                .add_sized([50., 50.], button)
                                .on_hover_text(icon.name)
                                .clicked()
                            {
                                close = state.add_image_bytes(None, icon.to_svg().into_bytes());
                            }
                        }
                    });
                }
                if !symbols.is_empty() {
                    ui.separator();
                    ui.label(format!(
                        "Symbols ({}) · append to selected text or create a text object",
                        symbols.len()
                    ));
                    ui.horizontal_wrapped(|ui| {
                        for s in symbols {
                            let font = egui::FontId::proportional(18.);
                            let text = if ui.fonts_mut(|fonts| fonts.has_glyphs(&font, s.glyph)) {
                                egui::RichText::new(s.glyph).font(font)
                            } else {
                                egui::RichText::new(s.name)
                            };
                            if ui
                                .add(egui::Button::new(text).min_size(egui::vec2(34., 32.)))
                                .on_hover_text(s.name)
                                .clicked()
                            {
                                state.add_symbol(s.glyph);
                                close = true;
                            }
                        }
                    });
                }
            });
        close
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Kind {
    #[default]
    Ports,
    Asset,
    Serial,
    Flag,
    Wrap,
    Bin,
    Wifi,
    Warning,
}
const KINDS: [(Kind, &str); 8] = [
    (Kind::Ports, "Panel strip"),
    (Kind::Asset, "Asset tag"),
    (Kind::Serial, "Serial numbers"),
    (Kind::Flag, "Cable flag"),
    (Kind::Wrap, "Cable wrap"),
    (Kind::Bin, "Parts bin"),
    (Kind::Wifi, "Wi-Fi QR"),
    (Kind::Warning, "Warning sign"),
];

#[derive(Clone, PartialEq)]
struct Form {
    kind: Kind,
    text: String,
    extra: String,
    code: String,
    option: bool,
    count: usize,
    start: usize,
    digits: usize,
    width: f64,
    preset: usize,
    security: &'static str,
    hidden: bool,
    barcode: &'static str,
}

impl Form {
    fn new(kind: Kind) -> Self {
        let (text, extra, count, width) = match kind {
            Kind::Ports => ("P", "", 6, 13.8),
            Kind::Asset => ("EQ-001", "Lab equipment", 1, 0.),
            Kind::Serial => ("SN-", "", 4, 0.),
            Kind::Flag => ("Switch 01", "Port 14", 1, 28.),
            Kind::Wrap => ("CAT6A", "", 3, 36.),
            Kind::Bin => ("10 kΩ", "0603", 1, 0.),
            Kind::Wifi => ("Guest", "", 1, 0.),
            Kind::Warning => ("WARNING", "HIGH VOLTAGE", 1, 0.),
        };
        Self {
            kind,
            text: text.into(),
            extra: extra.into(),
            count,
            width,
            code: String::new(),
            option: kind != Kind::Wifi,
            start: 1,
            digits: if kind == Kind::Ports { 2 } else { 3 },
            preset: 0,
            security: "WPA",
            hidden: false,
            barcode: if kind == Kind::Asset { "Code128" } else { "QR" },
        }
    }

    fn fields(&mut self, ui: &mut egui::Ui) {
        let (a, b) = match self.kind {
            Kind::Ports => ("Prefix", "Suffix"),
            Kind::Asset => ("Asset ID", "Heading"),
            Kind::Serial => ("Prefix", "Suffix"),
            Kind::Flag => ("Front", "Back (optional)"),
            Kind::Wrap => ("Text", ""),
            Kind::Bin => ("Part", "Details"),
            Kind::Wifi => ("Network name", ""),
            Kind::Warning => ("Heading", "Message"),
        };
        ui.spacing_mut().text_edit_width = 226.;
        egui::Grid::new("fields")
            .num_columns(2)
            .spacing([12., 7.])
            .show(ui, |ui| {
                ui.label(a);
                ui.text_edit_singleline(&mut self.text);
                ui.end_row();
                if !b.is_empty() {
                    ui.label(b);
                    ui.text_edit_singleline(&mut self.extra);
                    ui.end_row();
                }
                if self.kind == Kind::Wifi {
                    ui.label("Security");
                    egui::ComboBox::from_id_salt("security")
                        .selected_text(self.security)
                        .show_ui(ui, |ui| {
                            for value in ["WPA", "WEP", "Open"] {
                                ui.selectable_value(&mut self.security, value, value);
                            }
                        });
                    ui.end_row();
                    if self.security != "Open" {
                        ui.label("Password");
                        ui.add(egui::TextEdit::singleline(&mut self.extra).password(!self.option));
                        ui.end_row();
                        ui.label("");
                        ui.checkbox(&mut self.option, "Print password as text");
                        ui.end_row();
                    }
                    ui.label("");
                    ui.checkbox(&mut self.hidden, "Hidden network");
                    ui.end_row();
                }
                if self.kind == Kind::Ports {
                    ui.label("Panel");
                    egui::ComboBox::from_id_salt("panel")
                        .selected_text(
                            PORT_PITCH_PRESETS
                                .get(self.preset)
                                .map_or("Custom", |p| p.label),
                        )
                        .show_ui(ui, |ui| {
                            for (i, p) in PORT_PITCH_PRESETS.iter().enumerate() {
                                if ui.selectable_value(&mut self.preset, i, p.label).clicked() {
                                    self.width = p.pitch_mm;
                                    if PORT_PITCH_PRESETS
                                        .iter()
                                        .any(|preset| preset.default_prefix == self.text)
                                    {
                                        self.text = p.default_prefix.into();
                                    }
                                }
                            }
                        });
                    ui.end_row();
                }
                if matches!(self.kind, Kind::Ports | Kind::Flag | Kind::Wrap) {
                    let (label, range) = match self.kind {
                        Kind::Ports => ("Pitch", 4.0..=50.0),
                        Kind::Flag => ("Wing", 12.0..=80.0),
                        _ => ("Text area", 16.0..=120.0),
                    };
                    ui.label(label);
                    if ui
                        .add(
                            egui::DragValue::new(&mut self.width)
                                .range(range)
                                .speed(0.05)
                                .suffix(" mm"),
                        )
                        .changed()
                    {
                        self.preset = usize::MAX;
                    }
                    ui.end_row();
                }
                if matches!(self.kind, Kind::Serial | Kind::Ports | Kind::Wrap) {
                    ui.label(match self.kind {
                        Kind::Ports => "Ports",
                        Kind::Wrap => "Rows",
                        _ => "Labels",
                    });
                    ui.add(egui::DragValue::new(&mut self.count).range(1..=1000));
                    ui.end_row();
                    if self.kind != Kind::Wrap {
                        ui.label("Numbering");
                        ui.horizontal(|ui| {
                            ui.label("Start");
                            ui.add(egui::DragValue::new(&mut self.start));
                            ui.label("Digits");
                            ui.add(egui::DragValue::new(&mut self.digits).range(1..=20));
                        });
                        ui.end_row();
                    }
                }
                if self.kind == Kind::Bin {
                    ui.label("Code data");
                    ui.text_edit_singleline(&mut self.code);
                    ui.end_row();
                }
                if matches!(self.kind, Kind::Serial | Kind::Asset | Kind::Bin) {
                    ui.label("Barcode");
                    egui::ComboBox::from_id_salt("barcode")
                        .selected_text(self.barcode)
                        .show_ui(ui, |ui| {
                            for option in ["QR", "Data Matrix", "Code128", "EAN-13", "None"] {
                                if option != "None" || self.kind != Kind::Asset {
                                    ui.selectable_value(&mut self.barcode, option, option);
                                }
                            }
                        });
                    ui.end_row();
                }
            });
        if self.kind == Kind::Wifi && self.security != "Open" {
            ui.small(
                "The QR code and saved project contain the password even when the text is hidden.",
            );
        }
        if self.kind == Kind::Warning {
            ui.small(
                "Check the symbol and wording before use. This template is not a certified sign.",
            );
        }
    }

    fn template(&self, font: &str) -> LabelTemplate {
        let text = self.text.clone();
        let extra = (!self.extra.is_empty()).then(|| self.extra.clone());
        let font_name = font.to_owned();
        let frame = Some("simple".into());
        let symbology = (self.barcode != "None").then(|| self.barcode.replace('-', ""));
        let (count, start, pad_digits) = (self.count, self.start, self.digits);
        match self.kind {
            Kind::Ports => LabelTemplate::PortStrip {
                preset: PORT_PITCH_PRESETS.get(self.preset).map(|p| p.id.into()),
                pitch_mm: Some(self.width),
                count,
                start,
                pad_digits,
                prefix: text,
                suffix: self.extra.clone(),
                custom_labels: vec![],
                dividers: true,
                outer_frame: true,
                font_name,
            },
            Kind::Serial => LabelTemplate::SerializedBatch {
                prefix: text,
                suffix: self.extra.clone(),
                start,
                count,
                pad_digits,
                subtitle: None,
                symbology,
                icon_id: None,
                frame,
                uniform_width_mm: None,
                font_name,
            },
            Kind::Asset => LabelTemplate::AssetTag {
                header: extra,
                asset_id: text,
                subtitle: None,
                symbology,
                frame,
                count: 1,
                start,
                pad_digits,
                font_name,
            },
            Kind::Flag => LabelTemplate::CableFlag {
                left_text: text,
                right_text: extra,
                wing_width_mm: self.width,
                tail_gap_mm: 8.,
                fold_guide: true,
                frame,
                font_name,
            },
            Kind::Wrap => LabelTemplate::CableWrap {
                text,
                repeats: count,
                width_mm: self.width,
                dividers: true,
                font_name,
            },
            Kind::Bin => LabelTemplate::ComponentBin {
                value: text,
                details: extra,
                barcode_data: (!self.code.is_empty() && symbology.is_some())
                    .then(|| self.code.clone()),
                symbology,
                icon_id: None,
                frame,
                font_name,
            },
            Kind::Wifi => LabelTemplate::WifiQr {
                ssid: text,
                password: if self.security == "Open" {
                    String::new()
                } else {
                    self.extra.clone()
                },
                security: self.security.into(),
                hidden: self.hidden,
                title: None,
                show_password: self.option,
                frame,
                font_name,
            },
            Kind::Warning => LabelTemplate::SafetyTag {
                signal_word: text,
                message: self.extra.clone(),
                icon_id: None,
                frame,
                font_name,
            },
        }
    }
}

pub struct Templates {
    forms: Vec<Form>,
    selected: usize,
    last: Option<(Form, u8, u16, u32, String)>,
    labels: Vec<LoadedTrack>,
    preview: Option<egui::TextureHandle>,
    error: Option<String>,
    index: usize,
}

impl Default for Templates {
    fn default() -> Self {
        Self {
            forms: KINDS.iter().map(|(k, _)| Form::new(*k)).collect(),
            selected: 0,
            last: None,
            labels: vec![],
            preview: None,
            error: None,
            index: 0,
        }
    }
}

fn render_label(
    label: &LoadedTrack,
    state: &AppState,
    renderer: &mut TextRenderer,
) -> Result<LabelBitmap, String> {
    let mut doc = state.document();
    doc.version = ptouch_render::document::DOCUMENT_VERSION;
    label.apply_to(&mut doc);
    let page = label.page();
    render_document_with_margins(
        &doc,
        state.tape_width_px,
        state.target_dpi(),
        renderer,
        page.width_mm,
        page.left_mm,
        page.right_mm,
    )
    .map_err(|e| e.to_string())?
    .bitmap
    .ok_or_else(|| "Enter label content to see a preview.".into())
}

impl Templates {
    fn ui(&mut self, ui: &mut egui::Ui, state: &mut AppState, renderer: &mut TextRenderer) {
        ui.heading("Label templates");
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            for (i, (_, title)) in KINDS.iter().enumerate() {
                ui.selectable_value(&mut self.selected, i, *title);
            }
        });
        ui.separator();
        let form = &mut self.forms[self.selected];
        ui.push_id(self.selected, |ui| form.fields(ui));
        let key = (
            form.clone(),
            state.tape_width_mm,
            state.target_dpi(),
            state.tape_width_px,
            state.font_name.clone(),
        );
        if self.last.as_ref() != Some(&key) {
            self.preview = None;
            self.index = 0;
            self.error = None;
            self.labels =
                generate_with_renderer(&form.template(&key.4), key.1, key.2, key.3, renderer)
                    .unwrap_or_else(|e| {
                        self.error = Some(e);
                        vec![]
                    });
            self.last = Some(key);
        }
        ui.separator();
        let n = self.labels.len();
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("{} mm tape", state.tape_width_mm));
            if n > 1 {
                if ui
                    .add_enabled(self.index > 0, egui::Button::new("Previous"))
                    .clicked()
                {
                    self.index -= 1;
                    self.preview = None;
                    self.error = None;
                }
                ui.label(format!("Label {} of {n}", self.index + 1));
                if ui
                    .add_enabled(self.index + 1 < n, egui::Button::new("Next"))
                    .clicked()
                {
                    self.index += 1;
                    self.preview = None;
                    self.error = None;
                }
            }
            if let Some(length) = self
                .labels
                .iter()
                .map(|t| t.page().width_mm)
                .sum::<Option<f64>>()
                .filter(|_| n > 0)
            {
                ui.label(format!("{length:.1} mm total before feed"));
            }
        });
        if self.preview.is_none()
            && self.error.is_none()
            && let Some(t) = self.labels.get(self.index)
        {
            match render_label(t, state, renderer) {
                Ok(bmp) => {
                    self.preview = Some(texture(ui.ctx(), "template_preview", &bmp));
                    self.error = None;
                }
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(tex) = &self.preview {
            let size = tex.size_vec2();
            let scale = (ui.available_width() / size.x).min(104. / size.y).min(3.);
            ui.image((tex.id(), size * scale));
        }
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
    }
    fn actions(&mut self, ui: &mut egui::Ui, state: &mut AppState) -> bool {
        let n = self.labels.len();
        let keep = !state.elements.is_empty()
            || !state.project.labels.is_empty()
            || state.document_session.current_path().is_some();
        let verb = if keep { "Add" } else { "Create" };
        let title = if n > 1 {
            format!("{verb} {n} labels")
        } else {
            format!("{verb} label")
        };
        if keep {
            ui.small("New labels will be added after your existing labels.");
        }
        if ui
            .add_enabled(self.preview.is_some(), egui::Button::new(title))
            .clicked()
        {
            state.add_labels(std::mem::take(&mut self.labels));
            return true;
        }
        false
    }
}

pub fn show(ctx: &egui::Context, state: &mut AppState, renderer: &mut TextRenderer) {
    let Some(mut picker) = state.catalog.take() else {
        return;
    };
    let response = egui::Modal::new("label_catalog".into()).show(ctx, |ui| {
        ui.set_width((ctx.content_rect().width() - 60.).clamp(300., 672.));
        match &mut picker {
            Catalog::Icons(p) => p.ui(ui, state) || ui.button("Cancel").clicked(),
            Catalog::Templates(p) => {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .max_height((ctx.content_rect().height() - 96.).clamp(160., 396.))
                    .show(ui, |ui| p.ui(ui, state, renderer));
                ui.separator();
                ui.horizontal_wrapped(|ui| p.actions(ui, state) || ui.button("Cancel").clicked())
                    .inner
            }
        }
    });
    if !response.should_close() && !response.inner {
        state.catalog = Some(picker);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn template_picker_defaults_produce_editable_labels() {
        let mut state = AppState::default();
        let mut renderer = TextRenderer::new();
        for (kind, title) in KINDS {
            let mut form = Form::new(kind);
            if kind == Kind::Wifi {
                form.extra = "guest wifi".into();
            }
            let labels = generate_with_renderer(
                &form.template(&state.font_name),
                state.tape_width_mm,
                state.target_dpi(),
                state.tape_width_px,
                &mut renderer,
            )
            .unwrap_or_else(|e| panic!("{title}: {e}"));
            assert_eq!(labels.len(), if kind == Kind::Serial { 4 } else { 1 });
            for label in &labels {
                render_label(label, &state, &mut renderer)
                    .unwrap_or_else(|e| panic!("{title}: {e}"));
            }
            state.add_labels(labels);
            assert!(state.is_free_layout());
        }
        assert_eq!(state.project.labels.len(), 11);
    }
}
