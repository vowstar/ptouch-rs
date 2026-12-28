// SPDX-License-Identifier: MIT
//! Multi-label editing. Only the current label lives on the canvas.

use crate::history::DocumentHistory;
use crate::state::AppState;
use ptouch_render::document::LabelDocument;
use ptouch_render::studio_project::{LoadedTrack, Page};

#[derive(Default)]
pub struct Project {
    pub labels: Vec<LoadedTrack>,
    pub active: usize,
    histories: Vec<DocumentHistory>,
    saved: Vec<LoadedTrack>,
    removed: Option<(LoadedTrack, DocumentHistory, usize)>,
    scroll: bool,
}

#[derive(Clone, Copy)]
pub enum Command {
    Switch(usize),
    Blank,
    Duplicate,
    Remove,
    Restore,
}

impl Project {
    pub fn open(labels: Vec<LoadedTrack>, active: usize) -> Self {
        Self {
            histories: (0..labels.len())
                .map(|_| DocumentHistory::default())
                .collect(),
            labels,
            active,
            scroll: true,
            ..Default::default()
        }
    }

    pub fn page(&self) -> Page {
        self.labels
            .get(self.active)
            .map(LoadedTrack::page)
            .unwrap_or_default()
    }

    pub fn sync(&mut self, doc: &LabelDocument) {
        if let Some(t) = self.labels.get_mut(self.active) {
            t.elements.clone_from(&doc.elements);
            t.flip_h = doc.flip_h;
            t.flip_v = doc.flip_v;
        }
    }

    pub fn saved(&mut self, doc: &LabelDocument) {
        self.sync(doc);
        self.saved.clone_from(&self.labels);
    }

    pub fn changed(&self, doc: &LabelDocument) -> bool {
        if self.labels.len() != self.saved.len() {
            return true;
        }
        self.labels
            .iter()
            .zip(&self.saved)
            .enumerate()
            .any(|(i, (label, saved))| {
                let (elements, h, v) = if i == self.active {
                    (&doc.elements, doc.flip_h, doc.flip_v)
                } else {
                    (&label.elements, label.flip_h, label.flip_v)
                };
                label.name != saved.name
                    || label.page() != saved.page()
                    || h != saved.flip_h
                    || v != saved.flip_v
                    || elements.len() != saved.elements.len()
                    || elements
                        .iter()
                        .zip(&saved.elements)
                        .any(|(a, b)| !crate::document_session::same_saved_element(a, b))
            })
    }
}

impl AppState {
    pub fn file_modified(&self) -> bool {
        let doc = self.document();
        if self.project.labels.is_empty() {
            self.document_session.is_modified(&doc)
        } else {
            self.document_session.header_changed(&doc) || self.project.changed(&doc)
        }
    }

    fn park_label(&mut self) {
        let doc = self.document();
        let p = &mut self.project;
        if p.labels.is_empty() {
            *p = Project::open(vec![LoadedTrack::from_document(&doc)], 0);
        } else {
            p.sync(&doc);
        }
        p.histories[p.active] = std::mem::take(&mut self.history);
    }

    fn activate(&mut self, index: usize) {
        let p = &mut self.project;
        p.active = index;
        p.scroll = true;
        let t = &p.labels[index];
        self.elements.clone_from(&t.elements);
        self.overall_flip_h = t.flip_h;
        self.overall_flip_v = t.flip_v;
        self.history = std::mem::take(&mut p.histories[index]);
        self.editor_generation = self.editor_generation.wrapping_add(1);
        self.file_view_generation = self.file_view_generation.wrapping_add(1);
        self.select_canvas_target(None);
        self.selection.clear();
        self.selection_revision = self.selection_revision.wrapping_add(1);
        self.canvas_hover_target = None;
        self.canvas_drag_target = None;
        crate::output_tools::reset(self);
        self.mark_dirty();
    }

    pub fn add_labels(&mut self, labels: Vec<LoadedTrack>) {
        if labels.is_empty() {
            return;
        }
        // The initial untitled canvas is a placeholder, never discard an opened label.
        if self.project.labels.is_empty()
            && self.elements.is_empty()
            && self.document_session.current_path().is_none()
        {
            self.project = Project::open(labels, 0);
            self.activate(0);
        } else {
            self.park_label();
            let first = self.project.labels.len();
            self.project.labels.extend(labels);
            self.project
                .histories
                .resize_with(self.project.labels.len(), Default::default);
            self.activate(first);
        }
        self.document_version = self.document_version.max(4);
    }

    pub fn label_command(&mut self, command: Command) {
        self.park_label();
        let p = &mut self.project;
        let index = match command {
            Command::Switch(i) => i,
            Command::Duplicate | Command::Blank => {
                let mut label = p.labels[p.active].clone();
                if matches!(command, Command::Blank) {
                    label.elements.clear();
                    label.flip_h = false;
                    label.flip_v = false;
                    label.manual_width_mm = None;
                    label.custom_margins = false;
                    label.name = format!("Label {}", p.labels.len() + 1);
                } else {
                    label.name.push_str(" copy");
                }
                label.joined_with_next = false;
                let i = p.active + 1;
                p.labels.insert(i, label);
                p.histories.insert(i, Default::default());
                i
            }
            Command::Remove if p.labels.len() > 1 => {
                let i = p.active;
                p.removed = Some((p.labels.remove(i), p.histories.remove(i), i));
                i.min(p.labels.len() - 1)
            }
            Command::Restore if p.removed.is_some() => {
                let (t, h, i) = p.removed.take().unwrap();
                p.labels.insert(i, t);
                p.histories.insert(i, h);
                i
            }
            _ => p.active,
        };
        self.activate(index);
    }
}

pub fn tabs(ui: &mut egui::Ui, state: &mut AppState) -> Option<Command> {
    let dpi = state.target_dpi();
    let p = &mut state.project;
    let mut command = None;
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(format!("Label {} of {}", p.active + 1, p.labels.len()));
        ui.menu_button("Edit label…", |ui| {
            let label = &mut p.labels[p.active];
            ui.label("Name");
            changed |= ui.text_edit_singleline(&mut label.name).changed();
            let mut fixed = label.manual_width_mm.is_some();
            if ui.checkbox(&mut fixed, "Fixed length").changed() {
                label.manual_width_mm = fixed.then(|| {
                    state
                        .preview_bitmap
                        .as_ref()
                        .map_or(50.0, |b| f64::from(b.width()) * 25.4 / f64::from(dpi))
                });
                changed = true;
            }
            if let Some(w) = &mut label.manual_width_mm {
                changed |= ui
                    .add(
                        egui::DragValue::new(w)
                            .speed(0.1)
                            .range(0.1..=100000.)
                            .suffix(" mm"),
                    )
                    .changed();
            }
            changed |= ui
                .checkbox(&mut label.custom_margins, "Custom margins")
                .changed();
            if label.custom_margins {
                changed |= ui
                    .checkbox(&mut label.equal_margins, "Equal margins")
                    .changed();
                for (title, value) in [
                    ("Left", &mut label.margin_left_mm),
                    ("Right", &mut label.margin_right_mm),
                ] {
                    if title == "Right" && label.equal_margins {
                        continue;
                    }
                    ui.horizontal(|ui| {
                        ui.label(title);
                        changed |= ui
                            .add(
                                egui::DragValue::new(value)
                                    .range(0.0..=100.)
                                    .speed(0.1)
                                    .suffix(" mm"),
                            )
                            .changed();
                    });
                }
            }
            ui.separator();
            if ui
                .add_enabled(p.labels.len() > 1, egui::Button::new("Remove label"))
                .clicked()
            {
                command = Some(Command::Remove);
                ui.close();
            }
            if p.removed.is_some() && ui.button("Restore removed label").clicked() {
                command = Some(Command::Restore);
                ui.close();
            }
        });
        if ui.button("+ Label").clicked() {
            command = Some(Command::Blank);
        }
        if ui.button("Duplicate").clicked() {
            command = Some(Command::Duplicate);
        }
        ui.separator();
        egui::ScrollArea::horizontal()
            .id_salt("labels")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (i, t) in p.labels.iter().enumerate() {
                        let name = if t.name.trim().is_empty() {
                            format!("Label {}", i + 1)
                        } else {
                            t.name.clone()
                        };
                        let mut title = name.chars().take(32).collect::<String>();
                        if title.len() < name.len() {
                            title.push('…');
                        }
                        let response = ui
                            .selectable_label(i == p.active, title)
                            .on_hover_text(&name);
                        if response.clicked() && i != p.active {
                            command = Some(Command::Switch(i));
                        }
                        if p.scroll && i == p.active {
                            response.scroll_to_me(Some(egui::Align::Center));
                        }
                    }
                });
            });
        p.scroll = false;
    });
    if changed {
        state.mark_dirty();
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{document_session::SaveKind, file_workflow};
    #[test]
    fn project_tabs_keep_unsaved_edits_across_switch_save_and_reopen() {
        let mut state = AppState::default();
        state.add_text();
        let first = state.document();
        state.label_command(Command::Duplicate);
        assert_eq!(state.document(), first);
        state.add_symbol("✓");
        let second = state.document();
        assert_ne!(second, first);
        state.label_command(Command::Blank);
        assert!(state.elements.is_empty());
        state.label_command(Command::Remove);
        assert_eq!(state.document(), second);
        state.label_command(Command::Restore);
        state.add_text();
        state.project.labels[2].name = "Panel B".into();
        state.project.labels[2].manual_width_mm = Some(90.);
        let path = std::env::temp_dir().join(format!("ptouch-tabs-{}.ptl", std::process::id()));
        assert!(state.file_modified());
        assert!(file_workflow::save_to(
            &mut state,
            SaveKind::SaveAs,
            Some(&path)
        ));
        assert!(!state.file_modified());
        file_workflow::new_document(&mut state);
        assert!(state.project.labels.is_empty());
        file_workflow::open_path(&mut state, &path).unwrap();
        file_workflow::finish_open(&mut state);
        assert_eq!(state.project.active, 2);
        assert_eq!(state.project.labels[2].name, "Panel B");
        assert_eq!(state.project.page().width_mm, Some(90.0));
        state.label_command(Command::Switch(0));
        assert_eq!(state.document(), first);
        assert!(!state.file_modified());
        state.label_command(Command::Switch(1));
        assert_eq!(state.document(), second);
        state.add_text();
        let edited = state.document();
        state.label_command(Command::Switch(0));
        assert!(state.file_modified());
        assert!(file_workflow::save_to(&mut state, SaveKind::Save, None));
        file_workflow::open_path(&mut state, &path).unwrap();
        state.label_command(Command::Switch(1));
        assert_eq!(state.document(), edited);
        std::fs::remove_file(path).unwrap();
    }
}
