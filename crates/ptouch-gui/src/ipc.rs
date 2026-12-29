// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Local Unix-socket IPC bridge allowing `ptouch-mcp` (and local AI agents) to
//! inspect live printer/canvas state and push multi-label batches directly into
//! a running `ptouch-gui` window with Undo support.
//!
//! Security & safety:
//! - Listens strictly on a local per-user Unix domain socket (`0600` perms,
//!   `$XDG_RUNTIME_DIR/ptouch-gui.sock` or `/tmp/ptouch-gui-$UID.sock`).
//! - Never exposes any auto-print command: humans always review and click Print.

#[cfg(unix)]
use std::path::PathBuf;
use std::sync::{Arc, RwLock, mpsc};

use serde::{Deserialize, Serialize};

use ptouch_core::protocol::{CutMode, PrintQuality};

use crate::print_preview::MarginPreset;
use crate::state::AppState;
use crate::tracks::{LabelTrack, parse_project_toml, serialize_project_toml};

/// Requests sent by `ptouch-mcp` to a running `ptouch-gui` instance.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcRequest {
    GetStatus,
    LoadProject {
        toml: String,
        #[serde(default)]
        append: bool,
        #[serde(default)]
        open_print_preview: bool,
    },
    SetPrintSettings {
        #[serde(default)]
        cut_mode: Option<String>,
        #[serde(default)]
        margin: Option<String>,
        #[serde(default)]
        copies: Option<u16>,
        #[serde(default)]
        high_res_180x360: Option<bool>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackSummary {
    pub index: usize,
    pub name: String,
    pub element_count: usize,
    pub manual_width_mm: Option<f64>,
    pub display_width_mm: f32,
    pub custom_margins: bool,
    pub margin_left_mm: f64,
    pub margin_right_mm: f64,
    pub joined_with_next: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuiStatusSnapshot {
    pub gui_running: bool,
    pub printer_connected: bool,
    pub printer_model: Option<String>,
    pub media_width_mm: u8,
    pub media_type: Option<String>,
    pub tape_width_px: u32,
    pub dpi: u16,
    pub high_res_180x360: bool,
    pub quality_modes: bool,
    pub cut_mode: String,
    pub margin_preset: String,
    pub copies: u16,
    pub font_name: String,
    pub calibration_enabled: bool,
    pub calibration_name: String,
    pub calibration_offset_mm: f64,
    pub active_track: usize,
    pub tracks: Vec<TrackSummary>,
    pub project_toml: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum IpcResponse {
    Ok {
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        data: Option<serde_json::Value>,
    },
    Error {
        error: String,
    },
}

pub struct PendingIpc {
    pub request: IpcRequest,
    pub reply_tx: mpsc::Sender<IpcResponse>,
}

/// Per-user Unix domain socket path for live `ptouch-gui` IPC.
#[cfg(unix)]
pub fn socket_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir).join("ptouch-gui.sock");
    }
    let uid = {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata("/proc/self")
            .map(|m| m.uid())
            .unwrap_or(0)
    };
    std::env::temp_dir().join(format!("ptouch-gui-{uid}.sock"))
}

/// Handle holding the live IPC receiver, a thread-safe status cache, and
/// cleaning up the socket file on drop.
pub struct IpcBridge {
    pub rx: mpsc::Receiver<PendingIpc>,
    cached_status: Arc<RwLock<Option<GuiStatusSnapshot>>>,
    last_fingerprint: Option<StatusFingerprint>,
    #[cfg(unix)]
    sock_path: PathBuf,
}

#[cfg(unix)]
impl Drop for IpcBridge {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.sock_path);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StatusFingerprint {
    edit_revision: u64,
    active_track: usize,
    track_count: usize,
    printer_connected: bool,
    tape_width_mm: u8,
    tape_width_px: u32,
    dpi: u16,
    high_res: bool,
    cut_mode: &'static str,
    margin: &'static str,
    copies: u16,
    calibration_enabled: bool,
}

impl StatusFingerprint {
    fn of(state: &AppState) -> Self {
        Self {
            edit_revision: state.edit_revision,
            active_track: state.active_track,
            track_count: state.tracks.len(),
            printer_connected: state.printer_connected,
            tape_width_mm: state.tape_width_mm,
            tape_width_px: state.tape_width_px,
            dpi: state.target_dpi(),
            high_res: state.is_high_res_180x360(),
            cut_mode: cut_mode_key(state.print_preview.cut_mode),
            margin: margin_key(state.print_preview.margin),
            copies: state.print_preview.copies,
            calibration_enabled: state.calibration_enabled,
        }
    }
}

/// Build a status snapshot from live [`AppState`].
pub fn build_status_snapshot(state: &mut AppState) -> GuiStatusSnapshot {
    state.sync_active_track_out();
    let dpi = state.target_dpi();
    let tracks: Vec<TrackSummary> = state
        .tracks
        .iter()
        .enumerate()
        .map(|(i, t)| TrackSummary {
            index: i,
            name: t.name.clone(),
            element_count: t.elements.len(),
            manual_width_mm: t.manual_width_mm,
            display_width_mm: t.display_width_mm(dpi),
            custom_margins: t.custom_margins,
            margin_left_mm: t.margin_left_mm,
            margin_right_mm: t.margin_right_mm,
            joined_with_next: t.joined_with_next,
        })
        .collect();
    let project_toml = serialize_project_toml(&state.document(), &state.tracks, state.active_track)
        .unwrap_or_default();
    GuiStatusSnapshot {
        gui_running: true,
        printer_connected: state.printer_connected,
        printer_model: state.printer_model.clone(),
        media_width_mm: state.tape_width_mm,
        media_type: state.printer_status.clone(),
        tape_width_px: state.tape_width_px,
        dpi,
        high_res_180x360: state.is_high_res_180x360(),
        quality_modes: state.printer_quality_modes,
        cut_mode: cut_mode_key(state.print_preview.cut_mode).into(),
        margin_preset: margin_key(state.print_preview.margin).into(),
        copies: state.print_preview.copies,
        font_name: state.font_name.clone(),
        calibration_enabled: state.calibration_enabled,
        calibration_name: state.calibration.name.clone(),
        calibration_offset_mm: state.calibration.offset_mm,
        active_track: state.active_track,
        tracks,
        project_toml,
    }
}

impl IpcBridge {
    /// Publish a fresh status snapshot when relevant state changed so the IPC
    /// thread can answer `GetStatus` even while the window is occluded.
    pub fn publish_status_if_changed(&mut self, state: &mut AppState) {
        let fp = StatusFingerprint::of(state);
        if self.last_fingerprint.as_ref() == Some(&fp) {
            return;
        }
        let snap = build_status_snapshot(state);
        if let Ok(mut guard) = self.cached_status.write() {
            *guard = Some(snap);
        }
        self.last_fingerprint = Some(fp);
    }

    /// Force-refresh the cached snapshot (e.g. right after applying a request).
    pub fn publish_status_now(&mut self, state: &mut AppState) {
        self.last_fingerprint = None;
        self.publish_status_if_changed(state);
    }

    #[cfg(unix)]
    pub fn start(ctx: egui::Context) -> Option<Self> {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::net::UnixListener;
        use std::time::Duration;

        let path = socket_path();
        if path.exists() {
            // If another live ptouch-gui is actively listening, don't steal its socket.
            if std::os::unix::net::UnixStream::connect(&path).is_ok() {
                log::info!(
                    "IPC socket {} already active; skipping bind",
                    path.display()
                );
                return None;
            }
            let _ = std::fs::remove_file(&path);
        }
        let listener = match UnixListener::bind(&path) {
            Ok(l) => l,
            Err(err) => {
                log::warn!("Cannot bind IPC socket {}: {err}", path.display());
                return None;
            }
        };
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        let (tx, rx) = mpsc::channel::<PendingIpc>();
        let cached_status: Arc<RwLock<Option<GuiStatusSnapshot>>> = Arc::new(RwLock::new(None));
        let bg_cache = Arc::clone(&cached_status);

        let _ = std::thread::Builder::new()
            .name("ptouch-gui-ipc".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else {
                        continue;
                    };
                    // Handle each client on its own short-lived thread so one slow or
                    // stalled caller can never block the accept loop (which previously
                    // made the socket look "dead" to agents).
                    let tx = tx.clone();
                    let ctx = ctx.clone();
                    let bg_cache = Arc::clone(&bg_cache);
                    let _ = std::thread::Builder::new()
                        .name("ptouch-gui-ipc-conn".into())
                        .spawn(move || {
                            let mut stream = stream;
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                            let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                            let mut line = String::new();
                            let read_ok = {
                                let mut reader = BufReader::new(&stream);
                                reader.read_line(&mut line).is_ok()
                            };
                            if !read_ok || line.trim().is_empty() {
                                return;
                            }
                            let resp = match serde_json::from_str::<IpcRequest>(line.trim()) {
                                Ok(request) => {
                                    let is_status = matches!(request, IpcRequest::GetStatus);
                                    let queued_msg = match &request {
                                        IpcRequest::LoadProject { toml, append, .. } => {
                                            if let Err(err) = parse_project_toml(toml) {
                                                let resp = IpcResponse::Error {
                                                    error: format!("Invalid project TOML: {err}"),
                                                };
                                                if let Ok(mut enc) = serde_json::to_string(&resp) {
                                                    enc.push('\n');
                                                    let _ = stream.write_all(enc.as_bytes());
                                                }
                                                return;
                                            }
                                            Some(if *append {
                                                "Queued labels to append in ptouch-gui"
                                            } else {
                                                "Queued labels for ptouch-gui"
                                            })
                                        }
                                        IpcRequest::SetPrintSettings { .. } => {
                                            Some("Queued print settings update for ptouch-gui")
                                        }
                                        IpcRequest::GetStatus => None,
                                    };
                                    let (reply_tx, reply_rx) = mpsc::channel();
                                    if tx.send(PendingIpc { request, reply_tx }).is_err() {
                                        return;
                                    }
                                    ctx.request_repaint();
                                    // Short wait for the UI thread. GNOME/Wayland throttles frame
                                    // callbacks for occluded or minimized windows, so never block
                                    // callers on a repaint that may be delayed.
                                    match reply_rx.recv_timeout(Duration::from_millis(1500)) {
                                        Ok(r) => r,
                                        Err(_) if is_status => {
                                            match bg_cache.read().ok().and_then(|g| g.clone()) {
                                                Some(snap) => IpcResponse::Ok {
                                                    message: "OK (cached; window not repainting)"
                                                        .into(),
                                                    data: serde_json::to_value(snap).ok(),
                                                },
                                                None => IpcResponse::Error {
                                                    error: "ptouch-gui is still starting up".into(),
                                                },
                                            }
                                        }
                                        Err(_) => IpcResponse::Ok {
                                            message: format!(
                                                "{} (will apply as soon as the window repaints)",
                                                queued_msg.unwrap_or("Queued request")
                                            ),
                                            data: Some(serde_json::json!({
                                                "queued_for_repaint": true,
                                            })),
                                        },
                                    }
                                }
                                Err(err) => IpcResponse::Error {
                                    error: format!("Invalid IPC JSON request: {err}"),
                                },
                            };
                            if let Ok(mut encoded) = serde_json::to_string(&resp) {
                                encoded.push('\n');
                                let _ = stream.write_all(encoded.as_bytes());
                                let _ = stream.flush();
                            }
                        });
                }
            });

        log::info!("Live IPC bridge listening on {}", path.display());
        Some(Self {
            rx,
            cached_status,
            last_fingerprint: None,
            sock_path: path,
        })
    }

    #[cfg(not(unix))]
    pub fn start(_ctx: egui::Context) -> Option<Self> {
        None
    }
}

/// Apply one incoming IPC request directly to live [`AppState`].
pub fn handle_request(state: &mut AppState, request: IpcRequest) -> IpcResponse {
    match request {
        IpcRequest::GetStatus => {
            let snap = build_status_snapshot(state);
            IpcResponse::Ok {
                message: "OK".into(),
                data: serde_json::to_value(snap).ok(),
            }
        }
        IpcRequest::LoadProject {
            toml,
            append,
            open_print_preview,
        } => {
            let loaded = match parse_project_toml(&toml) {
                Ok(p) => p,
                Err(err) => {
                    return IpcResponse::Error {
                        error: format!("Failed to parse project TOML: {err}"),
                    };
                }
            };
            state.sync_active_track_out();
            state
                .history
                .observe(state.document(), state.selected_element, false, false, 0.0);
            let mut next_id = state.next_track_id;

            let new_tracks: Vec<LabelTrack> = loaded
                .tracks
                .into_iter()
                .map(|lt| {
                    let mut tr = LabelTrack::new(next_id, lt.name);
                    next_id += 1;
                    tr.manual_width_mm = lt.manual_width_mm;
                    tr.custom_margins = lt.custom_margins;
                    tr.equal_margins = lt.equal_margins;
                    tr.margin_left_mm = lt.margin_left_mm;
                    tr.margin_right_mm = lt.margin_right_mm;
                    tr.joined_with_next = lt.joined_with_next;
                    tr.flip_h = lt.flip_h;
                    tr.flip_v = lt.flip_v;
                    tr.elements = lt.elements;
                    tr.needs_rerender = true;
                    tr
                })
                .collect();

            let added_count = new_tracks.len();
            state.next_track_id = next_id;
            state.document_version = state.document_version.max(loaded.document.version);
            if let Some(active) = state.tracks.get_mut(state.active_track) {
                active.history = std::mem::take(&mut state.history);
            }
            if append && !state.tracks.is_empty() {
                let first_added = state.tracks.len();
                state.tracks.extend(new_tracks);
                state.active_track = first_added;
            } else {
                // Only update tape width / DPI when not bound to a live connected printer.
                if !state.printer_connected {
                    state.tape_width_mm = loaded.document.tape_width_mm;
                    state.design_dpi = loaded.document.dpi;
                    state.update_tape_pixels();
                }
                if !loaded.document.font_name.is_empty() {
                    state.font_name = loaded.document.font_name;
                }
                state.removed_track = None;
                state.tracks = new_tracks;
                state.active_track = loaded
                    .active_track
                    .min(state.tracks.len().saturating_sub(1));
            }
            state.select_after_structure_change(state.active_track);
            state.mark_all_tracks_dirty();
            state.print_preview.csv_batch = None;
            state.print_preview.needs_refresh = true;
            if open_print_preview {
                state.print_preview.open = true;
            }
            state.zoom_fit = true;
            state.mark_dirty();
            state.status_message = if append {
                format!("AI added {added_count} label(s) to workspace")
            } else {
                format!("AI loaded {added_count} label(s) into workspace")
            };
            IpcResponse::Ok {
                message: state.status_message.clone(),
                data: Some(serde_json::json!({
                    "track_count": state.tracks.len(),
                    "active_track": state.active_track,
                    "print_preview_open": state.print_preview.open,
                })),
            }
        }
        IpcRequest::SetPrintSettings {
            cut_mode,
            margin,
            copies,
            high_res_180x360,
        } => {
            if let Some(cm) = cut_mode {
                match cm.trim().to_ascii_lowercase().as_str() {
                    "half_cut_strip" | "half_cut_coil" | "half_cut" | "coil" => {
                        state.print_preview.cut_mode = CutMode::HalfCutCoil;
                    }
                    "full_cut_each" | "full_cut" | "each" => {
                        state.print_preview.cut_mode = CutMode::FullCutEach;
                    }
                    "continuous_strip" | "continuous" | "strip" => {
                        state.print_preview.cut_mode = CutMode::ContinuousStrip;
                    }
                    "no_cut" | "none" => {
                        state.print_preview.cut_mode = CutMode::NoCut;
                    }
                    other => {
                        return IpcResponse::Error {
                            error: format!("Unknown cut_mode '{other}'"),
                        };
                    }
                }
            }
            if let Some(m) = margin {
                match m.trim().to_ascii_lowercase().as_str() {
                    "tight" | "2mm" | "2.0mm" => state.print_preview.margin = MarginPreset::Tight,
                    "standard" | "default" | "3.4mm" => {
                        state.print_preview.margin = MarginPreset::Standard
                    }
                    "wide" | "5.1mm" => state.print_preview.margin = MarginPreset::Wide,
                    other => {
                        return IpcResponse::Error {
                            error: format!("Unknown margin '{other}'"),
                        };
                    }
                }
            }
            if let Some(c) = copies {
                state.print_preview.copies = c.clamp(1, 100);
            }
            if let Some(hr) = high_res_180x360
                && state.can_use_quality_modes()
                && state.target_dpi() == 180
            {
                let old_dpi = state.preview_render_dpi();
                state.print_quality = if hr {
                    PrintQuality::HighRes
                } else {
                    PrintQuality::Standard
                };
                state.rescale_zoom_for_dpi(old_dpi, state.preview_render_dpi());
                state.mark_all_tracks_dirty();
            }
            state.print_preview.needs_refresh = true;
            IpcResponse::Ok {
                message: "Updated print preview settings".into(),
                data: None,
            }
        }
    }
}

fn cut_mode_key(mode: CutMode) -> &'static str {
    match mode {
        CutMode::HalfCutCoil => "half_cut_coil",
        CutMode::FullCutEach => "full_cut_each",
        CutMode::ContinuousStrip => "continuous_strip",
        CutMode::NoCut => "no_cut",
    }
}

fn margin_key(m: MarginPreset) -> &'static str {
    match m {
        MarginPreset::Tight => "tight",
        MarginPreset::Standard => "standard",
        MarginPreset::Wide => "wide",
    }
}
