// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Deferred file commands and confirmation for unsaved document changes.

use std::path::{Path, PathBuf};

use crate::document_session::{SaveError, SaveKind};
use crate::state::AppState;
use ptouch_render::document::{DEFAULT_DOCUMENT_VERSION, LabelDocument};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileAction {
    New,
    Open,
    ImportLbx,
    OpenPath(PathBuf),
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmChoice {
    Save,
    Discard,
    Cancel,
}

pub fn request(state: &mut AppState, action: FileAction) {
    if state.pending_file_action.is_none() && state.file_open_error.is_none() {
        state.pending_file_action = Some(action);
    }
}

pub fn save(state: &mut AppState, kind: SaveKind) -> bool {
    let selected = if state.document_session.needs_save_path(kind) {
        let mut dialog = crate::widgets::layout_file_dialog().set_file_name("label.ptl");
        if let Some(path) = state.document_session.current_path() {
            if let Some(parent) = path.parent() {
                dialog = dialog.set_directory(parent);
            }
            if let Some(name) = path.file_name() {
                dialog = dialog.set_file_name(name.to_string_lossy());
            }
        }
        dialog.save_file()
    } else {
        None
    };
    save_to(state, kind, selected.as_deref())
}

pub fn save_to(state: &mut AppState, kind: SaveKind, selected: Option<&Path>) -> bool {
    state.sync_active_track_out();
    let document = state.document();
    let is_plain_single = state.tracks.len() == 1
        && state.tracks[0].manual_width_mm.is_none()
        && !state.tracks[0].custom_margins
        && !state.tracks[0].joined_with_next
        && state.tracks[0].name == "Label 1";
    let result = if is_plain_single {
        state.document_session.save(kind, selected, &document)
    } else {
        match crate::tracks::serialize_project_toml(&document, &state.tracks, state.active_track) {
            Ok(toml_text) => state
                .document_session
                .save_with_toml(kind, selected, &document, &toml_text),
            Err(err) => {
                state.status_message = format!("Cannot save layout: {err}");
                return false;
            }
        }
    };
    match result {
        Ok(Some(path)) => {
            state.save_track_baseline();
            state.recent_files.remember(&path);
            set_file_status(state, "Saved", &path);
            true
        }
        Ok(None) => false,
        Err(SaveError::Write { path, source }) => {
            let message = format!("Cannot save {}: {source}", file_name(&path));
            state.status_tooltip = Some((message.clone(), path.display().to_string()));
            state.status_message = message;
            false
        }
        Err(error) => {
            state.status_message = error.to_string();
            false
        }
    }
}

pub fn set_file_status(state: &mut AppState, verb: &str, path: &Path) {
    let message = format!("{verb} {}", file_name(path));
    state.status_tooltip = Some((message.clone(), path.display().to_string()));
    state.status_message = message;
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

pub fn open_path(state: &mut AppState, path: &Path) -> Result<(), String> {
    if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lbx"))
    {
        return import_lbx_path(state, path);
    }
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let loaded = crate::tracks::parse_project_toml(&text)?;
    crate::panels::toolbar::apply_layout(state, loaded.document)?;
    state.load_tracks(loaded.tracks, loaded.active_track);
    state
        .document_session
        .opened(path.to_path_buf(), &state.document());
    state.save_track_baseline();
    state.file_baseline_pending = true;
    state.history = Default::default();
    state.print_preview.reset();
    state.recent_files.remember(path);
    if let Some(csv_path) = crate::print_preview::adjacent_csv(path) {
        match crate::print_preview::load_csv_batch(
            &state.document(),
            &csv_path,
            state.tape_width_px,
            state.target_dpi(),
        ) {
            Ok(batch) => {
                let count = batch.rows.len();
                state.print_preview.csv_batch = Some(batch);
                state.print_preview.open = true;
                state.print_preview.needs_refresh = false;
                state.status_message = format!("Opened {} ({count} CSV rows)", file_name(path));
                return Ok(());
            }
            Err(err) => {
                state.status_message = format!("Opened {} (CSV skipped: {err})", file_name(path));
                return Ok(());
            }
        }
    }
    set_file_status(state, "Opened", path);
    Ok(())
}

/// Import a Brother `.lbx` file as a new unsaved layout so saving never
/// overwrites the original `.lbx` archive.
pub fn import_lbx_path(state: &mut AppState, path: &Path) -> Result<(), String> {
    let mut result =
        ptouch_render::lbx::import_lbx_path(path).map_err(|error| error.to_string())?;
    let imported_font = result.document.font_name.clone();
    if !imported_font.is_empty()
        && !state.available_fonts.is_empty()
        && !state
            .available_fonts
            .iter()
            .any(|f| f.eq_ignore_ascii_case(&imported_font))
    {
        result.warnings.push(format!(
            "Font '{imported_font}' is not installed on this system; rendering will fall back to an available font"
        ));
    }
    crate::panels::toolbar::apply_layout(state, result.document)?;
    state.reset_tracks_from_single_doc();
    state.document_session.reset(&state.document());
    state.save_track_baseline();
    state.file_baseline_pending = false;
    state.history = Default::default();
    state.print_preview.reset();
    let name = file_name(path);
    if result.warnings.is_empty() {
        state.lbx_import_warnings = None;
        set_file_status(state, "Imported", path);
    } else {
        let count = result.warnings.len();
        let message = format!("Imported {name} ({count} notice(s))");
        state.status_tooltip = Some((message.clone(), path.display().to_string()));
        state.status_message = message;
        state.lbx_import_warnings = Some((name, result.warnings));
    }
    Ok(())
}

pub fn new_document(state: &mut AppState) {
    let saved_margins = (
        state.custom_margins,
        state.equal_margins,
        state.margin_left_mm,
        state.margin_right_mm,
    );
    let document = LabelDocument {
        version: DEFAULT_DOCUMENT_VERSION,
        tape_width_mm: state.tape_width_mm,
        dpi: state.design_dpi,
        font_name: state.font_name.clone(),
        font_margin: state.font_margin,
        flip_h: false,
        flip_v: false,
        elements: Vec::new(),
    };
    state.restore_document(document);
    state.reset_tracks_from_single_doc();
    state.custom_margins = saved_margins.0;
    state.equal_margins = saved_margins.1;
    state.margin_left_mm = saved_margins.2;
    state.margin_right_mm = saved_margins.3;
    if let Some(track) = state.tracks.get_mut(0) {
        track.custom_margins = saved_margins.0;
        track.equal_margins = saved_margins.1;
        track.margin_left_mm = saved_margins.2;
        track.margin_right_mm = saved_margins.3;
    }
    state.zoom_fit = true;
    state.tape_change_notice = None;
    state.file_view_generation = state.file_view_generation.wrapping_add(1);
    state.select_canvas_target(None);
    state.selection.clear();
    crate::output_tools::reset(state);
    state.print_preview.reset();
    state.document_session.reset(&state.document());
    state.save_track_baseline();
    state.file_baseline_pending = false;
    state.history = Default::default();
    state.status_tooltip = None;
    state.status_message = "New label".into();
}

/// Complete the baseline after the first render resolves automatic geometry.
pub fn finish_open(state: &mut AppState) {
    if state.file_baseline_pending {
        state.file_baseline_pending = false;
        if let Some(path) = state.document_session.current_path().map(Path::to_path_buf) {
            state.document_session.opened(path, &state.document());
            state.save_track_baseline();
        }
    }
}

pub fn apply_choice(state: &mut AppState, choice: ConfirmChoice) -> Option<FileAction> {
    match choice {
        ConfirmChoice::Cancel => {
            state.pending_file_action = None;
            None
        }
        ConfirmChoice::Discard => state.pending_file_action.take(),
        ConfirmChoice::Save => {
            if save(state, SaveKind::Save) {
                state.pending_file_action.take()
            } else {
                None
            }
        }
    }
}

/// Called after the editor commits the current frame's numeric and text edits.
pub fn show_pending(ctx: &egui::Context, state: &mut AppState) {
    if let Some((path, error)) = state.file_open_error.clone() {
        let response = egui::Modal::new(egui::Id::new("file_open_error")).show(ctx, |ui| {
            ui.set_max_width(ui.available_width().min(480.0));
            ui.heading("Cannot open file");
            egui::ScrollArea::vertical()
                .max_height(160.0)
                .show(ui, |ui| {
                    ui.label(crate::recent_files::display_path(&path));
                    ui.label(&error);
                });
            ui.horizontal_wrapped(|ui| {
                if state.recent_files.paths().contains(&path)
                    && ui.button("Remove from recent files").clicked()
                {
                    state.recent_files.remove(&path);
                    state.file_open_error = None;
                }
                if ui.button("Close").clicked() {
                    state.file_open_error = None;
                }
            });
        });
        if response.should_close() {
            state.file_open_error = None;
        }
        return;
    }
    if let Some((name, warnings)) = state.lbx_import_warnings.clone() {
        let response = egui::Modal::new(egui::Id::new("lbx_import_warnings")).show(ctx, |ui| {
            ui.set_max_width(ui.available_width().min(520.0));
            ui.heading(format!("Imported {name}"));
            ui.small("Opened as a new unsaved layout. Use Save to store it as a .ptl file.");
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .max_height(200.0)
                .show(ui, |ui| {
                    for warning in &warnings {
                        ui.label(format!("• {warning}"));
                    }
                });
            ui.add_space(6.0);
            if ui.button("OK").clicked() {
                state.lbx_import_warnings = None;
            }
        });
        if response.should_close() {
            state.lbx_import_warnings = None;
        }
        return;
    }
    let Some(action) = state.pending_file_action.clone() else {
        return;
    };
    if state.canvas_drag_target.is_some() {
        return;
    }
    let action = if is_modified(ctx, state) {
        let response = egui::Modal::new(egui::Id::new("unsaved_changes")).show(ctx, |ui| {
            ui.heading("Unsaved changes");
            ui.label(match action {
                FileAction::New => "Save changes before you make a new label?",
                FileAction::Open | FileAction::ImportLbx | FileAction::OpenPath(_) => {
                    "Save changes before you open another file?"
                }
                FileAction::Close => "Save changes before you close the program?",
            });
            if state.status_message.starts_with("Cannot save") {
                ui.colored_label(ui.visuals().error_fg_color, &state.status_message);
            }
            ui.horizontal(|ui| {
                for (label, choice) in [
                    ("Save", ConfirmChoice::Save),
                    ("Discard", ConfirmChoice::Discard),
                    ("Cancel", ConfirmChoice::Cancel),
                ] {
                    if ui.button(label).clicked() {
                        return Some(choice);
                    }
                }
                None
            })
            .inner
        });
        if let Some(choice) = response.inner {
            apply_choice(state, choice)
        } else if response.should_close() {
            apply_choice(state, ConfirmChoice::Cancel)
        } else {
            None
        }
    } else {
        state.pending_file_action.take()
    };
    match action {
        Some(FileAction::New) => new_document(state),
        Some(FileAction::Open) => {
            let mut dialog = crate::widgets::open_layout_file_dialog();
            if let Some(parent) = state.document_session.current_path().and_then(Path::parent) {
                dialog = dialog.set_directory(parent);
            }
            if let Some(path) = dialog.pick_file() {
                open_or_report(state, &path);
            }
        }
        Some(FileAction::ImportLbx) => {
            let mut dialog = crate::widgets::lbx_file_dialog();
            if let Some(parent) = state.document_session.current_path().and_then(Path::parent) {
                dialog = dialog.set_directory(parent);
            }
            if let Some(path) = dialog.pick_file() {
                open_or_report(state, &path);
            }
        }
        Some(FileAction::OpenPath(path)) => open_or_report(state, &path),
        Some(FileAction::Close) => {
            state.close_approved = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        None => {}
    }
}

fn open_or_report(state: &mut AppState, path: &Path) {
    if let Err(error) = open_path(state, path) {
        let message = format!("Cannot open {}: {error}", file_name(path));
        state.status_tooltip = Some((message.clone(), path.display().to_string()));
        state.status_message = message;
        state.file_open_error = Some((path.to_path_buf(), error));
    }
}

#[cfg(test)]
pub fn window_title(state: &AppState) -> String {
    title_with_modified(state, state.file_modified())
}

fn title_with_modified(state: &AppState, is_modified: bool) -> String {
    let name = state
        .document_session
        .current_path()
        .map(file_name)
        .unwrap_or_else(|| "Untitled".into());
    let modified = if is_modified { " (unsaved)" } else { "" };
    format!("P-Touch Label Printer: {name}{modified}")
}

pub fn update_title(ctx: &egui::Context, state: &AppState) {
    let title = title_with_modified(state, is_modified(ctx, state));
    let changed = ctx.data_mut(|data| {
        let key = egui::Id::new("last_window_title");
        if data.get_temp::<String>(key).as_deref() == Some(&title) {
            false
        } else {
            data.insert_temp(key, title.clone());
            true
        }
    });
    if changed {
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
    }
}

fn is_modified(ctx: &egui::Context, state: &AppState) -> bool {
    let key = egui::Id::new("document_modified");
    let revision = (state.edit_revision, state.document_session.generation());
    let cached = ctx.data_mut(|data| data.get_temp::<(u64, u64, bool)>(key));
    if let Some((edit, saved, modified)) = cached
        && (edit, saved) == revision
    {
        return modified;
    }
    let modified = state.file_modified();
    ctx.data_mut(|data| data.insert_temp(key, (revision.0, revision.1, modified)));
    modified
}

#[cfg(test)]
mod output_range_tests {
    use super::*;
    #[test]
    fn new_clears_selection_and_the_output_range_without_inheriting_a_partial_job() {
        let mut state = AppState::default();
        state.add_text();
        state.add_text();
        state.set_selected_indices(&[0, 1], Some(1));
        state.output_range.enabled = true;
        state.output_range.start_mm = 3.0;
        state.output_range.end_mm = 9.0;
        new_document(&mut state);
        assert_eq!(state.output_range, Default::default());
        assert!(state.selected_indices().is_empty());
        assert!(state.elements.is_empty());
        assert!(!state.history.can_undo());
        assert!(!state.file_modified());
    }

    #[test]
    fn import_lbx_opens_as_unsaved_layout_and_never_sets_save_path_to_lbx() {
        // Minimal uncompressed ZIP containing a valid label.xml with one text object.
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<pt:document xmlns:pt="http://schemas.brother.info/ptouch/2007/lbx/main"
             xmlns:style="http://schemas.brother.info/ptouch/2007/lbx/style"
             xmlns:text="http://schemas.brother.info/ptouch/2007/lbx/text"
             version="1.1">
  <pt:body currentSheet="Sheet 1">
    <style:sheet name="Sheet 1">
      <style:paper width="68.0pt" height="100.0pt" orientation="landscape" autoLength="true"/>
      <style:backGround x="0pt" y="0pt" width="100pt" height="51.2pt"/>
      <pt:objects>
        <text:text>
          <pt:objectStyle x="4pt" y="4pt" width="60pt" height="30pt"/>
          <text:ptFontInfo>
            <text:logFont name="NonExistentFontXYZ"/>
          </text:ptFontInfo>
          <pt:data>Hello LBX</pt:data>
        </text:text>
      </pt:objects>
    </style:sheet>
  </pt:body>
</pt:document>"#;

        let name = b"label.xml";
        let crc = {
            // Standard IEEE CRC-32 for the uncompressed payload.
            let mut crc: u32 = 0xFFFF_FFFF;
            for &b in xml {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    let mask = (crc & 1).wrapping_neg();
                    crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
                }
            }
            !crc
        };
        let mut zip = Vec::new();
        zip.extend_from_slice(&[0x50, 0x4B, 0x03, 0x04]);
        zip.extend_from_slice(&20u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&crc.to_le_bytes());
        zip.extend_from_slice(&(xml.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(xml.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(name);
        zip.extend_from_slice(xml);
        let cd_offset = zip.len() as u32;
        let mut cd = Vec::new();
        cd.extend_from_slice(&[0x50, 0x4B, 0x01, 0x02]);
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&crc.to_le_bytes());
        cd.extend_from_slice(&(xml.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(xml.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u32.to_le_bytes());
        cd.extend_from_slice(&0u32.to_le_bytes());
        cd.extend_from_slice(name);
        let cd_size = cd.len() as u32;
        zip.extend_from_slice(&cd);
        zip.extend_from_slice(&[0x50, 0x4B, 0x05, 0x06]);
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&1u16.to_le_bytes());
        zip.extend_from_slice(&1u16.to_le_bytes());
        zip.extend_from_slice(&cd_size.to_le_bytes());
        zip.extend_from_slice(&cd_offset.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());

        let path = std::env::temp_dir().join(format!("ptouch-gui-test-{}.lbx", std::process::id()));
        std::fs::write(&path, &zip).unwrap();

        let mut state = AppState {
            available_fonts: vec!["DejaVuSans".into()],
            ..Default::default()
        };
        open_path(&mut state, &path).unwrap();
        let _ = std::fs::remove_file(&path);

        assert!(state.document_session.current_path().is_none());
        assert_eq!(state.tape_width_mm, 24);
        assert_eq!(state.elements.len(), 1);
        let (_, warnings) = state.lbx_import_warnings.as_ref().unwrap();
        assert!(warnings.iter().any(|w| w.contains("NonExistentFontXYZ")));
    }
}
