// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Multi-label track model and backward-compatible `.ptl` project persistence.
//!
//! Ordinary labels keep their existing format. Project files use the versioned TOML container.

use ptouch_render::bitmap::LabelBitmap;
use ptouch_render::document::{ContentGeometry, ElementBounds, LabelDocument, LabelElement};
pub use ptouch_render::studio_project::{
    LoadedProject, LoadedTrack, MAX_MANUAL_WIDTH_MM, MIN_MANUAL_WIDTH_MM,
};

/// Default visual placeholder width (mm) shown for an empty auto-width label.
pub const EMPTY_LABEL_DISPLAY_MM: f32 = 38.0;

/// One label row in the stacked multi-label canvas.
pub struct LabelTrack {
    /// Stable monotonic identifier for egui IDs and texture keys.
    pub id: u64,
    pub history: crate::history::DocumentHistory,
    /// User-visible label name (e.g. "Label 1").
    pub name: String,
    /// Elements belonging to this label.
    pub elements: Vec<LabelElement>,
    /// When `Some(mm)`, auto-width is disabled and the label uses this fixed width.
    pub manual_width_mm: Option<f64>,
    /// Whether custom left/right margins are enabled for this label.
    pub custom_margins: bool,
    /// When true, left and right margins stay synchronized.
    pub equal_margins: bool,
    /// Left margin in millimeters (applied when `custom_margins` is true).
    pub margin_left_mm: f64,
    /// Right margin in millimeters (applied when `custom_margins` is true).
    pub margin_right_mm: f64,
    /// When true, this track and the immediately following track are joined into
    /// a single double-height editable label that prints as Top + Bottom strips.
    pub joined_with_next: bool,
    /// Whole-label horizontal mirror for this track.
    pub flip_h: bool,
    /// Whole-label vertical mirror for this track.
    pub flip_v: bool,
    /// Cached rendered 1-bit bitmap for this track.
    pub preview_bitmap: Option<LabelBitmap>,
    /// Cached GPU texture for this track.
    pub preview_texture: Option<egui::TextureHandle>,
    /// Element bounding boxes in print pixels.
    pub preview_bounds: Vec<ElementBounds>,
    /// Oriented content bounds in print pixels.
    pub preview_content_bounds: Vec<ContentGeometry>,
    /// Diagnostics produced while rendering this track.
    pub preview_diagnostics: Vec<String>,
    /// Whether this track needs re-rendering.
    pub needs_rerender: bool,
}

impl LabelTrack {
    pub fn from_loaded(id: u64, lt: LoadedTrack) -> Self {
        let mut t = Self::new(id, lt.name);
        t.elements = lt.elements;
        t.manual_width_mm = lt.manual_width_mm;
        t.custom_margins = lt.custom_margins;
        t.equal_margins = lt.equal_margins;
        t.margin_left_mm = lt.margin_left_mm;
        t.margin_right_mm = lt.margin_right_mm;
        t.joined_with_next = lt.joined_with_next;
        t.flip_h = lt.flip_h;
        t.flip_v = lt.flip_v;
        t.needs_rerender = true;
        t
    }

    pub fn new(id: u64, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            history: Default::default(),
            elements: Vec::new(),
            manual_width_mm: None,
            custom_margins: false,
            equal_margins: true,
            margin_left_mm: 2.0,
            margin_right_mm: 2.0,
            joined_with_next: false,
            flip_h: false,
            flip_v: false,
            preview_bitmap: None,
            preview_texture: None,
            preview_bounds: Vec::new(),
            preview_content_bounds: Vec::new(),
            preview_diagnostics: Vec::new(),
            needs_rerender: true,
        }
    }

    /// Physical width of this track in millimeters, from its rendered bitmap,
    /// manual width override, or default empty width.
    pub fn display_width_mm(&self, dpi: u16) -> f32 {
        if let Some(manual) = self.manual_width_mm {
            return manual as f32;
        }
        if let Some(bm) = &self.preview_bitmap {
            return bm.width() as f32 * 25.4 / f32::from(dpi.max(1));
        }
        EMPTY_LABEL_DISPLAY_MM
    }

    /// Active left and right margins (mm), or `(0.0, 0.0)` when custom margins are off.
    pub fn effective_margins_mm(&self) -> (f64, f64) {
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

    /// True when this track has printable content (either elements or a manual canvas).
    pub fn has_printable_elements(&self) -> bool {
        !self.elements.is_empty()
    }
}

/// Serialize a multi-track project to a backward-compatible `.ptl` TOML string.
pub fn serialize_project_toml(
    base_doc: &LabelDocument,
    tracks: &[LabelTrack],
    active_track: usize,
) -> Result<String, String> {
    let loaded_tracks = project_tracks(tracks);
    ptouch_render::studio_project::serialize_studio_project(base_doc, &loaded_tracks, active_track)
}

pub fn project_tracks(tracks: &[LabelTrack]) -> Vec<LoadedTrack> {
    tracks
        .iter()
        .map(|t| LoadedTrack {
            name: t.name.clone(),
            manual_width_mm: t.manual_width_mm,
            custom_margins: t.custom_margins,
            equal_margins: t.equal_margins,
            margin_left_mm: t.margin_left_mm,
            margin_right_mm: t.margin_right_mm,
            joined_with_next: t.joined_with_next,
            flip_h: t.flip_h,
            flip_v: t.flip_v,
            elements: t.elements.clone(),
        })
        .collect()
}

impl crate::state::AppState {
    pub fn save_track_baseline(&mut self) {
        self.sync_active_track_out();
        self.saved_tracks = project_tracks(&self.tracks);
        for t in &mut self.saved_tracks {
            crate::document_session::clear_render_cache(&mut t.elements);
        }
    }
    pub fn file_modified(&self) -> bool {
        let doc = self.document();
        if self.saved_tracks.is_empty() && self.tracks.len() == 1 {
            return self.document_session.is_modified(&doc)
                || self.manual_width_mm.is_some()
                || self.tracks[0].name != "Label 1"
                || self.custom_margins;
        }
        self.document_session.header_changed(&doc)
            || self.tracks.len() != self.saved_tracks.len()
            || self
                .tracks
                .iter()
                .zip(&self.saved_tracks)
                .enumerate()
                .any(|(i, (t, base))| {
                    let (elements, h, v, width, custom, equal, left, right) =
                        if i == self.active_track {
                            (
                                &self.elements,
                                self.overall_flip_h,
                                self.overall_flip_v,
                                self.manual_width_mm,
                                self.custom_margins,
                                self.equal_margins,
                                self.margin_left_mm,
                                self.margin_right_mm,
                            )
                        } else {
                            (
                                &t.elements,
                                t.flip_h,
                                t.flip_v,
                                t.manual_width_mm,
                                t.custom_margins,
                                t.equal_margins,
                                t.margin_left_mm,
                                t.margin_right_mm,
                            )
                        };
                    t.name != base.name
                        || t.joined_with_next != base.joined_with_next
                        || width != base.manual_width_mm
                        || custom != base.custom_margins
                        || (custom
                            && (equal != base.equal_margins
                                || left != base.margin_left_mm
                                || (!equal && right != base.margin_right_mm)))
                        || h != base.flip_h
                        || v != base.flip_v
                        || elements.len() != base.elements.len()
                        || elements
                            .iter()
                            .zip(&base.elements)
                            .any(|(a, b)| !crate::document_session::same_saved_element(a, b))
                })
    }
}

/// Parse a `.ptl` TOML string into a [`LoadedProject`].
pub fn parse_project_toml(text: &str) -> Result<LoadedProject, String> {
    ptouch_render::studio_project::parse_studio_project(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ptouch_render::document::{DEFAULT_DOCUMENT_VERSION, LabelObject, ObjectContent, TextBox};

    fn sample_doc(text: &str) -> LabelDocument {
        LabelDocument {
            version: DEFAULT_DOCUMENT_VERSION,
            tape_width_mm: 24,
            dpi: 180,
            font_name: "DejaVuSans".into(),
            font_margin: 0,
            flip_h: false,
            flip_v: false,
            elements: vec![LabelElement::Object(LabelObject {
                frame: TextBox::default(),
                content_box: None,
                layout: None,
                sequence: None,
                scene: None,
                rotation: 0.0,
                flip_h: false,
                flip_v: false,
                border: None,
                content: ObjectContent::Text {
                    content: text.into(),
                    font_size: Some(24.0),
                    align: ptouch_render::text::TextAlign::Left,
                    styles: Vec::new(),
                    line_spacing: ptouch_render::text::DEFAULT_LINE_SPACING,
                    vertical: false,
                    effect: ptouch_render::text::TextEffect::default(),
                },
            })],
        }
    }

    #[test]
    fn single_auto_track_serializes_as_standard_upstream_ptl() {
        let doc = sample_doc("Hello");
        let mut track = LabelTrack::new(1, "Label 1");
        track.elements = doc.elements.clone();

        let toml = serialize_project_toml(&doc, &[track], 0).unwrap();
        assert!(
            !toml.contains("[studio]"),
            "single default track should remain pure upstream TOML"
        );
        let parsed = parse_project_toml(&toml).unwrap();
        assert_eq!(parsed.tracks.len(), 1);
        assert_eq!(parsed.tracks[0].name, "Label 1");
        assert_eq!(parsed.tracks[0].manual_width_mm, None);
    }

    #[test]
    fn multi_track_project_round_trips_with_project_envelope() {
        let doc = sample_doc("First");
        let mut t1 = LabelTrack::new(1, "Panel A");
        t1.elements = doc.elements.clone();
        t1.manual_width_mm = Some(65.0);

        let mut t2 = LabelTrack::new(2, "Panel B");
        t2.elements = sample_doc("Second").elements;
        t2.flip_h = true;

        let toml = serialize_project_toml(&doc, &[t1, t2], 1).unwrap();
        // Multi-track projects use the v0.21+ project_version envelope so a
        // single-label parser cannot accidentally drop tracks 2..N.
        assert!(toml.contains("project_version = 1"));
        assert!(LabelDocument::from_toml_str(&toml).is_err());

        let loaded = parse_project_toml(&toml).unwrap();
        assert_eq!(loaded.tracks.len(), 2);
        assert_eq!(loaded.active_track, 1);
        assert_eq!(loaded.tracks[0].name, "Panel A");
        assert_eq!(loaded.tracks[0].manual_width_mm, Some(65.0));
        assert_eq!(loaded.tracks[1].name, "Panel B");
        assert!(loaded.tracks[1].flip_h);
    }

    #[test]
    fn custom_margins_and_double_height_span_round_trip_and_split_for_printing() {
        use crate::app::PtouchApp;
        use crate::state::AppState;
        use std::sync::mpsc;

        let mut state = AppState {
            tape_width_mm: 24,
            tape_width_px: 128,
            ..Default::default()
        };
        state.add_text();
        state.custom_margins = true;
        state.equal_margins = false;
        state.margin_left_mm = 4.0;
        state.margin_right_mm = 7.0;
        state.add_track();
        state.add_text();

        // Join track 0 + track 1 into one double-height 256-px label.
        state.toggle_join_track(0);
        assert!(state.tracks[0].joined_with_next);
        assert!(state.is_track_absorbed_by_prev(1));
        assert_eq!(state.active_tape_width_px(), 256);

        // Print Preview should emit TWO strips: Top Half and Bottom Half, each 128 px tall.
        let (_tx, rx) = mpsc::channel();
        let mut app = PtouchApp::from_parts(state, rx);
        app.refresh_print_preview_items();
        assert_eq!(app.state.print_preview.editor_items.len(), 2);
        assert!(
            app.state.print_preview.editor_items[0]
                .summary
                .contains("Top Half")
        );
        assert!(
            app.state.print_preview.editor_items[1]
                .summary
                .contains("Bottom Half")
        );
        let top = &app.state.print_preview.editor_items[0].bitmap;
        let bottom = &app.state.print_preview.editor_items[1].bitmap;
        assert_eq!(top.height(), 128);
        assert_eq!(bottom.height(), 128);
        assert_eq!(top.width(), bottom.width());

        // Round-trip through .ptl TOML preserves custom margins + joined flag.
        app.state.sync_active_track_out();
        let toml = serialize_project_toml(&app.state.document(), &app.state.tracks, 0).unwrap();
        let loaded = parse_project_toml(&toml).unwrap();
        assert!(loaded.tracks[0].custom_margins);
        assert!(!loaded.tracks[0].equal_margins);
        assert!((loaded.tracks[0].margin_left_mm - 4.0).abs() < 1e-6);
        assert!((loaded.tracks[0].margin_right_mm - 7.0).abs() < 1e-6);
        assert!(loaded.tracks[0].joined_with_next);

        // Splitting returns to 128 px single height and separates bottom elements back to track 1.
        app.state.toggle_join_track(0);
        assert!(!app.state.tracks[0].joined_with_next);
        assert_eq!(app.state.active_tape_width_px(), 128);
    }

    #[test]
    fn clipboard_copy_paste_places_element_at_mouse_pointer_across_tracks() {
        use crate::state::AppState;

        let mut state = AppState::default();
        state.add_text();
        assert!(state.copy_selected_to_clipboard());
        assert_eq!(state.clipboard_elements.len(), 1);

        state.add_track();
        assert_eq!(state.active_track, 1);
        assert_eq!(state.elements.len(), 0);

        // Hover pointer over track 1 at (15.0 mm, 4.0 mm) and paste.
        state.last_canvas_pointer_mm = Some((1, 15.0, 4.0));
        assert!(state.paste_from_clipboard_at_pointer());
        assert_eq!(state.elements.len(), 1);
        let pasted = state.elements[0].as_object().unwrap();
        assert!((pasted.frame.x_mm - 15.0).abs() < 1e-6);
    }

    #[test]
    fn custom_margins_enforce_bounds_and_horizontal_align_centers_free_text() {
        use crate::state::AppState;
        use ptouch_render::text::TextAlign;

        let mut state = AppState {
            tape_width_mm: 24,
            tape_width_px: 128,
            ..Default::default()
        };
        state.add_text();
        state.set_track_manual_width(0, Some(90.0));
        {
            let obj = state.elements[0].as_object_mut().unwrap();
            obj.frame.x_mm = 40.0;
            obj.frame.width_mm = 70.0;
            obj.content_box.as_mut().unwrap().width_mm = 70.0;
        }
        state.custom_margins = true;
        state.equal_margins = true;
        state.margin_left_mm = 15.0;
        state.margin_right_mm = 15.0;
        // Usable width is 90 - 30 = 60 mm; oversized 70 mm object at x=40 must shrink and clamp!
        state.enforce_custom_margins();
        let obj = state.elements[0].as_object().unwrap();
        assert!(obj.frame.width_mm <= 60.0 + 1e-4);
        assert!(obj.frame.x_mm + obj.frame.width_mm <= 60.0 + 1e-4);

        // Shrink object to 20 mm wide and horizontally center within the 60 mm usable area.
        {
            let obj = state.elements[0].as_object_mut().unwrap();
            obj.frame.width_mm = 20.0;
            obj.content_box.as_mut().unwrap().width_mm = 20.0;
            obj.frame.x_mm = 0.0;
        }
        let usable = state.active_usable_width_mm();
        let obj = state.elements[0].as_object_mut().unwrap();
        assert!(crate::alignment::align_free_horizontal(
            obj,
            usable,
            TextAlign::Center
        ));
        assert!((obj.frame.x_mm - 20.0).abs() < 1e-4);
        assert!(crate::alignment::align_free_horizontal(
            obj,
            usable,
            TextAlign::Right
        ));
        assert!((obj.frame.x_mm - 40.0).abs() < 1e-4);
    }

    #[test]
    fn stacked_tracks_move_objects_manual_width_and_batch_print_all_labels() {
        use crate::app::PtouchApp;
        use crate::state::{AppState, PrinterCommand, PrinterTarget};
        use std::sync::mpsc;

        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (_resp_tx, resp_rx) = mpsc::channel();
        let mut frame = [0u8; 32];
        frame[0] = 0x80;
        frame[1] = 0x20;
        frame[2] = b'B';
        frame[3] = 0x30;
        frame[4] = 0x7f;
        frame[10] = 24;
        frame[11] = 0x01;
        let bt_status = ptouch_core::PrinterStatus::from_bytes(&frame);

        let mut state = AppState {
            printer_cmd_tx: Some(cmd_tx),
            printer_connected: true,
            printer_target: PrinterTarget::Bluetooth {
                name: "PT-E560BT_4402".into(),
                address: "20:70:6A:20:00:00".into(),
            },
            preview_status: bt_status,
            tape_width_mm: 24,
            tape_width_px: 128,
            printer_max_px: 128,
            printer_dpi: 180,
            ..Default::default()
        };
        // Track 0 gets two objects; Track 1 starts empty.
        state.add_text();
        state.add_text();
        assert_eq!(state.tracks.len(), 1);
        assert_eq!(state.active_track, 0);

        state.add_track();
        assert_eq!(state.tracks.len(), 2);
        assert_eq!(state.active_track, 1);
        assert!(state.elements.is_empty());

        // Activate Track 0 and move object 1 into Track 1; Track 1 becomes active!
        state.activate_track(0);
        assert_eq!(state.elements.len(), 2);
        let moved_idx = state.move_element_to_track(0, 1, 1, 12.0, 2.0);
        assert_eq!(moved_idx, Some(0));
        assert_eq!(state.active_track, 1);
        assert_eq!(state.elements.len(), 1);
        assert_eq!(state.tracks[0].elements.len(), 1);

        // Manually widen Track 1 to 60 mm (disables auto-width).
        state.set_track_manual_width(1, Some(60.0));
        assert_eq!(state.manual_width_mm, Some(60.0));

        // Print Preview should render BOTH tracks and submit a 2-page PrintBatch!
        let mut app = PtouchApp::from_parts(state, resp_rx);
        app.refresh_print_preview_items();
        assert_eq!(app.state.print_preview.active_items().len(), 2);
        assert!(
            (app.state.print_preview.active_items()[1].length_mm - 60.0).abs() < 0.5,
            "manual 60 mm label width should be reflected in Print Preview"
        );

        app.submit_print_preview_job(None);
        match cmd_rx.try_recv().expect("expected PrintBatch") {
            PrinterCommand::PrintBatch { raster_rows, .. } => {
                assert_eq!(raster_rows.len(), 2);
            }
            _ => panic!("expected 2-label PrintBatch"),
        }

        // Delete Track 1 cleanly leaves Track 0 active with its 1 object intact.
        app.state.delete_track(1);
        assert_eq!(app.state.tracks.len(), 1);
        assert_eq!(app.state.active_track, 0);
        assert_eq!(app.state.elements.len(), 1);
    }

    #[test]
    fn track_changes_survive_switch_undo_save_and_restore() {
        use crate::{document_session::SaveKind, file_workflow, state::AppState};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pair.ptl");
        let mut s = AppState::default();
        s.add_text();
        assert!(file_workflow::save_to(
            &mut s,
            SaveKind::SaveAs,
            Some(&path)
        ));
        s.set_track_manual_width(0, Some(80.0));
        assert!(s.file_modified());
        s.set_track_manual_width(0, None);
        assert!(!s.file_modified());
        s.duplicate_track(0);
        assert!(s.file_modified());
        assert!(file_workflow::save_to(&mut s, SaveKind::Save, None));
        s.activate_track(0);
        assert!(!s.file_modified());
        s.history.observe(s.document(), None, false, false, 0.);
        s.add_symbol("X");
        s.history.observe(s.document(), None, false, false, 1.);
        s.activate_track(1);
        assert!(s.file_modified());
        s.activate_track(0);
        assert!(s.history.can_undo());
        s.history_step(false);
        assert!(!s.file_modified());
        s.delete_track(0);
        assert!(s.file_modified());
        s.restore_removed_track();
        assert_eq!(s.tracks.len(), 2);
        assert!(!s.file_modified());
        s.tracks[1].name = "Rear".into();
        s.set_track_manual_width(1, Some(90.));
        assert!(s.file_modified());
        assert!(file_workflow::save_to(&mut s, SaveKind::Save, None));
        file_workflow::open_path(&mut s, &path).unwrap();
        assert_eq!(s.tracks[1].name, "Rear");
        assert_eq!(s.tracks[1].manual_width_mm, Some(90.));
        assert!(!s.file_modified());
    }
}
