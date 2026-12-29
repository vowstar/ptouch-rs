#![recursion_limit = "256"]
// SPDX-License-Identifier: MIT

//! Stdio Model Context Protocol (MCP) server for `ptouch-rs`.
//!
//! Exposes high-level label layout, icon discovery, visual preview rendering,
//! and live `ptouch-gui` workspace synchronization over standard JSON-RPC 2.0
//! stdio transport. Never prints directly to hardware without human action.

mod compose;
mod ipc_client;

use std::io::{self, BufRead, Write};
use std::path::Path;

use base64::Engine as _;
use serde_json::{Value, json};

use ptouch_render::document::{DOCUMENT_VERSION, LabelDocument};
use ptouch_render::font::list_fonts;
use ptouch_render::icons::{SymbolCategory, UNICODE_SYMBOLS, VECTOR_ICONS, search_icons};
use ptouch_render::studio_ipc::{IpcRequest, PreviewOptions};
use ptouch_render::studio_project::{parse_studio_project, serialize_studio_project};
use ptouch_render::templates::{LabelTemplate, generate_for_height};

use crate::compose::{
    ComposeRequest, compose_batch, preview_png_path_for, printable_height,
    render_project_contact_sheet, save_new,
};
use crate::ipc_client::{IpcResponse, launch_gui, send_request};

const SERVER_NAME: &str = "ptouch-mcp";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

fn tool_definitions() -> Value {
    json!([
        {
            "name": "ptouch_get_status",
            "description": "Inspect the live ptouch-gui workspace and connected Brother P-Touch printer (model, loaded tape width mm, media type, DPI, 180x360 High-Res state, active calibration profile, current stacked label tracks, and built-in icon/font counts). Always call this first before composing labels so you match the loaded tape width.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "ptouch_list_icons",
            "description": "Search the built-in monochrome SVG vector icon catalog (workshop/toolbox tools like wrench, screwdriver, socket, pliers, hex_key, drill, hammer, caliper, soldering_iron, multimeter; electrical/wiring; ISO safety warnings; prohibited signs; electronics/IT) and Unicode symbols.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Optional search keywords (e.g. 'wrench', 'socket', 'usb', 'warning')."
                    },
                    "category": {
                        "type": "string",
                        "description": "Optional category filter: 'all', 'tools', 'electrical', 'safety', 'prohibited', 'electronics', 'arrows', 'math', 'greek', 'supersub', 'currency'."
                    },
                    "include_unicode": {
                        "type": "boolean",
                        "description": "Also return matching Unicode symbols (default false)."
                    }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "ptouch_list_fonts",
            "description": "List installed system font families available for P-Touch label text rendering.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Optional case-insensitive substring filter."
                    },
                    "limit": {
                        "type": "integer",
                        "description": "Maximum number of font names to return (default 60)."
                    }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "ptouch_compose_labels",
            "description": "Compose a single label or a multi-label batch project (.ptl) with text, optional right/left built-in SVG icons, custom inline monochrome SVGs, or local images; optionally enforce uniform label width across the whole batch (e.g. 'auto_match' for aligned toolbox drawer labels); render a crisp 1-bit contact-sheet preview PNG for visual self-check; and live-push the labels straight into the running ptouch-gui window (with Undo support, never auto-printing).",
            "inputSchema": {
                "type": "object",
                "required": ["labels"],
                "properties": {
                    "tape_width_mm": {
                        "type": "integer",
                        "description": "Tape width in mm (6, 9, 12, 18, 24, 36). Omit to auto-use the connected printer's loaded tape (default 24)."
                    },
                    "dpi": {
                        "type": "integer",
                        "description": "Printhead DPI (180 or 360). Omit to use live printer DPI (default 180)."
                    },
                    "high_res_180x360": {
                        "type": "boolean",
                        "description": "Render preview at 180x360 High-Res (default matches live GUI)."
                    },
                    "font_name": {
                        "type": "string",
                        "description": "Default font family for all labels (default 'DejaVuSans')."
                    },
                    "uniform_width_mm": {
                        "description": "Make every label the same physical length: pass 'auto_match' to match the widest label automatically, or a number in mm (e.g. 85.0)."
                    },
                    "max_width_mm": {
                        "type": "number",
                        "description": "Optional maximum label length cap in mm; auto-sized text shrinks proportionally to stay within this width alongside icons and margins."
                    },
                    "labels": {
                        "type": "array",
                        "minItems": 1, "maxItems": 1000,
                        "description": "Ordered list of labels to stack as tracks in ptouch-gui.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "name": { "type": "string", "description": "Track title shown in the GUI (e.g. 'Drawer 1 — Wrenches')." },
                                "text": { "type": "string", "description": "Label text (supports multi-line with \\n)." },
                                "bold": { "type": "boolean" },
                                "italic": { "type": "boolean" },
                                "font_name": { "type": "string", "description": "Optional per-label font override." },
                                "font_size_pt": { "type": "number", "description": "Optional fixed font size in pt (omit for auto-fit to tape height)." },
                                "align": { "type": "string", "enum": ["left", "center", "right"] },
                                "icon_id": { "type": "string", "description": "Built-in monochrome SVG icon ID from ptouch_list_icons (e.g. 'tool_wrench', 'tool_socket')." },
                                "icon_svg": { "type": "string", "description": "Custom monochrome inline <svg viewBox='0 0 64 64'>...</svg> for tools/icons not in the built-in pack." },
                                "image_path": { "type": "string", "description": "Path to a local PNG/JPEG/SVG image to embed." },
                                "icon_position": { "type": "string", "enum": ["right", "left"], "description": "Place icon at end ('right', default) or start ('left') of label." },
                                "icon_scale": { "type": "number", "description": "Icon height fraction of printable tape (0.35..0.96, default 0.82)." },
                                "image_shading": { "type": "string", "enum": ["threshold", "hybrid", "floyd_steinberg", "atkinson", "bayer4x4", "halftone"] },
                                "image_threshold": { "type": "integer", "minimum": 1, "maximum": 254 },
                                "barcode": {
                                    "type": "object",
                                    "description": "Attach a native 1D/2D barcode or QR code (qr_code, data_matrix, code128, code39, code93, ean13, ean8, upc_a, itf, codabar).",
                                    "required": ["symbology", "data"],
                                    "properties": {
                                        "symbology": { "type": "string", "enum": ["qr_code", "data_matrix", "code128", "code39", "code93", "ean13", "ean8", "upc_a", "itf", "codabar"] },
                                        "data": { "type": "string" },
                                        "position": { "type": "string", "enum": ["right", "left"] },
                                        "scale": { "type": "number" },
                                        "ecc_level": { "type": "string", "enum": ["low", "medium", "quartile", "high"] },
                                        "human_readable": { "type": "boolean" },
                                        "check_digit": { "type": "boolean" },
                                        "bearer_bar": { "type": "boolean" }
                                    }
                                },
                                "wifi_qr": {
                                    "type": "object",
                                    "description": "Auto-format a scannable Wi-Fi QR code (WIFI:T:WPA;S:...;P:...;;).",
                                    "required": ["ssid"],
                                    "properties": {
                                        "ssid": { "type": "string" },
                                        "password": { "type": "string" },
                                        "security": { "type": "string", "enum": ["WPA", "WEP", "nopass"] },
                                        "hidden": { "type": "boolean" },
                                        "position": { "type": "string", "enum": ["left", "right"] }
                                    }
                                },
                                "border": { "type": "string", "enum": ["none", "solid", "dashed", "dotted"], "description": "Outline border around the text block only." },
                                "label_frame": { "type": "string", "enum": ["none", "simple", "double", "thick_thin", "rounded", "chamfered", "notched", "brackets", "stitched", "corner_stars", "corner_diamonds", "corner_scrolls", "pearl_border", "scalloped", "badge"], "description": "Full outer frame wrapping text, icon, and barcode together on the label." },
                                "width_mm": { "type": "number", "description": "Optional per-label manual width in mm." },
                                "margin_left_mm": { "type": "number" },
                                "margin_right_mm": { "type": "number" },
                                "double_height": { "type": "boolean", "description": "Join two strips into a double-height split label." }
                            }
                        }
                    },
                    "save_path": {
                        "type": "string",
                        "description": "Optional .ptl output file path. Omit to save under ~/.local/share/io.github.vowstar.ptouch-gui/ai_batches/."
                    },
                    "push_to_gui": {
                        "type": "boolean",
                        "description": "Push the batch live into the running ptouch-gui window (default true)."
                    },
                    "append_to_gui": {
                        "type": "boolean",
                        "description": "Append to existing labels (default true). Set false to replace a saved project."
                    },
                    "launch_gui_if_closed": {
                        "type": "boolean",
                        "description": "If ptouch-gui is not currently running, launch it with the saved .ptl file open (default false)."
                    },
                    "open_print_preview": {
                        "type": "boolean",
                        "description": "Open the Print Preview confirmation dialog inside ptouch-gui so the user can review and click Print (default false; never auto-prints)."
                    },
                    "render_previews": {
                        "type": "boolean",
                        "description": "Render and return a 1-bit contact-sheet preview PNG so you can visually verify your layout (default true)."
                    },
                    "cut_mode": {
                        "type": "string",
                        "enum": ["half_cut_strip", "half_cut_coil", "full_cut_each", "continuous_strip", "no_cut"],
                        "description": "Optional Print Preview cut mode preset to pre-select in ptouch-gui."
                    },
                    "margin": {
                        "type": "string",
                        "enum": ["tight", "standard", "wide"],
                        "description": "Optional Print Preview margin preset to pre-select in ptouch-gui."
                    }
                }
            }
        },
        {
            "name": "ptouch_generate_template",
            "description": "Generate industry-standard printable labels and identifier tags (Wi-Fi QR cards, IT/Asset barcode tags, TIA-606 fold-over cable flags, 360-degree cable wraps, exact-pitch RJ45/Keystone/DIN-rail/terminal port strips, ANSI Z535 safety warning tags, electronics/SMD parts bin tags with DataMatrix/QR, and auto-incrementing serialized batches), render a 1-bit contact-sheet preview PNG, and push live into ptouch-gui.",
            "inputSchema": {
                "type": "object",
                "required": ["template"],
                "properties": {
                    "template": {
                        "type": "string",
                        "enum": ["wifi_qr", "asset_tag", "cable_flag", "cable_wrap", "port_strip", "safety_tag", "component_bin", "serialized_batch"],
                        "description": "Required fields by template: wifi_qr uses ssid, asset_tag uses asset_id, cable_flag uses left_text, cable_wrap uses text, port_strip has defaults, safety_tag uses signal_word and message, component_bin uses value, serialized_batch uses prefix."
                    },
                    "ssid": {"type":"string"}, "password": {"type":"string"},
                    "show_password": {"type":"boolean","default":false},
                    "asset_id": {"type":"string"}, "left_text": {"type":"string"}, "right_text": {"type":"string"},
                    "text": {"type":"string"}, "signal_word": {"type":"string"}, "message": {"type":"string"},
                    "value": {"type":"string"}, "prefix": {"type":"string"}, "suffix": {"type":"string"},
                    "count": {"type":"integer","minimum":1,"maximum":1000},
                    "start": {"type":"integer","minimum":0}, "pad_digits": {"type":"integer","minimum":0,"maximum":128},
                    "pitch_mm": {"type":"number"}, "font_name": {"type":"string"},
                    "tape_width_mm": { "type": "integer", "description": "Tape width in mm (defaults to live GUI tape width or 24)." },
                    "dpi": { "type": "integer", "description": "Printhead DPI (180 or 360)." },
                    "high_res_180x360": { "type": "boolean" },
                    "push_to_gui": { "type": "boolean", "description": "Push live into running ptouch-gui (default true)." },
                    "append_to_gui": { "type": "boolean", "description": "Append below existing labels (default true)." },
                    "launch_gui_if_closed": { "type": "boolean" },
                    "open_print_preview": { "type": "boolean" },
                    "save_path": { "type": "string" }
                },
                "additionalProperties": true
            }
        },
        {
            "name": "ptouch_render_project",
            "description": "Render the live ptouch-gui workspace (or a .ptl file on disk) to a 1-bit contact-sheet preview PNG so you can visually inspect user edits or existing layouts.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": {
                        "type": "string",
                        "description": "Optional .ptl file path. Omit to render the live workspace currently open in ptouch-gui."
                    },
                    "output_png": {
                        "type": "string",
                        "description": "Optional path to save the rendered PNG."
                    }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "ptouch_open_in_gui",
            "description": "Load a saved .ptl project file into the running ptouch-gui window (or launch ptouch-gui if closed) and optionally pre-configure Print Preview settings (never auto-prints).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": {
                        "type": "string",
                        "description": "Path to a .ptl project file."
                    },
                    "append": { "type": "boolean", "default": true },
                    "open_print_preview": { "type": "boolean" },
                    "cut_mode": { "type": "string", "enum": ["half_cut_strip", "half_cut_coil", "full_cut_each", "continuous_strip", "no_cut"] },
                    "margin": { "type": "string", "enum": ["tight", "standard", "wide"] },
                    "copies": { "type": "integer", "minimum": 1, "maximum": 100 }
                },
                "additionalProperties": false
            }
        }
    ])
}

fn live_gui_status() -> Option<Value> {
    match send_request(&IpcRequest::GetStatus) {
        Ok(Some(IpcResponse::Ok {
            data: Some(val), ..
        })) => Some(val),
        _ => None,
    }
}

/// Send a single editor update, so a rejected import cannot change the print settings.
fn open_editor(
    path: Option<&Path>,
    toml: Option<String>,
    append: bool,
    options: PreviewOptions,
    launch: bool,
) -> Result<(bool, String), String> {
    if let Some(text) = toml.as_deref() {
        parse_studio_project(text)?;
    }
    match send_request(&IpcRequest::Update{toml,append,options:options.clone()})? {
        Some(IpcResponse::Ok{message,..})=>Ok((true,message)),
        Some(IpcResponse::Error{error})=>Err(error),
        None if launch=> {
            let binary=launch_gui(path,&options)?;
            Ok((false,format!("Launched {}",binary.display())))
        }
        None => Err("Saved to disk. On Linux or macOS, choose File > Allow local MCP access, or use launch_gui_if_closed.".into())
    }
}

fn push_saved(
    path: &Path,
    toml: String,
    append: bool,
    options: PreviewOptions,
    launch: bool,
) -> (bool, bool, Option<String>) {
    match open_editor(Some(path), Some(toml), append, options, launch) {
        Ok((connected, message)) => (connected, !connected, Some(message)),
        Err(error) => (false, false, Some(error)),
    }
}

fn save_proof(path: &Path, png: Option<&[u8]>) -> Result<Option<String>, String> {
    let output = preview_png_path_for(path);
    png.map(|data| {
        save_new(output.to_str(), "png", data)
            .map(|p| p.display().to_string())
            .map_err(|e| format!("Project saved at {}. {e}", path.display()))
    })
    .transpose()
}

fn handle_tool_call(name: &str, args: Value) -> Result<Value, String> {
    match name {
        "ptouch_get_status" => {
            let live = live_gui_status();
            let fonts = list_fonts();
            let payload = match live {
                Some(mut snap) => {
                    if let Some(obj) = snap.as_object_mut() {
                        // Omit raw project_toml from status summary to keep responses compact.
                        obj.remove("project_toml");
                        obj.insert("builtin_icon_count".into(), json!(VECTOR_ICONS.len()));
                        obj.insert("builtin_unicode_count".into(), json!(UNICODE_SYMBOLS.len()));
                        obj.insert("installed_font_count".into(), json!(fonts.len()));
                    }
                    snap
                }
                None => json!({
                    "gui_running": false,
                    "note": "No connected editor. On Linux or macOS, choose File > Allow local MCP access. You can still compose .ptl projects, render PNG previews, and pass launch_gui_if_closed=true to open them in ptouch-gui.",
                    "default_tape_width_mm": 24,
                    "default_dpi": 180,
                    "builtin_icon_count": VECTOR_ICONS.len(),
                    "builtin_unicode_count": UNICODE_SYMBOLS.len(),
                    "installed_font_count": fonts.len(),

                }),
            };
            Ok(json!({
                "content": [{
                    "type": "text",
                    "text": serde_json::to_string_pretty(&payload).unwrap_or_default()
                }]
            }))
        }

        "ptouch_list_icons" => {
            let query = args.get("query").and_then(Value::as_str).unwrap_or("");
            let cat = args
                .get("category")
                .and_then(Value::as_str)
                .and_then(SymbolCategory::from_name)
                .unwrap_or(SymbolCategory::All);
            let include_unicode = args
                .get("include_unicode")
                .and_then(Value::as_bool)
                .unwrap_or(false);

            let icons: Vec<Value> = search_icons(query, cat)
                .into_iter()
                .map(|i| {
                    json!({
                        "id": i.id,
                        "name": i.name,
                        "category": i.category.label(),
                        "keywords": i.keywords,
                    })
                })
                .collect();

            let mut result = json!({
                "vector_icons": icons,
                "count": icons.len(),
                "hint": "Pass any 'id' as icon_id in ptouch_compose_labels, or supply custom monochrome SVG markup via icon_svg."
            });

            if include_unicode {
                let q = query.trim().to_ascii_lowercase();
                let uni: Vec<Value> = UNICODE_SYMBOLS
                    .iter()
                    .filter(|s| {
                        (cat == SymbolCategory::All || s.category == cat)
                            && (q.is_empty()
                                || s.name.to_ascii_lowercase().contains(&q)
                                || s.keywords.to_ascii_lowercase().contains(&q)
                                || s.glyph.contains(&q))
                    })
                    .map(|s| {
                        json!({
                            "glyph": s.glyph,
                            "name": s.name,
                            "category": s.category.label(),
                        })
                    })
                    .collect();
                result["unicode_symbols"] = json!(uni);
            }

            Ok(json!({
                "content": [{
                    "type": "text",
                    "text": serde_json::to_string_pretty(&result).unwrap_or_default()
                }]
            }))
        }

        "ptouch_list_fonts" => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(60)
                .clamp(1, 500) as usize;
            let all = list_fonts();
            let filtered: Vec<String> = all
                .iter()
                .filter(|f| query.is_empty() || f.to_ascii_lowercase().contains(&query))
                .take(limit)
                .cloned()
                .collect();
            let payload = json!({
                "total_installed": all.len(),
                "returned": filtered.len(),
                "fonts": filtered,
            });
            Ok(json!({
                "content": [{
                    "type": "text",
                    "text": serde_json::to_string_pretty(&payload).unwrap_or_default()
                }]
            }))
        }

        "ptouch_compose_labels" => {
            // Inherit live printer tape width / DPI / High-Res / font when omitted by caller.
            let mut merged = args;
            let live = live_gui_status();
            if let Some(live) = live.as_ref()
                && let Some(obj) = merged.as_object_mut()
            {
                if !obj.contains_key("tape_width_mm")
                    && let Some(w) = live.get("media_width_mm")
                {
                    obj.insert("tape_width_mm".into(), w.clone());
                }
                if !obj.contains_key("dpi")
                    && let Some(d) = live.get("dpi")
                {
                    obj.insert("dpi".into(), d.clone());
                }
                if !obj.contains_key("high_res_180x360")
                    && let Some(hr) = live.get("high_res_180x360")
                {
                    obj.insert("high_res_180x360".into(), hr.clone());
                }
                if !obj.contains_key("font_name")
                    && let Some(f) = live.get("font_name")
                {
                    obj.insert("font_name".into(), f.clone());
                }
            }

            let mut req: ComposeRequest = serde_json::from_value(merged)
                .map_err(|e| format!("Invalid ptouch_compose_labels arguments: {e}"))?;
            req.high_res_180x360 &= req.dpi == 180;
            let out = compose_batch(&req, live.as_ref())?;
            let saved_ptl = save_new(req.save_path.as_deref(), "ptl", out.toml.as_bytes())?;
            let preview_png_path = save_proof(&saved_ptl, out.contact_sheet_png.as_deref())?;
            let (gui_synced, gui_launched, gui_note) = if req.push_to_gui {
                push_saved(
                    &saved_ptl,
                    out.toml,
                    req.append_to_gui,
                    PreviewOptions {
                        cut_mode: req.cut_mode,
                        margin: req.margin,
                        open_print_preview: req.open_print_preview,
                        high_res_180x360: Some(req.high_res_180x360),
                        ..Default::default()
                    },
                    req.launch_gui_if_closed,
                )
            } else {
                Default::default()
            };

            let summary = json!({
                "project_path": saved_ptl.display().to_string(),
                "preview_png_path": preview_png_path,
                "tape_width_mm": req.tape_width_mm,
                "dpi": req.dpi,
                "high_res_180x360": req.high_res_180x360,
                "gui_synced": gui_synced,
                "gui_launched": gui_launched,
                "gui_note": gui_note,
                "tracks": out.summaries,
            });

            let mut content = vec![json!({
                "type": "text",
                "text": serde_json::to_string_pretty(&summary).unwrap_or_default()
            })];
            if let Some(png) = out.contact_sheet_png {
                let b64 = base64::engine::general_purpose::STANDARD.encode(png);
                content.push(json!({
                    "type": "image",
                    "data": b64,
                    "mimeType": "image/png"
                }));
            }
            Ok(json!({ "content": content }))
        }

        "ptouch_generate_template" => {
            let live = live_gui_status();
            let mut args = args;
            if let Some(obj) = args.as_object_mut() {
                obj.entry("show_password").or_insert(json!(false));
                if let Some(font) = live.as_ref().and_then(|s| s.get("font_name")) {
                    obj.entry("font_name").or_insert_with(|| font.clone());
                }
            }
            let tape_width_mm = args
                .get("tape_width_mm")
                .and_then(Value::as_u64)
                .map(|v| u8::try_from(v).unwrap_or_default())
                .or_else(|| {
                    live.as_ref()
                        .and_then(|l| l.get("media_width_mm"))
                        .and_then(Value::as_u64)
                        .map(|v| u8::try_from(v).unwrap_or_default())
                })
                .unwrap_or(24);
            let dpi = args
                .get("dpi")
                .and_then(Value::as_u64)
                .map(|v| u16::try_from(v).unwrap_or_default())
                .or_else(|| {
                    live.as_ref()
                        .and_then(|l| l.get("dpi"))
                        .and_then(Value::as_u64)
                        .map(|v| u16::try_from(v).unwrap_or_default())
                })
                .unwrap_or(180);
            let high_res_180x360 = args
                .get("high_res_180x360")
                .and_then(Value::as_bool)
                .or_else(|| {
                    live.as_ref()
                        .and_then(|l| l.get("high_res_180x360"))
                        .and_then(Value::as_bool)
                })
                .unwrap_or(false)
                && dpi == 180;
            let push_to_gui = args
                .get("push_to_gui")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let append_to_gui = args
                .get("append_to_gui")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let launch_if_closed = args
                .get("launch_gui_if_closed")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let open_preview = args
                .get("open_print_preview")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let save_path = args.get("save_path").and_then(Value::as_str);

            let tpl: LabelTemplate = serde_json::from_value(args.clone())
                .map_err(|e| format!("Invalid ptouch_generate_template arguments: {e}"))?;
            let single_px = printable_height(tape_width_mm, dpi, live.as_ref())?;
            let tracks = generate_for_height(&tpl, tape_width_mm, dpi, single_px)?;
            let font_name = args
                .get("font_name")
                .and_then(Value::as_str)
                .or_else(|| {
                    live.as_ref()
                        .and_then(|l| l.get("font_name"))
                        .and_then(Value::as_str)
                })
                .unwrap_or("DejaVuSans")
                .to_string();
            let base_doc = LabelDocument {
                version: DOCUMENT_VERSION,
                tape_width_mm,
                dpi,
                font_name,
                font_margin: 0,
                flip_h: false,
                flip_v: false,
                elements: Vec::new(),
            };
            let toml = serialize_studio_project(&base_doc, &tracks, 0)?;
            let project = parse_studio_project(&toml)?;
            let (summaries, png) = render_project_contact_sheet(
                &project,
                single_px,
                high_res_180x360 && dpi == 180,
                true,
            )?;

            let saved_ptl = save_new(save_path, "ptl", toml.as_bytes())?;
            let preview_png_path = save_proof(&saved_ptl, png.as_deref())?;
            let (gui_synced, gui_launched, gui_note) = if push_to_gui {
                push_saved(
                    &saved_ptl,
                    toml,
                    append_to_gui,
                    PreviewOptions {
                        open_print_preview: open_preview,
                        high_res_180x360: Some(high_res_180x360),
                        ..Default::default()
                    },
                    launch_if_closed,
                )
            } else {
                Default::default()
            };

            let summary = json!({
                "project_path": saved_ptl.display().to_string(),
                "preview_png_path": preview_png_path,
                "tape_width_mm": tape_width_mm,
                "dpi": dpi,
                "high_res_180x360": high_res_180x360,
                "gui_synced": gui_synced,
                "gui_launched": gui_launched,
                "gui_note": gui_note,
                "tracks": summaries,
            });
            let mut content = vec![json!({
                "type": "text",
                "text": serde_json::to_string_pretty(&summary).unwrap_or_default(),
            })];
            if let Some(bytes) = png {
                content.push(json!({
                    "type": "image",
                    "data": base64::engine::general_purpose::STANDARD.encode(bytes),
                    "mimeType": "image/png",
                }));
            }
            Ok(json!({ "content": content }))
        }

        "ptouch_render_project" => {
            let (toml, high_res, live) = if let Some(path_str) =
                args.get("project_path").and_then(Value::as_str)
            {
                let text = std::fs::read_to_string(path_str)
                    .map_err(|e| format!("Failed to read '{path_str}': {e}"))?;
                (text, false, None)
            } else {
                let live = live_gui_status().ok_or_else(|| {
                    "No project_path provided and ptouch-gui is not currently running".to_string()
                })?;
                let toml = live
                    .get("project_toml")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let hr = live
                    .get("high_res_180x360")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                (toml, hr, Some(live))
            };

            let project = parse_studio_project(&toml)?;
            let single_px = printable_height(
                project.document.tape_width_mm,
                project.document.dpi,
                live.as_ref(),
            )?;
            let (summaries, png_opt) =
                render_project_contact_sheet(&project, single_px, high_res, true)?;

            let mut saved_png: Option<String> = None;
            if let Some(png) = &png_opt {
                let out_path =
                    save_new(args.get("output_png").and_then(Value::as_str), "png", png)?;
                saved_png = Some(out_path.display().to_string());
            }

            let mut content = vec![json!({
                "type": "text",
                "text": serde_json::to_string_pretty(&json!({
                    "preview_png_path": saved_png,
                    "tape_width_mm": project.document.tape_width_mm,
                    "dpi": project.document.dpi,
                    "tracks": summaries,
                })).unwrap_or_default()
            })];
            if let Some(png) = png_opt {
                let b64 = base64::engine::general_purpose::STANDARD.encode(png);
                content.push(json!({
                    "type": "image",
                    "data": b64,
                    "mimeType": "image/png"
                }));
            }
            Ok(json!({ "content": content }))
        }

        "ptouch_open_in_gui" => {
            let cut_mode = args
                .get("cut_mode")
                .and_then(Value::as_str)
                .map(String::from);
            let margin = args.get("margin").and_then(Value::as_str).map(String::from);
            let copies = args
                .get("copies")
                .and_then(Value::as_u64)
                .map(|c| c.clamp(1, 100) as u16);
            let append = args.get("append").and_then(Value::as_bool).unwrap_or(true);
            let options = PreviewOptions {
                cut_mode,
                margin,
                copies,
                open_print_preview: args
                    .get("open_print_preview")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                ..Default::default()
            };
            let path = args
                .get("project_path")
                .and_then(Value::as_str)
                .map(Path::new);
            let toml = path
                .map(|p| {
                    std::fs::read_to_string(p)
                        .map_err(|e| format!("Failed to read {}: {e}", p.display()))
                })
                .transpose()?;
            let (_, message) = open_editor(path, toml, append, options, true)?;

            Ok(json!({
                "content": [{
                    "type": "text",
                    "text": serde_json::to_string_pretty(&json!({ "ok": true, "message": message })).unwrap_or_default()
                }]
            }))
        }

        other => Err(format!("Unknown tool '{other}'")),
    }
}

fn handle_jsonrpc(req: Value) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    // Notifications (no id) must not receive a response.
    if id.is_none() || method.starts_with("notifications/") {
        return None;
    }

    let result = match method {
        "initialize" => {
            let client_ver = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .filter(|v| {
                    matches!(
                        *v,
                        "2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25"
                    )
                })
                .unwrap_or("2025-11-25");
            Ok(json!({
                "protocolVersion": client_ver,
                "capabilities": {
                    "tools": { "listChanged": false }
                },
                "serverInfo": {
                    "name": SERVER_NAME,
                    "version": SERVER_VERSION
                },
                "instructions": "Brother P-Touch Studio MCP server. Call ptouch_get_status first to check loaded tape width and printer settings, ptouch_list_icons to pick crisp monochrome SVG icons (including toolbox/workshop tools), and ptouch_compose_labels to build a multi-label batch, inspect the returned contact-sheet PNG, and push it live into ptouch-gui for human review and printing."
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match handle_tool_call(name, args) {
                Ok(res) => Ok(res),
                Err(msg) => Ok(json!({
                    "isError": true,
                    "content": [{ "type": "text", "text": msg }]
                })),
            }
        }
        _ => Err((-32601, format!("Method not found: {method}"))),
    };

    Some(match result {
        Ok(res) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": res,
        }),
        Err((code, message)) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": code, "message": message },
        }),
    })
}

fn main() {
    match std::env::args_os()
        .nth(1)
        .as_deref()
        .and_then(|arg| arg.to_str())
    {
        Some("--version" | "-V") => {
            println!("{SERVER_NAME} {SERVER_VERSION}");
            return;
        }
        Some("--help" | "-h") => {
            println!(
                "Usage: ptouch-mcp\nStarts the local MCP server on standard input and output."
            );
            return;
        }
        _ => {}
    }
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<Value>(trimmed) {
            Ok(req) => handle_jsonrpc(req),
            Err(err) => Some(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": format!("Parse error: {err}") }
            })),
        };
        if let Some(resp) = resp
            && let Ok(encoded) = serde_json::to_string(&resp)
        {
            let _ = writeln!(stdout, "{encoded}");
            let _ = stdout.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negotiate_protocol_without_echoing_unknown_versions() {
        let init = handle_jsonrpc(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"unknown"}})).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-11-25");
        assert!(
            handle_jsonrpc(json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none()
        );
    }

    #[test]
    fn mcp_handshake_lists_all_tools_and_searches_toolbox_icons() {
        let init = handle_jsonrpc(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2024-11-05" }
        }))
        .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "ptouch-mcp");

        let list = handle_jsonrpc(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list"
        }))
        .unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 7);

        let icons = handle_jsonrpc(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "ptouch_list_icons",
                "arguments": { "category": "tools" }
            }
        }))
        .unwrap();
        let txt = icons["result"]["content"][0]["text"].as_str().unwrap();
        assert!(txt.contains("tool_wrench"));
        assert!(txt.contains("tool_screwdriver"));
        assert!(txt.contains("tool_socket"));
        assert!(txt.contains("tool_soldering_iron"));
    }
}
