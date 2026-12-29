// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Local Unix-socket IPC bridge allowing `ptouch-mcp` (and local AI agents) to
//! inspect live printer/canvas state and push multi-label batches directly into
//! a running `ptouch-gui` window with Undo support.
//!
//! Enabled for one window by the user. This protocol cannot submit print jobs.

use ptouch_render::studio_ipc::{IpcRequest, PreviewOptions};
#[cfg(unix)]
use std::path::PathBuf;
use std::sync::{Arc, RwLock, mpsc};

use serde::{Deserialize, Serialize};

use ptouch_core::protocol::{CutMode, PrintQuality};

use crate::print_preview::MarginPreset;
use crate::state::AppState;
use crate::tracks::{LabelTrack, parse_project_toml, serialize_project_toml};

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
    pub printer_status: Option<String>,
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
    pub expires: std::time::Instant,
    pub reply_tx: mpsc::Sender<IpcResponse>,
}

/// Handle holding the live IPC receiver, a thread-safe status cache, and
/// cleaning up the socket file on drop.
pub struct IpcBridge {
    pub rx: mpsc::Receiver<PendingIpc>,
    cached_status: Arc<RwLock<Option<GuiStatusSnapshot>>>,
    last_fingerprint: Option<StatusFingerprint>,
    #[cfg(unix)]
    sock_path: PathBuf,
    #[cfg(unix)]
    stopped: Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(unix)]
impl Drop for IpcBridge {
    fn drop(&mut self) {
        self.stopped
            .store(true, std::sync::atomic::Ordering::Release);
        let _ = std::os::unix::net::UnixStream::connect(&self.sock_path);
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
        media_type: state
            .preview_status
            .as_ref()
            .map(|s| format!("0x{:02X}", s.media_type)),
        printer_status: state.printer_status.clone(),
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

        use std::os::unix::fs::{DirBuilderExt, FileTypeExt};
        use std::sync::atomic::{AtomicBool, Ordering};
        let path = ptouch_render::studio_ipc::socket_path()?;
        let parent = path.parent()?;
        if !parent.exists() {
            std::fs::DirBuilder::new().mode(0o700).create(parent).ok()?;
        }
        if let Ok(metadata) = std::fs::symlink_metadata(&path) {
            if !metadata.file_type().is_socket() {
                return None;
            }
            match std::os::unix::net::UnixStream::connect(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
                    std::fs::remove_file(&path).ok()?
                }
                _ => return None,
            }
        }
        let listener = match UnixListener::bind(&path) {
            Ok(l) => l,
            Err(err) => {
                log::warn!("Cannot bind IPC socket {}: {err}", path.display());
                return None;
            }
        };
        if std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).is_err() {
            let _ = std::fs::remove_file(&path);
            return None;
        }
        let stopped = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&stopped);
        let (tx, rx) = mpsc::sync_channel::<PendingIpc>(8);
        let cached_status: Arc<RwLock<Option<GuiStatusSnapshot>>> = Arc::new(RwLock::new(None));
        let bg_cache = Arc::clone(&cached_status);

        std::thread::Builder::new()
            .name("ptouch-gui-ipc".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::Acquire) { break; }
                    let Ok(stream) = stream else {
                        continue;
                    };
                    // Handle each client on its own short-lived thread so one slow or
                    // stalled caller can never block the accept loop (which previously
                    // made the socket look "dead" to agents).
                    if Arc::strong_count(&bg_cache) >= 10 {
                        continue;
                    }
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
                                use std::io::Read;
                                let mut reader = BufReader::new(&stream).take(64 * 1024 * 1024);
                                reader.read_line(&mut line).is_ok() && line.ends_with('\n')
                            };
                            if !read_ok || line.trim().is_empty() {
                                return;
                            }
                            let resp = match serde_json::from_str::<IpcRequest>(line.trim()) {
                                Ok(request) => {
                                    let is_status = matches!(request, IpcRequest::GetStatus);
                                    let (reply_tx, reply_rx) = mpsc::channel();
                                    let expires = std::time::Instant::now() + Duration::from_secs(5);
                                    if tx.try_send(PendingIpc { request, reply_tx, expires }).is_err() {
                                        return;
                                    }
                                    ctx.request_repaint();
                                    // Short wait for the UI thread. GNOME/Wayland throttles frame
                                    // callbacks for occluded or minimized windows, so never block
                                    // callers on a repaint that may be delayed.
                                    match reply_rx.recv_timeout(if is_status {Duration::from_millis(1500)} else {Duration::from_secs(6)}) {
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
                                        Err(_) => IpcResponse::Error {
                                            error: "No confirmation from the editor. Bring its window forward and check the labels before retrying.".into(),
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
            }).ok()?;

        log::info!("Live IPC bridge listening on {}", path.display());
        Some(Self {
            rx,
            cached_status,
            last_fingerprint: None,
            sock_path: path,
            stopped,
        })
    }

    #[cfg(not(unix))]
    pub fn start(_ctx: egui::Context) -> Option<Self> {
        None
    }
}

/// A single recoverable import, valid until the next edit or save.
/// Appending keeps the existing tracks in place, including their individual histories.
pub struct ImportUndo {
    revision: u64,
    generation: u64,
    active: usize,
    count: usize,
    previous: Option<PreviousProject>,
}
struct PreviousProject {
    tracks: Vec<LabelTrack>,
    document: ptouch_render::document::LabelDocument,
    session: crate::document_session::DocumentSession,
    baseline: Vec<crate::tracks::LoadedTrack>,
}

pub fn can_undo_import(state: &AppState) -> bool {
    state.mcp_import.as_ref().is_some_and(|u| {
        u.revision == state.edit_revision && u.generation == state.document_session.generation()
    })
}

pub fn undo_import(state: &mut AppState) {
    if !can_undo_import(state) {
        return;
    }
    let Some(undo) = state.mcp_import.take() else {
        return;
    };
    if let Some(prev) = undo.previous {
        state.restore_document(prev.document);
        state.document_session = prev.session;
        state.tracks = prev.tracks;
        state.saved_tracks = prev.baseline;
    } else {
        state.tracks.truncate(undo.count);
    }
    state.next_track_id = state
        .next_track_id
        .max(state.tracks.iter().map(|t| t.id).max().unwrap_or_default() + 1);
    state.select_after_structure_change(undo.active);
    state.print_preview.reset();
    state.mark_all_tracks_dirty();
    state.mark_dirty();
    state.status_message = "MCP import undone".into();
}

fn import_project(state: &mut AppState, toml: &str, append: bool) -> Result<(), String> {
    let loaded = parse_project_toml(toml)?;
    if state.pending_file_action.is_some() || state.operation_in_progress {
        return Err("Finish the current file or print operation first.".into());
    }
    state.sync_active_track_out();
    let blank = state.tracks.len() == 1
        && state.elements.is_empty()
        && state.document_session.current_path().is_none()
        && state.manual_width_mm.is_none()
        && state.tracks[0].name == "Label 1";
    let append = append && !blank;
    if !append && !blank && state.file_modified() {
        return Err("Save your edits in the editor first, or append the new labels.".into());
    }
    if append && loaded.document.tape_width_mm != state.tape_width_mm {
        return Err(format!(
            "These labels use {} mm tape. The open project uses {} mm.",
            loaded.document.tape_width_mm, state.tape_width_mm
        ));
    }
    let count = loaded.tracks.len();
    let active = state.active_track;
    let old_count = state.tracks.len();
    let mut previous = None;
    state.tracks[active].history = std::mem::take(&mut state.history);
    if append {
        let first_id = state.next_track_id;
        state.tracks.extend(
            loaded
                .tracks
                .into_iter()
                .enumerate()
                .map(|(i, t)| LabelTrack::from_loaded(first_id + i as u64, t)),
        );
        state.next_track_id += count as u64;
        state.document_version = state.document_version.max(loaded.document.version);
        state.select_after_structure_change(old_count);
        state.print_preview.reset();
        state.print_preview.scope = crate::print_preview::PrintScope::Generated;
        state.print_preview.generated = Some(first_id..state.next_track_id);
    } else {
        let document = state.document();
        if let Err(error) = crate::panels::toolbar::apply_layout(state, loaded.document) {
            state.history = std::mem::take(&mut state.tracks[active].history);
            return Err(error);
        }
        previous = Some(PreviousProject {
            document,
            session: state.document_session.clone(),
            tracks: std::mem::take(&mut state.tracks),
            baseline: std::mem::take(&mut state.saved_tracks),
        });
        state.load_tracks(loaded.tracks, loaded.active_track);
        state.select_after_structure_change(state.active_track);
        // A live import must never keep the path of the previously opened file.
        let mut empty = state.document();
        empty.elements.clear();
        state.document_session.reset(&empty);
        state.print_preview.reset();
    }
    state.file_baseline_pending = false;
    state.zoom_fit = true;
    state.mark_all_tracks_dirty();
    state.mark_dirty();
    state.mcp_import = Some(Box::new(ImportUndo {
        revision: state.edit_revision,
        generation: state.document_session.generation(),
        active,
        count: old_count,
        previous,
    }));
    let noun = if count == 1 { "label" } else { "labels" };
    state.status_message = format!("Imported {count} {noun}. File > Undo MCP import to restore.");
    Ok(())
}

pub fn apply_options(state: &mut AppState, options: PreviewOptions) {
    if let Err(error) = update(state, None, false, options) {
        state.status_message = error;
    }
}

fn update(
    state: &mut AppState,
    toml: Option<String>,
    append: bool,
    options: PreviewOptions,
) -> Result<(), String> {
    let cut = match options.cut_mode.as_deref() {
        None => None,
        Some("half_cut_strip" | "half_cut_coil" | "half_cut" | "coil") => {
            Some(CutMode::HalfCutCoil)
        }
        Some("full_cut_each" | "full_cut" | "each") => Some(CutMode::FullCutEach),
        Some("continuous_strip" | "continuous" | "strip") if !state.printer_target.is_network() => {
            Some(CutMode::ContinuousStrip)
        }
        Some("no_cut" | "none") => Some(CutMode::NoCut),
        Some(other) => return Err(format!("Unsupported cut mode '{other}'")),
    };
    let margin = match options.margin.as_deref() {
        None => None,
        Some("tight" | "2mm" | "2.0mm") => Some(MarginPreset::Tight),
        Some("standard" | "default" | "3.4mm") => Some(MarginPreset::Standard),
        Some("wide" | "5.1mm") => Some(MarginPreset::Wide),
        Some(other) => return Err(format!("Unknown margin '{other}'")),
    };
    if let Some(text) = toml {
        import_project(state, &text, append)?;
    } else if options.open_print_preview && !state.print_preview.open {
        state.print_preview.open_current();
    }
    if let Some(mode) = cut {
        state.print_preview.cut_mode = mode;
        if state.printer_target.is_usb() {
            state.auto_cut = mode != CutMode::NoCut;
        }
    }
    if let Some(m) = margin {
        state.print_preview.margin = m;
    }
    if let Some(n) = options.copies {
        state.print_preview.copies = n.clamp(1, 100);
    }
    if let Some(high) = options.high_res_180x360
        && state.can_use_quality_modes()
        && state.target_dpi() == 180
    {
        let old = state.preview_render_dpi();
        state.print_quality = if high {
            PrintQuality::HighRes
        } else {
            PrintQuality::Standard
        };
        state.rescale_zoom_for_dpi(old, state.preview_render_dpi());
        state.mark_all_tracks_dirty();
    }
    state.print_preview.open |= options.open_print_preview;
    state.print_preview.needs_refresh = true;
    Ok(())
}

pub fn handle_request(state: &mut AppState, request: IpcRequest) -> IpcResponse {
    match request {
        IpcRequest::GetStatus => IpcResponse::Ok {
            message: "OK".into(),
            data: serde_json::to_value(build_status_snapshot(state)).ok(),
        },
        IpcRequest::Update {
            toml,
            append,
            options,
        } => {
            let importing = toml.is_some();
            match update(state, toml, append, options) {
                Ok(()) => IpcResponse::Ok {
                    message: if importing {
                        state.status_message.clone()
                    } else {
                        "Editor ready".into()
                    },
                    data: Some(
                        serde_json::json!({"track_count":state.tracks.len(),"active_track":state.active_track,"print_preview_open":state.print_preview.open}),
                    ),
                },
                Err(error) => IpcResponse::Error { error },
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> String {
        let mut state = AppState::default();
        state.add_text();
        state.sync_active_track_out();
        serialize_project_toml(&state.document(), &state.tracks, 0).unwrap()
    }

    #[test]
    fn append_previews_only_new_tracks_and_can_be_reverted() {
        let mut state = AppState::default();
        state.add_text();
        let original = state.document();
        let options = PreviewOptions {
            open_print_preview: true,
            copies: Some(2),
            ..Default::default()
        };
        update(&mut state, Some(sample()), true, options).unwrap();
        assert_eq!(state.tracks.len(), 2);
        assert_eq!(state.active_track, 1);
        assert_eq!(
            state.print_preview.scope,
            crate::print_preview::PrintScope::Generated
        );
        assert!(state.print_preview.open && can_undo_import(&state));
        undo_import(&mut state);
        assert_eq!(state.tracks.len(), 1);
        assert_eq!(state.active_track, 0);
        assert_eq!(
            state.document().to_toml_string().unwrap(),
            original.to_toml_string().unwrap()
        );
    }

    #[test]
    fn replace_keeps_unsaved_edits_and_never_reuses_the_old_path() {
        let mut state = AppState::default();
        state.add_text();
        let options = PreviewOptions {
            copies: Some(7),
            ..Default::default()
        };
        assert!(update(&mut state, Some(sample()), false, options).is_err());
        assert_eq!(state.print_preview.copies, 1);
        let old = std::path::Path::new("original.ptl");
        state.document_session.opened(old.into(), &state.document());
        state.save_track_baseline();
        import_project(&mut state, &sample(), false).unwrap();
        assert!(state.document_session.current_path().is_none());
        assert!(state.file_modified());
        undo_import(&mut state);
        assert_eq!(state.document_session.current_path(), Some(old));
        assert!(!state.file_modified());
    }

    #[test]
    fn preview_does_not_reload_the_document_or_reset_undo() {
        let mut state = AppState::default();
        state.add_text();
        let revision = state.edit_revision;
        let options = PreviewOptions {
            open_print_preview: true,
            cut_mode: Some("no_cut".into()),
            ..Default::default()
        };
        update(&mut state, None, false, options).unwrap();
        assert!(state.print_preview.open && !state.auto_cut);
        assert_eq!(state.edit_revision, revision);
        let options = PreviewOptions {
            cut_mode: Some("full_cut_each".into()),
            ..Default::default()
        };
        update(&mut state, None, false, options).unwrap();
        assert!(state.auto_cut);
        assert!(!state.operation_in_progress);
    }
}
