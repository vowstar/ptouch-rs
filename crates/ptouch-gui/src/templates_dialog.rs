// SPDX-License-Identifier: GPL-3.0-or-later

//! Industry-standard printable label & identifier tag generator dialog for `ptouch-gui`.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use ptouch_render::barcode::BarcodeSymbology;
use ptouch_render::document::{LabelDocument, render_document_with_margins};
use ptouch_render::frame::FrameKind;
use ptouch_render::icons::VECTOR_ICONS;
use ptouch_render::templates::{LabelTemplate, PORT_PITCH_PRESETS, generate_with_renderer};
use ptouch_render::text::TextRenderer;

use crate::state::AppState;
use crate::tracks::{LabelTrack, MAX_MANUAL_WIDTH_MM, MIN_MANUAL_WIDTH_MM};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TemplateTab {
    #[default]
    WifiQr,
    AssetTag,
    CableFlag,
    CableWrap,
    PortStrip,
    SafetyTag,
    ComponentBin,
    SerializedBatch,
}

impl TemplateTab {
    pub const ALL: &'static [Self] = &[
        Self::WifiQr,
        Self::AssetTag,
        Self::CableFlag,
        Self::CableWrap,
        Self::PortStrip,
        Self::SafetyTag,
        Self::ComponentBin,
        Self::SerializedBatch,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::WifiQr => "Wi-Fi QR Card",
            Self::AssetTag => "IT / Asset Tag",
            Self::CableFlag => "Cable Flag (TIA-606)",
            Self::CableWrap => "Cable Wrap (360°)",
            Self::PortStrip => "Patch Panel / DIN Strip",
            Self::SafetyTag => "Safety / ANSI Warning",
            Self::ComponentBin => "Parts / SMD Bin",
            Self::SerializedBatch => "Serialized Batch",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::WifiQr => "Scannable phone Wi-Fi QR code + readable SSID and password",
            Self::AssetTag => "Property / equipment tag with Code 128, Data Matrix, or QR",
            Self::CableFlag => "Fold-over wire tag with mirrored or A/B endpoints + fold guide",
            Self::CableWrap => "Repeated stacked ID lines readable 360° around a cable",
            Self::PortStrip => {
                "Exact millimeter pitch strip for RJ45, Keystone, DIN rail, or terminal blocks"
            }
            Self::SafetyTag => {
                "ANSI Z535 / ISO 7010 hazard warning with vector icon and heavy border"
            }
            Self::ComponentBin => {
                "Value, spec/MPN, optional Data Matrix/QR SKU, and component icon"
            }
            Self::SerializedBatch => {
                "Auto-incrementing label sequence with optional matching barcodes"
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct TemplatesDialogState {
    pub open: bool,
    pub tab: TemplateTab,
    pub append_tracks: bool,
    pub error: Option<String>,

    // Live interactive preview overrides (applied to generated tracks too!)
    pub preview_index: usize,
    pub manual_width_mm: Option<f64>,
    pub custom_margins: bool,
    pub equal_margins: bool,
    pub margin_left_mm: f64,
    pub margin_right_mm: f64,
    pub width_inline_editing: bool,
    pub width_inline_text: String,
    pub width_inline_focus: bool,

    // Wi-Fi QR
    pub wifi_title: String,
    pub wifi_ssid: String,
    pub wifi_password: String,
    pub wifi_security: String,
    pub wifi_hidden: bool,
    pub wifi_show_password: bool,
    pub wifi_frame: Option<FrameKind>,

    // Asset Tag
    pub asset_header: String,
    pub asset_id: String,
    pub asset_subtitle: String,
    pub asset_symbology: BarcodeSymbology,
    pub asset_count: usize,
    pub asset_start: usize,
    pub asset_pad: usize,
    pub asset_frame: Option<FrameKind>,

    // Cable Flag
    pub flag_left: String,
    pub flag_right: String,
    pub flag_same_both_sides: bool,
    pub flag_wing_mm: f64,
    pub flag_gap_mm: f64,
    pub flag_fold_guide: bool,
    pub flag_frame: Option<FrameKind>,

    // Cable Wrap
    pub wrap_text: String,
    pub wrap_repeats: usize,
    pub wrap_width_mm: f64,
    pub wrap_dividers: bool,

    // Port Strip
    pub port_preset_idx: usize,
    pub port_pitch_mm: f64,
    pub port_count: usize,
    pub port_start: usize,
    pub port_pad: usize,
    pub port_prefix: String,
    pub port_suffix: String,
    pub port_custom_csv: String,
    pub port_dividers: bool,
    pub port_outer_frame: bool,

    // Safety Tag
    pub safety_signal: String,
    pub safety_message: String,
    pub safety_icon_id: String,
    pub safety_frame: Option<FrameKind>,

    // Component Bin
    pub bin_value: String,
    pub bin_details: String,
    pub bin_barcode: String,
    pub bin_symbology: BarcodeSymbology,
    pub bin_icon_id: String,
    pub bin_frame: Option<FrameKind>,

    // Serialized Batch
    pub ser_prefix: String,
    pub ser_suffix: String,
    pub ser_start: usize,
    pub ser_count: usize,
    pub ser_pad: usize,
    pub ser_subtitle: String,
    pub ser_include_barcode: bool,
    pub ser_symbology: BarcodeSymbology,
    pub ser_frame: Option<FrameKind>,
}

impl Default for TemplatesDialogState {
    fn default() -> Self {
        Self {
            open: false,
            tab: TemplateTab::WifiQr,
            append_tracks: true,
            error: None,

            preview_index: 0,
            manual_width_mm: None,
            custom_margins: false,
            equal_margins: true,
            margin_left_mm: 2.0,
            margin_right_mm: 2.0,
            width_inline_editing: false,
            width_inline_text: String::new(),
            width_inline_focus: false,

            wifi_title: "GUEST WI-FI".into(),
            wifi_ssid: "Workshop-Guest".into(),
            wifi_password: String::new(),
            wifi_security: "WPA".into(),
            wifi_hidden: false,
            wifi_show_password: false,
            wifi_frame: Some(FrameKind::Rounded),

            asset_header: "LAB PROPERTY".into(),
            asset_id: "ASSET-".into(),
            asset_subtitle: "DO NOT REMOVE".into(),
            asset_symbology: BarcodeSymbology::Code128,
            asset_count: 1,
            asset_start: 1,
            asset_pad: 4,
            asset_frame: Some(FrameKind::ThickThin),

            flag_left: "SW1-P14\nVLAN 20".into(),
            flag_right: "RACK2-U04\nETH0".into(),
            flag_same_both_sides: true,
            flag_wing_mm: 28.0,
            flag_gap_mm: 8.0,
            flag_fold_guide: true,
            flag_frame: Some(FrameKind::Simple),

            wrap_text: "CAT6A-SW1-P14".into(),
            wrap_repeats: 4,
            wrap_width_mm: 36.0,
            wrap_dividers: true,

            port_preset_idx: 0,
            port_pitch_mm: PORT_PITCH_PRESETS[0].pitch_mm,
            port_count: PORT_PITCH_PRESETS[0].default_count,
            port_start: 1,
            port_pad: 2,
            port_prefix: PORT_PITCH_PRESETS[0].default_prefix.into(),
            port_suffix: String::new(),
            port_custom_csv: String::new(),
            port_dividers: true,
            port_outer_frame: true,

            safety_signal: "WARNING".into(),
            safety_message: "HIGH VOLTAGE 240V AC\nDISCONNECT BEFORE SERVICE".into(),
            safety_icon_id: "warn_high_voltage".into(),
            safety_frame: Some(FrameKind::ThickThin),

            bin_value: "10kΩ 1% 0603".into(),
            bin_details: "1/10W • RC0603FR-0710KL".into(),
            bin_barcode: "C25804".into(),
            bin_symbology: BarcodeSymbology::DataMatrix,
            bin_icon_id: "elec_resistor".into(),
            bin_frame: Some(FrameKind::Simple),

            ser_prefix: "SRV-".into(),
            ser_suffix: String::new(),
            ser_start: 1,
            ser_count: 5,
            ser_pad: 3,
            ser_subtitle: "RACK A".into(),
            ser_include_barcode: true,
            ser_symbology: BarcodeSymbology::Code128,
            ser_frame: Some(FrameKind::Simple),
        }
    }
}

fn frame_kind_key(kind: Option<FrameKind>) -> Option<String> {
    kind.map(|k| {
        match k {
            FrameKind::Simple => "simple",
            FrameKind::Double => "double",
            FrameKind::ThickThin => "thick_thin",
            FrameKind::Rounded => "rounded",
            FrameKind::Chamfered => "chamfered",
            FrameKind::Notched => "notched",
            FrameKind::Brackets => "brackets",
            FrameKind::Stitched => "stitched",
            FrameKind::CornerStars => "corner_stars",
            FrameKind::CornerDiamonds => "corner_diamonds",
            FrameKind::CornerScrolls => "corner_scrolls",
            FrameKind::PearlBorder => "pearl_border",
            FrameKind::Scalloped => "scalloped",
            FrameKind::Badge => "badge",
        }
        .to_string()
    })
}

fn symbology_key(sym: BarcodeSymbology) -> String {
    match sym {
        BarcodeSymbology::QrCode => "qr_code",
        BarcodeSymbology::DataMatrix => "data_matrix",
        BarcodeSymbology::Code128 => "code128",
        BarcodeSymbology::Code39 => "code39",
        BarcodeSymbology::Code93 => "code93",
        BarcodeSymbology::Ean13 => "ean13",
        BarcodeSymbology::Ean8 => "ean8",
        BarcodeSymbology::UpcA => "upc_a",
        BarcodeSymbology::Itf => "itf",
        BarcodeSymbology::Codabar => "codabar",
    }
    .to_string()
}

fn frame_selector(ui: &mut egui::Ui, id: &str, value: &mut Option<FrameKind>) {
    let selected = value.map(FrameKind::label).unwrap_or("None");
    egui::ComboBox::from_id_salt(id)
        .selected_text(selected)
        .show_ui(ui, |ui| {
            ui.selectable_value(value, None, "None");
            ui.separator();
            for &k in FrameKind::GEOMETRIC {
                ui.selectable_value(value, Some(k), k.label());
            }
            ui.separator();
            for &k in FrameKind::DECORATIVE {
                ui.selectable_value(value, Some(k), k.label());
            }
        });
}

fn symbology_selector(ui: &mut egui::Ui, id: &str, value: &mut BarcodeSymbology) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(value.label())
        .show_ui(ui, |ui| {
            ui.weak("2D Matrix");
            for &sym in BarcodeSymbology::TWO_D {
                ui.selectable_value(value, sym, sym.label());
            }
            ui.separator();
            ui.weak("1D Linear");
            for &sym in BarcodeSymbology::ONE_D {
                ui.selectable_value(value, sym, sym.label());
            }
        });
}

fn icon_selector(ui: &mut egui::Ui, id: &str, icon_id: &mut String) {
    let current = VECTOR_ICONS
        .iter()
        .find(|i| i.id == icon_id.as_str())
        .map(|i| i.name)
        .unwrap_or("None");
    egui::ComboBox::from_id_salt(id)
        .selected_text(current)
        .show_ui(ui, |ui| {
            if ui.selectable_label(icon_id.is_empty(), "None").clicked() {
                icon_id.clear();
            }
            ui.separator();
            for icon in VECTOR_ICONS {
                if ui
                    .selectable_label(
                        icon_id == icon.id,
                        format!("{} ({})", icon.name, icon.category.label()),
                    )
                    .clicked()
                {
                    *icon_id = icon.id.to_string();
                }
            }
        });
}

impl TemplatesDialogState {
    fn build_template(&self, font_name: &str) -> LabelTemplate {
        let font = font_name.to_string();
        match self.tab {
            TemplateTab::WifiQr => LabelTemplate::WifiQr {
                ssid: self.wifi_ssid.clone(),
                password: if self.wifi_security == "nopass" {
                    String::new()
                } else {
                    self.wifi_password.clone()
                },
                security: self.wifi_security.clone(),
                hidden: self.wifi_hidden,
                title: (!self.wifi_title.trim().is_empty()).then(|| self.wifi_title.clone()),
                show_password: self.wifi_show_password,
                frame: Some(frame_kind_key(self.wifi_frame).unwrap_or_else(|| "none".into())),
                font_name: font,
            },
            TemplateTab::AssetTag => LabelTemplate::AssetTag {
                header: (!self.asset_header.trim().is_empty()).then(|| self.asset_header.clone()),
                asset_id: if self.asset_count == 1 && self.asset_id.ends_with('-') {
                    format!(
                        "{}{:0width$}",
                        self.asset_id,
                        self.asset_start,
                        width = self.asset_pad
                    )
                } else {
                    self.asset_id.clone()
                },
                subtitle: (!self.asset_subtitle.trim().is_empty())
                    .then(|| self.asset_subtitle.clone()),
                symbology: Some(symbology_key(self.asset_symbology)),
                frame: Some(frame_kind_key(self.asset_frame).unwrap_or_else(|| "none".into())),
                count: self.asset_count,
                start: self.asset_start,
                pad_digits: self.asset_pad,
                font_name: font,
            },
            TemplateTab::CableFlag => LabelTemplate::CableFlag {
                left_text: self.flag_left.clone(),
                right_text: if self.flag_same_both_sides {
                    None
                } else {
                    Some(self.flag_right.clone())
                },
                wing_width_mm: self.flag_wing_mm,
                tail_gap_mm: self.flag_gap_mm,
                fold_guide: self.flag_fold_guide,
                frame: Some(frame_kind_key(self.flag_frame).unwrap_or_else(|| "none".into())),
                font_name: font,
            },
            TemplateTab::CableWrap => LabelTemplate::CableWrap {
                text: self.wrap_text.clone(),
                repeats: self.wrap_repeats,
                width_mm: self.wrap_width_mm,
                dividers: self.wrap_dividers,
                font_name: font,
            },
            TemplateTab::PortStrip => {
                let custom_labels: Vec<String> = self
                    .port_custom_csv
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                LabelTemplate::PortStrip {
                    preset: PORT_PITCH_PRESETS
                        .get(self.port_preset_idx)
                        .map(|p| p.id.to_string()),
                    pitch_mm: Some(self.port_pitch_mm),
                    count: self.port_count,
                    start: self.port_start,
                    pad_digits: self.port_pad,
                    prefix: self.port_prefix.clone(),
                    suffix: self.port_suffix.clone(),
                    custom_labels,
                    dividers: self.port_dividers,
                    outer_frame: self.port_outer_frame,
                    font_name: font,
                }
            }
            TemplateTab::SafetyTag => LabelTemplate::SafetyTag {
                signal_word: self.safety_signal.clone(),
                message: self.safety_message.clone(),
                icon_id: (!self.safety_icon_id.trim().is_empty())
                    .then(|| self.safety_icon_id.clone()),
                frame: Some(frame_kind_key(self.safety_frame).unwrap_or_else(|| "none".into())),
                font_name: font,
            },
            TemplateTab::ComponentBin => LabelTemplate::ComponentBin {
                value: self.bin_value.clone(),
                details: (!self.bin_details.trim().is_empty()).then(|| self.bin_details.clone()),
                barcode_data: (!self.bin_barcode.trim().is_empty())
                    .then(|| self.bin_barcode.clone()),
                symbology: Some(symbology_key(self.bin_symbology)),
                icon_id: (!self.bin_icon_id.trim().is_empty()).then(|| self.bin_icon_id.clone()),
                frame: Some(frame_kind_key(self.bin_frame).unwrap_or_else(|| "none".into())),
                font_name: font,
            },
            TemplateTab::SerializedBatch => LabelTemplate::SerializedBatch {
                prefix: self.ser_prefix.clone(),
                suffix: self.ser_suffix.clone(),
                start: self.ser_start,
                count: self.ser_count,
                pad_digits: self.ser_pad,
                subtitle: (!self.ser_subtitle.trim().is_empty()).then(|| self.ser_subtitle.clone()),
                symbology: self
                    .ser_include_barcode
                    .then(|| symbology_key(self.ser_symbology)),
                icon_id: None,
                frame: frame_kind_key(self.ser_frame),
                uniform_width_mm: self.manual_width_mm,
                font_name: font,
            },
        }
    }

    fn effective_margins_mm(&self) -> (f64, f64) {
        if self.custom_margins {
            let l = self.margin_left_mm.clamp(0.0, 100.0);
            let r = if self.equal_margins {
                l
            } else {
                self.margin_right_mm.clamp(0.0, 100.0)
            };
            (l, r)
        } else {
            (0.0, 0.0)
        }
    }

    fn preview_fingerprint(
        &self,
        tpl: &LabelTemplate,
        tape_mm: u8,
        tape_px: u32,
        dpi: u16,
        high_res: bool,
    ) -> u64 {
        let mut h = DefaultHasher::new();
        if let Ok(json) = serde_json::to_string(tpl) {
            json.hash(&mut h);
        }
        tape_mm.hash(&mut h);
        tape_px.hash(&mut h);
        dpi.hash(&mut h);
        high_res.hash(&mut h);
        self.preview_index.hash(&mut h);
        self.manual_width_mm.map(f64::to_bits).hash(&mut h);
        self.custom_margins.hash(&mut h);
        self.equal_margins.hash(&mut h);
        self.margin_left_mm.to_bits().hash(&mut h);
        self.margin_right_mm.to_bits().hash(&mut h);
        h.finish()
    }
}

#[derive(Clone)]
struct CachedTemplatePreview {
    fingerprint: u64,
    total_count: usize,
    track_name: String,
    width_mm: f64,
    texture: Option<egui::TextureHandle>,
    error: Option<String>,
}

#[derive(Clone, Copy)]
struct TplWidthDrag {
    start_x: f32,
    start_mm: f64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TplMarginSide {
    Left,
    Right,
}

#[derive(Clone, Copy)]
struct TplMarginDrag {
    side: TplMarginSide,
    start_x: f32,
    start_mm: f64,
}

fn quantize_tpl_mm(val: f64, step: f64) -> f64 {
    if step <= 0.0 {
        val
    } else {
        (val / step).round() * step
    }
}

pub fn show_templates_dialog(ctx: &egui::Context, state: &mut AppState) {
    if !state.templates_dialog.open {
        return;
    }

    let mut open = state.templates_dialog.open;
    let mut close_clicked = false;
    let mut generate_clicked = false;
    let mut generate_and_print_clicked = false;
    let tape_mm = state.tape_width_mm;
    let tape_px = state.tape_width_px.max(16);
    let dpi = state.target_dpi();
    let high_res = state.is_high_res_180x360();
    let font_name = state.font_name.clone();
    let snap_step = if state.snap_enabled {
        state.snap_increment_mm.max(0.1)
    } else {
        0.1
    };

    // Build / refresh cached live template preview texture when parameters change.
    let preview_cache_id = egui::Id::new("ptouch_templates_live_preview_cache");
    let tpl_now = state.templates_dialog.build_template(&font_name);
    let fp = state
        .templates_dialog
        .preview_fingerprint(&tpl_now, tape_mm, tape_px, dpi, high_res);
    let cached_preview = ctx
        .data(|d| d.get_temp::<CachedTemplatePreview>(preview_cache_id))
        .filter(|c| c.fingerprint == fp);
    let preview = if let Some(c) = cached_preview {
        c
    } else {
        let computed = match generate_with_renderer(
            &tpl_now,
            tape_mm,
            dpi,
            tape_px,
            state
                .scene_measurement_renderer
                .get_or_insert_with(TextRenderer::new),
        ) {
            Ok(tracks) if !tracks.is_empty() => {
                let total_count = tracks.len();
                let idx = state.templates_dialog.preview_index.min(total_count - 1);
                let tr = &tracks[idx];
                let effective_manual_w = state
                    .templates_dialog
                    .manual_width_mm
                    .or(tr.manual_width_mm);
                let (ml, mr) = if state.templates_dialog.custom_margins {
                    state.templates_dialog.effective_margins_mm()
                } else if tr.custom_margins {
                    (
                        tr.margin_left_mm,
                        if tr.equal_margins {
                            tr.margin_left_mm
                        } else {
                            tr.margin_right_mm
                        },
                    )
                } else {
                    (0.0, 0.0)
                };
                let doc = LabelDocument {
                    version: ptouch_render::document::DOCUMENT_VERSION,
                    tape_width_mm: tape_mm,
                    dpi,
                    font_name: font_name.clone(),
                    font_margin: state.font_margin,
                    flip_h: tr.flip_h,
                    flip_v: tr.flip_v,
                    elements: tr.elements.clone(),
                };
                let (render_dpi, render_px) = if high_res {
                    (360u16, tape_px.saturating_mul(2))
                } else {
                    (dpi, tape_px)
                };
                let renderer = state
                    .scene_measurement_renderer
                    .get_or_insert_with(TextRenderer::new);
                match render_document_with_margins(
                    &doc,
                    render_px,
                    render_dpi,
                    renderer,
                    effective_manual_w,
                    ml,
                    mr,
                ) {
                    Ok(rendered) => {
                        if let Some(raw_bm) = rendered.bitmap {
                            let bm = if high_res {
                                raw_bm.downsample_vertical_2x(tape_px)
                            } else {
                                raw_bm
                            };
                            let width_mm = effective_manual_w.unwrap_or_else(|| {
                                f64::from(bm.width()) * 25.4 / f64::from(render_dpi)
                            });
                            let rgba = bm.to_rgba_image_stretched_y(if high_res { 2 } else { 1 });
                            let max_side = ctx.input(|i| i.max_texture_side) as u32;
                            let rgba = if rgba.width() > max_side || rgba.height() > max_side {
                                let scale =
                                    max_side as f32 / rgba.width().max(rgba.height()) as f32;
                                image::imageops::resize(
                                    &rgba,
                                    (rgba.width() as f32 * scale).floor().max(1.0) as u32,
                                    (rgba.height() as f32 * scale).floor().max(1.0) as u32,
                                    image::imageops::FilterType::Nearest,
                                )
                            } else {
                                rgba
                            };
                            let size = [rgba.width() as usize, rgba.height() as usize];
                            let img =
                                egui::ColorImage::from_rgba_unmultiplied(size, &rgba.into_raw());
                            let tex = ctx.load_texture(
                                "template_live_preview",
                                img,
                                egui::TextureOptions::NEAREST,
                            );
                            CachedTemplatePreview {
                                fingerprint: fp,
                                total_count,
                                track_name: tr.name.clone(),
                                width_mm,
                                texture: Some(tex),
                                error: None,
                            }
                        } else {
                            CachedTemplatePreview {
                                fingerprint: fp,
                                total_count,
                                track_name: tr.name.clone(),
                                width_mm: effective_manual_w.unwrap_or(30.0),
                                texture: None,
                                error: Some("Template rendered empty.".into()),
                            }
                        }
                    }
                    Err(err) => CachedTemplatePreview {
                        fingerprint: fp,
                        total_count,
                        track_name: tr.name.clone(),
                        width_mm: effective_manual_w.unwrap_or(30.0),
                        texture: None,
                        error: Some(err.to_string()),
                    },
                }
            }
            Ok(_) => CachedTemplatePreview {
                fingerprint: fp,
                total_count: 0,
                track_name: String::new(),
                width_mm: 30.0,
                texture: None,
                error: Some("Template generated no labels.".into()),
            },
            Err(err) => CachedTemplatePreview {
                fingerprint: fp,
                total_count: 0,
                track_name: String::new(),
                width_mm: 30.0,
                texture: None,
                error: Some(err),
            },
        };
        ctx.data_mut(|d| d.insert_temp(preview_cache_id, computed.clone()));
        computed
    };

    let width_drag_id = egui::Id::new("ptouch_tpl_width_drag");
    let margin_drag_id = egui::Id::new("ptouch_tpl_margin_drag");

    egui::Window::new("Industry Label & Tag Templates")
        .open(&mut open)
        .default_size([760.0, 610.0])
        .min_size([620.0, 500.0])
        .resizable(true)
        .collapsible(false)
        .show(ctx, |ui| {
            ui.set_min_width(ui.available_width());
            let dlg = &mut state.templates_dialog;
            let dpi_desc = if high_res {
                "180×360 High-Res".to_string()
            } else {
                format!("{dpi} DPI")
            };
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "Designing for {tape_mm} mm tape ({dpi_desc})"
                    ))
                    .small()
                    .color(crate::theme::TEXT_SECONDARY),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.checkbox(&mut dlg.append_tracks, "Append below existing labels")
                        .on_hover_text("Checked: adds new label track(s) below your current stack. Unchecked: replaces all labels. Save first to keep a copy.");
                });
            });
            ui.separator();

            // --- Interactive Live Label Preview Strip (matching Studio Canvas controls) ---
            egui::Frame::NONE
                .fill(crate::theme::CARD_BG)
                .stroke(egui::Stroke::new(1.0, crate::theme::BORDER))
                .corner_radius(egui::CornerRadius::same(6))
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    // Preview top bar: title, batch stepper, custom margins, reset auto
                    ui.horizontal_wrapped(|ui| {
                        let label_title = if preview.track_name.is_empty() {
                            "Live Preview".to_string()
                        } else {
                            format!("Live Preview — {}", preview.track_name)
                        };
                        ui.strong(label_title);
                        if preview.total_count > 1 {
                            let cur = dlg.preview_index.min(preview.total_count - 1);
                            if ui
                                .add_enabled(cur > 0, egui::Button::new("◀").small())
                                .on_hover_text("Preview previous label in this batch")
                                .clicked()
                            {
                                dlg.preview_index = cur.saturating_sub(1);
                            }
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} / {}",
                                    cur + 1,
                                    preview.total_count
                                ))
                                .small()
                                .color(crate::theme::TEXT_SECONDARY),
                            );
                            if ui
                                .add_enabled(
                                    cur + 1 < preview.total_count,
                                    egui::Button::new("▶").small(),
                                )
                                .on_hover_text("Preview next label in this batch")
                                .clicked()
                            {
                                dlg.preview_index = (cur + 1).min(preview.total_count - 1);
                            }
                        }

                        ui.separator();
                        ui.checkbox(&mut dlg.custom_margins, "Custom margins")
                            .on_hover_text(
                                "Add draggable left/right blank margins directly on the template preview",
                            );
                        if dlg.custom_margins {
                            if ui
                                .checkbox(&mut dlg.equal_margins, "Equal L/R")
                                .on_hover_text("Keep left and right margins symmetric")
                                .changed()
                                && dlg.equal_margins
                            {
                                dlg.margin_right_mm = dlg.margin_left_mm;
                            }
                            ui.label(
                                egui::RichText::new(if dlg.equal_margins {
                                    format!("{:.1} mm", dlg.margin_left_mm)
                                } else {
                                    format!(
                                        "L {:.1} / R {:.1} mm",
                                        dlg.margin_left_mm, dlg.margin_right_mm
                                    )
                                })
                                .small()
                                .color(crate::theme::ACCENT_HOVER),
                            );
                        }
                        if dlg.manual_width_mm.is_some()
                            && ui
                                .small_button("Reset Auto")
                                .on_hover_text("Return template length to automatic sizing")
                                .clicked()
                        {
                            dlg.manual_width_mm = None;
                        }
                    });
                    ui.add_space(6.0);

                    if let Some(tex) = &preview.texture {
                        let [tw, th] = tex.size();
                        let physical_mm = if tape_mm == 4 { 3.5_f32 } else { f32::from(tape_mm) };
                        let printable_mm = (f32::from(tape_px as u16) * 25.4 / f32::from(dpi)).max(1.0);
                        let avail_w = ui.available_width();
                        const HANDLE_W: f32 = 12.0;
                        const PILL_W: f32 = 98.0;
                        const EXTRA_W: f32 = HANDLE_W + PILL_W + 24.0;
                        let max_strip_w = (avail_w - EXTRA_W).max(120.0);
                        let max_strip_h = 104.0_f32;
                        let aspect = (tw as f32 / (th as f32).max(1.0)).max(0.2);
                        let printable_h = (max_strip_w / aspect).min(max_strip_h * (printable_mm / physical_mm.max(printable_mm)));
                        let strip_w = (printable_h * aspect).clamp(60.0, max_strip_w);
                        let tape_h = (printable_h * (physical_mm / printable_mm).max(1.0)).min(max_strip_h + 14.0);
                        let margin_y = ((tape_h - printable_h) * 0.5).max(0.0);
                        let px_per_mm = (strip_w / (preview.width_mm as f32).max(1.0)).max(0.5);

                        let area_h = tape_h + 22.0;
                        let (area_rect, _) = ui.allocate_exact_size(
                            egui::vec2(avail_w, area_h),
                            egui::Sense::hover(),
                        );
                        let painter = ui.painter();
                        painter.rect_filled(area_rect, 4.0, crate::theme::CANVAS_BG);

                        let total_row_w = strip_w + 5.0 + HANDLE_W + 6.0 + PILL_W;
                        let start_x = (area_rect.center().x - total_row_w * 0.5)
                            .max(area_rect.left() + 8.0);
                        let tape_top = area_rect.top() + 14.0;
                        let tape_rect = egui::Rect::from_min_size(
                            egui::pos2(start_x, tape_top),
                            egui::vec2(strip_w, tape_h),
                        );
                        let label_rect = egui::Rect::from_min_size(
                            egui::pos2(start_x, tape_top + margin_y),
                            egui::vec2(strip_w, printable_h),
                        );
                        let handle_rect = egui::Rect::from_min_size(
                            egui::pos2(label_rect.right() + 5.0, tape_rect.top()),
                            egui::vec2(HANDLE_W, tape_rect.height()),
                        );
                        let pill_rect = egui::Rect::from_center_size(
                            egui::pos2(handle_rect.right() + 6.0 + PILL_W * 0.5, label_rect.center().y),
                            egui::vec2(PILL_W, 34.0),
                        );

                        // Tape margins + white printable surface + rendered preview
                        painter.rect_filled(tape_rect, 0.0, crate::theme::TAPE_MARGIN_BG);
                        painter.rect_filled(label_rect, 0.0, egui::Color32::WHITE);
                        painter.image(
                            tex.id(),
                            label_rect,
                            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                            egui::Color32::WHITE,
                        );
                        painter.rect_stroke(
                            label_rect,
                            0.0,
                            egui::Stroke::new(1.0, egui::Color32::from_gray(128)),
                            egui::StrokeKind::Outside,
                        );

                        // Draggable custom margin handles (matching main Studio canvas)
                        if dlg.custom_margins {
                            let (ml, mr) = dlg.effective_margins_mm();
                            let left_w = ((ml as f32) * px_per_mm).clamp(0.0, label_rect.width() * 0.48);
                            let right_w = ((mr as f32) * px_per_mm).clamp(0.0, label_rect.width() * 0.48);
                            let shade = egui::Color32::from_rgba_unmultiplied(0x4f, 0x8c, 0xff, 34);
                            let guide = egui::Color32::from_rgba_unmultiplied(0x4f, 0x8c, 0xff, 200);
                            if left_w > 0.5 {
                                painter.rect_filled(
                                    egui::Rect::from_min_max(
                                        label_rect.min,
                                        egui::pos2(label_rect.left() + left_w, label_rect.bottom()),
                                    ),
                                    0.0,
                                    shade,
                                );
                            }
                            if right_w > 0.5 {
                                painter.rect_filled(
                                    egui::Rect::from_min_max(
                                        egui::pos2(label_rect.right() - right_w, label_rect.top()),
                                        label_rect.max,
                                    ),
                                    0.0,
                                    shade,
                                );
                            }
                            let lx = label_rect.left() + left_w;
                            let rx = label_rect.right() - right_w;
                            for (side, gx) in [(TplMarginSide::Left, lx), (TplMarginSide::Right, rx)] {
                                let mut y = tape_rect.top();
                                while y < tape_rect.bottom() {
                                    let y2 = (y + 4.0).min(tape_rect.bottom());
                                    painter.line_segment(
                                        [egui::pos2(gx, y), egui::pos2(gx, y2)],
                                        egui::Stroke::new(1.2, guide),
                                    );
                                    y += 7.0;
                                }
                                let poly = vec![
                                    egui::pos2(gx - 5.5, tape_rect.top() - 7.0),
                                    egui::pos2(gx + 5.5, tape_rect.top() - 7.0),
                                    egui::pos2(gx, tape_rect.top() + 2.5),
                                ];
                                painter.add(egui::Shape::convex_polygon(
                                    poly,
                                    crate::theme::ACCENT,
                                    egui::Stroke::new(1.0, egui::Color32::WHITE),
                                ));
                                let hit = egui::Rect::from_center_size(
                                    egui::pos2(gx, tape_rect.top() - 2.0),
                                    egui::vec2(16.0, 18.0),
                                );
                                let m_resp = ui.interact(
                                    hit,
                                    ui.id().with(("tpl_margin_handle", side as u8)),
                                    egui::Sense::drag(),
                                );
                                if m_resp.hovered() || m_resp.dragged() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                                }
                                if m_resp.drag_started()
                                    && let Some(pos) = m_resp.interact_pointer_pos()
                                {
                                    let start_mm = match side {
                                        TplMarginSide::Left => dlg.margin_left_mm,
                                        TplMarginSide::Right => {
                                            if dlg.equal_margins {
                                                dlg.margin_left_mm
                                            } else {
                                                dlg.margin_right_mm
                                            }
                                        }
                                    };
                                    ui.ctx().data_mut(|d| {
                                        d.insert_temp(
                                            margin_drag_id,
                                            TplMarginDrag {
                                                side,
                                                start_x: pos.x,
                                                start_mm,
                                            },
                                        );
                                    });
                                }
                                if m_resp.dragged()
                                    && let Some(md) = ui
                                        .ctx()
                                        .data(|d| d.get_temp::<TplMarginDrag>(margin_drag_id))
                                    && md.side == side
                                    && let Some(pos) = m_resp.interact_pointer_pos()
                                {
                                    let delta_mm = f64::from(pos.x - md.start_x)
                                        / f64::from(px_per_mm).max(0.5);
                                    let raw = match side {
                                        TplMarginSide::Left => (md.start_mm + delta_mm).clamp(0.0, 100.0),
                                        TplMarginSide::Right => (md.start_mm - delta_mm).clamp(0.0, 100.0),
                                    };
                                    let snapped = quantize_tpl_mm(raw, snap_step).clamp(0.0, 100.0);
                                    match side {
                                        TplMarginSide::Left => {
                                            dlg.margin_left_mm = snapped;
                                            if dlg.equal_margins {
                                                dlg.margin_right_mm = snapped;
                                            }
                                        }
                                        TplMarginSide::Right => {
                                            if dlg.equal_margins {
                                                dlg.margin_left_mm = snapped;
                                                dlg.margin_right_mm = snapped;
                                            } else {
                                                dlg.margin_right_mm = snapped;
                                            }
                                        }
                                    }
                                }
                                if m_resp.drag_stopped() {
                                    ui.ctx().data_mut(|d| d.remove::<TplMarginDrag>(margin_drag_id));
                                }
                            }
                        }

                        // Right-edge drag-to-resize manual width handle
                        let handle_resp = ui.interact(
                            handle_rect,
                            ui.id().with("tpl_width_handle"),
                            egui::Sense::drag(),
                        );
                        let is_manual = dlg.manual_width_mm.is_some();
                        let handle_fill = if handle_resp.dragged() || handle_resp.hovered() {
                            crate::theme::ACCENT
                        } else if is_manual {
                            crate::theme::ACCENT_SUBTLE
                        } else {
                            crate::theme::SURFACE_HOVER
                        };
                        painter.rect(
                            handle_rect,
                            egui::CornerRadius {
                                nw: 0,
                                sw: 0,
                                ne: 4,
                                se: 4,
                            },
                            handle_fill,
                            egui::Stroke::new(
                                1.0,
                                if handle_resp.dragged() || handle_resp.hovered() {
                                    crate::theme::ACCENT_HOVER
                                } else {
                                    crate::theme::BORDER_STRONG
                                },
                            ),
                            egui::StrokeKind::Inside,
                        );
                        let hc = handle_rect.center();
                        let dot_col = if handle_resp.dragged() || handle_resp.hovered() {
                            egui::Color32::WHITE
                        } else {
                            crate::theme::TEXT_SECONDARY
                        };
                        for dy in [-6.0_f32, 0.0, 6.0] {
                            painter.circle_filled(egui::pos2(hc.x, hc.y + dy), 1.4, dot_col);
                        }
                        if handle_resp.hovered() || handle_resp.dragged() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                        }
                        if handle_resp.drag_started()
                            && let Some(pos) = handle_resp.interact_pointer_pos()
                        {
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(
                                    width_drag_id,
                                    TplWidthDrag {
                                        start_x: pos.x,
                                        start_mm: preview.width_mm,
                                    },
                                );
                            });
                        }
                        if handle_resp.dragged()
                            && let Some(wd) = ui
                                .ctx()
                                .data(|d| d.get_temp::<TplWidthDrag>(width_drag_id))
                            && let Some(pos) = handle_resp.interact_pointer_pos()
                        {
                            let delta_mm =
                                f64::from(pos.x - wd.start_x) / f64::from(px_per_mm).max(0.5);
                            let snapped = quantize_tpl_mm(wd.start_mm + delta_mm, snap_step)
                                .clamp(MIN_MANUAL_WIDTH_MM, MAX_MANUAL_WIDTH_MM);
                            dlg.manual_width_mm = Some(snapped);
                        }
                        if handle_resp.drag_stopped() {
                            ui.ctx().data_mut(|d| d.remove::<TplWidthDrag>(width_drag_id));
                        }
                        handle_resp.on_hover_text(
                            "Drag horizontally to set a custom manual label length (mm)",
                        );

                        // Clickable width measurement pill off the right edge
                        let pill_resp = ui.interact(
                            pill_rect,
                            ui.id().with("tpl_width_pill"),
                            egui::Sense::click(),
                        );
                        painter.rect(
                            pill_rect,
                            egui::CornerRadius::same(5),
                            if pill_resp.hovered() {
                                crate::theme::FIELD_BG_HOVER
                            } else {
                                crate::theme::SURFACE
                            },
                            egui::Stroke::new(
                                if pill_resp.hovered() || dlg.width_inline_editing {
                                    1.5
                                } else {
                                    1.0
                                },
                                if is_manual || pill_resp.hovered() || dlg.width_inline_editing {
                                    crate::theme::ACCENT
                                } else {
                                    crate::theme::BORDER
                                },
                            ),
                            egui::StrokeKind::Inside,
                        );
                        if dlg.width_inline_editing {
                            let mut pill_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .id(ui.id().with("tpl_width_inline_edit"))
                                    .max_rect(pill_rect.shrink(3.0)),
                            );
                            let te = pill_ui.add(
                                egui::TextEdit::singleline(&mut dlg.width_inline_text)
                                    .desired_width(pill_rect.width() - 8.0)
                                    .font(egui::FontId::monospace(11.5)),
                            );
                            if dlg.width_inline_focus {
                                te.request_focus();
                                dlg.width_inline_focus = false;
                            }
                            let enter = pill_ui.input(|i| i.key_pressed(egui::Key::Enter));
                            let esc = pill_ui.input(|i| i.key_pressed(egui::Key::Escape));
                            if esc {
                                dlg.width_inline_editing = false;
                            } else if enter || te.lost_focus() {
                                if let Some(val) =
                                    crate::widgets::parse_decimal(&dlg.width_inline_text)
                                    && val.is_finite()
                                    && val >= MIN_MANUAL_WIDTH_MM
                                {
                                    dlg.manual_width_mm =
                                        Some(val.clamp(MIN_MANUAL_WIDTH_MM, MAX_MANUAL_WIDTH_MM));
                                }
                                dlg.width_inline_editing = false;
                            }
                        } else {
                            painter.text(
                                egui::pos2(pill_rect.center().x, pill_rect.top() + 10.5),
                                egui::Align2::CENTER_CENTER,
                                format!("↔ {:.1} mm", preview.width_mm),
                                egui::FontId::monospace(11.5),
                                crate::theme::TEXT_PRIMARY,
                            );
                            painter.text(
                                egui::pos2(pill_rect.center().x, pill_rect.bottom() - 9.0),
                                egui::Align2::CENTER_CENTER,
                                if is_manual {
                                    "Manual (click)"
                                } else {
                                    "Auto (click)"
                                },
                                egui::FontId::proportional(9.2),
                                if is_manual {
                                    crate::theme::ACCENT_HOVER
                                } else {
                                    crate::theme::TEXT_MUTED
                                },
                            );
                            if pill_resp.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
                            }
                            if pill_resp
                                .on_hover_text("Click to type an exact manual label length in mm")
                                .clicked()
                            {
                                dlg.width_inline_editing = true;
                                dlg.width_inline_text = format!("{:.1}", preview.width_mm);
                                dlg.width_inline_focus = true;
                            }
                        }
                    } else if let Some(err) = &preview.error {
                        ui.colored_label(crate::theme::WARNING, format!("Preview: {err}"));
                    }
                });

            ui.add_space(6.0);

            ui.columns(2, |cols| {
                // Left rail: template categories
                cols[0].set_max_width(210.0);
                cols[0].vertical(|ui| {
                    for &tab in TemplateTab::ALL {
                        let selected = dlg.tab == tab;
                        let resp = ui.add_sized(
                            [ui.available_width().min(195.0), 30.0],
                            egui::Button::selectable(selected, tab.label()),
                        );
                        if resp.clicked() {
                            dlg.tab = tab;
                            dlg.preview_index = 0;
                            dlg.manual_width_mm = None;
                            dlg.error = None;
                        }
                    }
                });

                // Right pane: parameters for the selected template
                cols[1].vertical(|ui| {
                    ui.heading(dlg.tab.label());
                    ui.label(
                        egui::RichText::new(dlg.tab.subtitle())
                            .small()
                            .color(crate::theme::TEXT_SECONDARY),
                    );
                    ui.add_space(8.0);

                    egui::ScrollArea::vertical()
                        .max_height(265.0)
                        .show(ui, |ui| match dlg.tab {
                            TemplateTab::WifiQr => {
                                egui::Grid::new("tpl_wifi_grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                                    ui.label("Header title:");
                                    ui.text_edit_singleline(&mut dlg.wifi_title);
                                    ui.end_row();
                                    ui.label("Network SSID:");
                                    ui.text_edit_singleline(&mut dlg.wifi_ssid);
                                    ui.end_row();
                                    ui.label("Password:");
                                    ui.add_enabled(dlg.wifi_security!="nopass",egui::TextEdit::singleline(&mut dlg.wifi_password).password(true));
                                    ui.end_row();
                                    ui.label("Security:");
                                    egui::ComboBox::from_id_salt("tpl_wifi_sec")
                                        .selected_text(&dlg.wifi_security)
                                        .show_ui(ui, |ui| {
                                            for sec in ["WPA", "WEP", "nopass"] {
                                                ui.selectable_value(&mut dlg.wifi_security, sec.into(), sec);
                                            }
                                        });
                                    ui.end_row();
                                    ui.label("Outer frame:");
                                    frame_selector(ui, "tpl_wifi_frame", &mut dlg.wifi_frame);
                                    ui.end_row();
                                });
                                ui.horizontal(|ui| {
                                    ui.add_enabled(dlg.wifi_security!="nopass",egui::Checkbox::new(&mut dlg.wifi_show_password, "Print password text")).on_hover_text("The QR code and saved file contain the password even when the text is hidden.");
                                    ui.checkbox(&mut dlg.wifi_hidden, "Hidden SSID");
                                });
                            }
                            TemplateTab::AssetTag => {
                                egui::Grid::new("tpl_asset_grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                                    ui.label("Header:");
                                    ui.text_edit_singleline(&mut dlg.asset_header);
                                    ui.end_row();
                                    ui.label("Asset ID / Prefix:");
                                    ui.text_edit_singleline(&mut dlg.asset_id);
                                    ui.end_row();
                                    ui.label("Subtitle:");
                                    ui.text_edit_singleline(&mut dlg.asset_subtitle);
                                    ui.end_row();
                                    ui.label("Barcode / 2D:");
                                    symbology_selector(ui, "tpl_asset_sym", &mut dlg.asset_symbology);
                                    ui.end_row();
                                    ui.label("Count / Start:");
                                    ui.horizontal(|ui| {
                                        ui.add(egui::DragValue::new(&mut dlg.asset_count).range(1..=1000).prefix("×"));
                                        ui.add(egui::DragValue::new(&mut dlg.asset_start).range(0..=99999).prefix("start "));
                                        ui.add(egui::DragValue::new(&mut dlg.asset_pad).range(1..=6).prefix("pad "));
                                    });
                                    ui.end_row();
                                    ui.label("Outer frame:");
                                    frame_selector(ui, "tpl_asset_frame", &mut dlg.asset_frame);
                                    ui.end_row();
                                });
                            }
                            TemplateTab::CableFlag => {
                                egui::Grid::new("tpl_flag_grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                                    ui.label("Left wing text:");
                                    ui.add(egui::TextEdit::multiline(&mut dlg.flag_left).desired_rows(2));
                                    ui.end_row();
                                    ui.label("Right wing:");
                                    ui.checkbox(&mut dlg.flag_same_both_sides, "Duplicate left text on both faces");
                                    ui.end_row();
                                    if !dlg.flag_same_both_sides {
                                        ui.label("Right wing text:");
                                        ui.add(egui::TextEdit::multiline(&mut dlg.flag_right).desired_rows(2));
                                        ui.end_row();
                                    }
                                    ui.label("Wing / Fold gap:");
                                    ui.horizontal(|ui| {
                                        ui.add(egui::DragValue::new(&mut dlg.flag_wing_mm).range(12.0..=80.0).speed(0.5).suffix(" mm wing"));
                                        ui.add(egui::DragValue::new(&mut dlg.flag_gap_mm).range(3.0..=40.0).speed(0.5).suffix(" mm gap"));
                                    });
                                    ui.end_row();
                                    ui.label("Outer frame:");
                                    frame_selector(ui, "tpl_flag_frame", &mut dlg.flag_frame);
                                    ui.end_row();
                                });
                                ui.checkbox(&mut dlg.flag_fold_guide, "Print dashed center fold guide");
                            }
                            TemplateTab::CableWrap => {
                                egui::Grid::new("tpl_wrap_grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                                    ui.label("Cable ID:");
                                    ui.text_edit_singleline(&mut dlg.wrap_text);
                                    ui.end_row();
                                    ui.label("Stacked rows:");
                                    ui.add(egui::DragValue::new(&mut dlg.wrap_repeats).range(2..=6).suffix(" lines"));
                                    ui.end_row();
                                    ui.label("Wrap width:");
                                    ui.add(egui::DragValue::new(&mut dlg.wrap_width_mm).range(16.0..=120.0).speed(0.5).suffix(" mm"));
                                    ui.end_row();
                                });
                                ui.checkbox(&mut dlg.wrap_dividers, "Print hairline dividers between rows");
                            }
                            TemplateTab::PortStrip => {
                                egui::Grid::new("tpl_port_grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                                    ui.label("Standard pitch:");
                                    egui::ComboBox::from_id_salt("tpl_port_preset")
                                        .selected_text(PORT_PITCH_PRESETS[dlg.port_preset_idx].label)
                                        .show_ui(ui, |ui| {
                                            for (idx, p) in PORT_PITCH_PRESETS.iter().enumerate() {
                                                if ui.selectable_label(dlg.port_preset_idx == idx, p.label).clicked() {
                                                    dlg.port_preset_idx = idx;
                                                    dlg.port_pitch_mm = p.pitch_mm;
                                                    dlg.port_prefix = p.default_prefix.into();
                                                    dlg.port_count = p.default_count;
                                                }
                                            }
                                        });
                                    ui.end_row();
                                    ui.label("Exact pitch / count:");
                                    ui.horizontal(|ui| {
                                        ui.add(egui::DragValue::new(&mut dlg.port_pitch_mm).range(4.0..=50.0).speed(0.1).suffix(" mm"));
                                        ui.add(egui::DragValue::new(&mut dlg.port_count).range(1..=1000).prefix("×"));
                                    });
                                    ui.end_row();
                                    ui.label("Prefix / Start / Pad:");
                                    ui.horizontal(|ui| {
                                        ui.add(egui::TextEdit::singleline(&mut dlg.port_prefix).desired_width(55.0));
                                        ui.add(egui::DragValue::new(&mut dlg.port_start).range(0..=999).prefix("from "));
                                        ui.add(egui::DragValue::new(&mut dlg.port_pad).range(0..=4).prefix("pad "));
                                    });
                                    ui.end_row();
                                    ui.label("Custom CSV (opt.):");
                                    ui.add(egui::TextEdit::singleline(&mut dlg.port_custom_csv).hint_text("e.g. WAN, LAN1, AP, NAS"));
                                    ui.end_row();
                                });
                                ui.horizontal(|ui| {
                                    ui.checkbox(&mut dlg.port_dividers, "Port dividers");
                                    ui.checkbox(&mut dlg.port_outer_frame, "Outer border");
                                });
                                ui.small(format!(
                                    "Total physical strip length: {:.1} mm",
                                    dlg.port_pitch_mm * (dlg.port_count as f64)
                                ));
                            }
                            TemplateTab::SafetyTag => {
                                egui::Grid::new("tpl_safety_grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                                    ui.label("Signal word:");
                                    egui::ComboBox::from_id_salt("tpl_safety_sig")
                                        .selected_text(&dlg.safety_signal)
                                        .show_ui(ui, |ui| {
                                            for w in ["DANGER", "WARNING", "CAUTION", "NOTICE", "LOCKOUT"] {
                                                ui.selectable_value(&mut dlg.safety_signal, w.into(), w);
                                            }
                                        });
                                    ui.end_row();
                                    ui.label("Hazard message:");
                                    ui.add(egui::TextEdit::multiline(&mut dlg.safety_message).desired_rows(2));
                                    ui.end_row();
                                    ui.label("Warning icon:");
                                    icon_selector(ui, "tpl_safety_icon", &mut dlg.safety_icon_id);
                                    ui.end_row();
                                    ui.label("Outer frame:");
                                    frame_selector(ui, "tpl_safety_frame", &mut dlg.safety_frame);
                                    ui.end_row();
                                });
                            }
                            TemplateTab::ComponentBin => {
                                egui::Grid::new("tpl_bin_grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                                    ui.label("Primary value:");
                                    ui.text_edit_singleline(&mut dlg.bin_value);
                                    ui.end_row();
                                    ui.label("Specs / MPN:");
                                    ui.text_edit_singleline(&mut dlg.bin_details);
                                    ui.end_row();
                                    ui.label("SKU / URL barcode:");
                                    ui.text_edit_singleline(&mut dlg.bin_barcode);
                                    ui.end_row();
                                    ui.label("Barcode type:");
                                    symbology_selector(ui, "tpl_bin_sym", &mut dlg.bin_symbology);
                                    ui.end_row();
                                    ui.label("Icon:");
                                    icon_selector(ui, "tpl_bin_icon", &mut dlg.bin_icon_id);
                                    ui.end_row();
                                    ui.label("Outer frame:");
                                    frame_selector(ui, "tpl_bin_frame", &mut dlg.bin_frame);
                                    ui.end_row();
                                });
                            }
                            TemplateTab::SerializedBatch => {
                                egui::Grid::new("tpl_ser_grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                                    ui.label("Prefix / Suffix:");
                                    ui.horizontal(|ui| {
                                        ui.add(egui::TextEdit::singleline(&mut dlg.ser_prefix).desired_width(80.0));
                                        ui.add(egui::TextEdit::singleline(&mut dlg.ser_suffix).desired_width(60.0).hint_text("suffix"));
                                    });
                                    ui.end_row();
                                    ui.label("Start / Count / Pad:");
                                    ui.horizontal(|ui| {
                                        ui.add(egui::DragValue::new(&mut dlg.ser_start).range(0..=99999).prefix("from "));
                                        ui.add(egui::DragValue::new(&mut dlg.ser_count).range(1..=1000).prefix("×"));
                                        ui.add(egui::DragValue::new(&mut dlg.ser_pad).range(1..=6).prefix("pad "));
                                    });
                                    ui.end_row();
                                    ui.label("Subtitle (opt.):");
                                    ui.text_edit_singleline(&mut dlg.ser_subtitle);
                                    ui.end_row();
                                    ui.label("Matching barcode:");
                                    ui.horizontal(|ui| {
                                        ui.checkbox(&mut dlg.ser_include_barcode, "");
                                        if dlg.ser_include_barcode {
                                            symbology_selector(ui, "tpl_ser_sym", &mut dlg.ser_symbology);
                                        }
                                    });
                                    ui.end_row();
                                    ui.label("Outer frame:");
                                    frame_selector(ui, "tpl_ser_frame", &mut dlg.ser_frame);
                                    ui.end_row();
                                });
                            }
                        });

                    if let Some(err) = &dlg.error {
                        ui.add_space(4.0);
                        ui.colored_label(ui.visuals().error_fg_color, err);
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        let btn = egui::Button::new(
                            egui::RichText::new("Generate Label(s)")
                                .strong()
                                .color(egui::Color32::WHITE),
                        )
                        .fill(crate::theme::ACCENT);
                        if ui
                            .add(btn)
                            .on_hover_text("Add the generated template label(s) to the editor canvas")
                            .clicked()
                        {
                            generate_clicked = true;
                        }
                        if ui
                            .button("Generate & Print Preview")
                            .on_hover_text("Generate the label(s) and jump straight into Print Preview")
                            .clicked()
                        {
                            generate_and_print_clicked = true;
                        }
                        if ui.button("Close").clicked() {
                            close_clicked = true;
                        }
                    });
                });
            });
        });

    state.templates_dialog.open = open && !close_clicked;

    if generate_clicked || generate_and_print_clicked {
        let tpl = state.templates_dialog.build_template(&state.font_name);
        let override_w = state.templates_dialog.manual_width_mm;
        let override_margins = state.templates_dialog.custom_margins;
        let override_equal = state.templates_dialog.equal_margins;
        let override_ml = state.templates_dialog.margin_left_mm;
        let override_mr = state.templates_dialog.margin_right_mm;
        match generate_with_renderer(
            &tpl,
            state.tape_width_mm,
            state.target_dpi(),
            tape_px,
            state
                .scene_measurement_renderer
                .get_or_insert_with(TextRenderer::new),
        ) {
            Ok(generated) => {
                state.sync_active_track_out();
                state
                    .history
                    .observe(state.document(), state.selected_element, false, false, 0.0);
                let first_id = state.next_track_id;
                let mut next_id = first_id;
                let new_tracks: Vec<LabelTrack> = generated
                    .into_iter()
                    .map(|lt| {
                        let mut tr = LabelTrack::new(next_id, lt.name);
                        next_id += 1;
                        tr.manual_width_mm = override_w.or(lt.manual_width_mm);
                        if override_margins {
                            tr.custom_margins = true;
                            tr.equal_margins = override_equal;
                            tr.margin_left_mm = override_ml;
                            tr.margin_right_mm = if override_equal {
                                override_ml
                            } else {
                                override_mr
                            };
                        } else {
                            tr.custom_margins = lt.custom_margins;
                            tr.equal_margins = lt.equal_margins;
                            tr.margin_left_mm = lt.margin_left_mm;
                            tr.margin_right_mm = lt.margin_right_mm;
                        }
                        tr.joined_with_next = lt.joined_with_next;
                        tr.flip_h = lt.flip_h;
                        tr.flip_v = lt.flip_v;
                        tr.elements = lt.elements;
                        tr.needs_rerender = true;
                        tr
                    })
                    .collect();
                let count = new_tracks.len();
                state.document_version = state
                    .document_version
                    .max(ptouch_render::document::DOCUMENT_VERSION);
                let should_replace = !state.templates_dialog.append_tracks
                    || (state.tracks.len() == 1
                        && state.tracks[0].elements.is_empty()
                        && state.document_session.current_path().is_none()
                        && state.manual_width_mm.is_none());
                state.next_track_id = next_id;
                state.tracks[state.active_track].history = std::mem::take(&mut state.history);
                if should_replace {
                    state.removed_track = None;
                    state.tracks = new_tracks;
                    state.active_track = 0;
                } else {
                    let first = state.tracks.len();
                    state.tracks.extend(new_tracks);
                    state.active_track = first;
                }
                state.select_after_structure_change(state.active_track);
                state.mark_all_tracks_dirty();
                state.print_preview.needs_refresh = true;
                state.zoom_fit = true;
                state.mark_dirty();
                state.templates_dialog.error = None;
                state.templates_dialog.open = false;
                if generate_and_print_clicked {
                    state.print_preview.reset();
                    state.print_preview.open = true;
                    if !should_replace {
                        state.print_preview.generated = Some(first_id..next_id);
                        state.print_preview.scope = crate::print_preview::PrintScope::Generated;
                    }
                }
                state.status_message = format!("Generated {count} template label(s)");
            }
            Err(err) => {
                state.templates_dialog.error = Some(err);
            }
        }
    }
}
