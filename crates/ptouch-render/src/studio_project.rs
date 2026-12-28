// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Ordinary labels remain standard .ptl files. A project wraps the shared
//! layout header and the complete set of tracks in a separate TOML envelope.
//! A single-label reader cannot accidentally save only the first track.

use serde::{Deserialize, Serialize};

use crate::document::{LabelDocument, LabelElement};

/// Minimum allowed manual label width in millimeters.
pub const MIN_MANUAL_WIDTH_MM: f64 = 8.0;
/// Maximum allowed manual label width in millimeters.
pub const MAX_MANUAL_WIDTH_MM: f64 = 500.0;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LoadedTrack {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual_width_mm: Option<f64>,
    #[serde(default)]
    pub custom_margins: bool,
    #[serde(default = "default_true")]
    pub equal_margins: bool,
    #[serde(default)]
    pub margin_left_mm: f64,
    #[serde(default)]
    pub margin_right_mm: f64,
    #[serde(default)]
    pub joined_with_next: bool,
    #[serde(default)]
    pub flip_h: bool,
    #[serde(default)]
    pub flip_v: bool,
    #[serde(default)]
    pub elements: Vec<LabelElement>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Page {
    pub width_mm: Option<f64>,
    pub left_mm: f64,
    pub right_mm: f64,
}

impl LoadedTrack {
    pub fn from_document(document: &LabelDocument) -> Self {
        Self {
            name: "Label 1".into(),
            manual_width_mm: None,
            custom_margins: false,
            equal_margins: true,
            margin_left_mm: 2.0,
            margin_right_mm: 2.0,
            joined_with_next: false,
            flip_h: document.flip_h,
            flip_v: document.flip_v,
            elements: document.elements.clone(),
        }
    }

    pub fn apply_to(&self, doc: &mut LabelDocument) {
        doc.elements.clone_from(&self.elements);
        doc.flip_h = self.flip_h;
        doc.flip_v = self.flip_v;
    }

    pub fn page(&self) -> Page {
        let (left_mm, right_mm) = self.effective_margins_mm();
        Page {
            width_mm: self.manual_width_mm,
            left_mm,
            right_mm,
        }
    }
    pub fn effective_margins_mm(&self) -> (f64, f64) {
        if !self.custom_margins {
            return (0.0, 0.0);
        }
        (
            self.margin_left_mm,
            if self.equal_margins {
                self.margin_left_mm
            } else {
                self.margin_right_mm
            },
        )
    }
    fn validate(&self) -> Result<(), String> {
        let (l, r) = self.effective_margins_mm();
        if !l.is_finite()
            || !r.is_finite()
            || l < 0.0
            || r < 0.0
            || self
                .manual_width_mm
                .is_some_and(|w| !w.is_finite() || w <= l + r)
        {
            return Err(format!(
                "{} needs a positive label length greater than its margins",
                self.name
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct LoadedProject {
    /// Shared settings with the selected label's content ready for editing.
    pub document: LabelDocument,
    pub tracks: Vec<LoadedTrack>,
    pub active_track: usize,
}

#[derive(Serialize)]
struct ProjectFile<'a> {
    project_version: u32,
    layout: LabelDocument,
    studio: StudioRef<'a>,
}
#[derive(Serialize)]
struct StudioRef<'a> {
    active_track: usize,
    tracks: &'a [LoadedTrack],
}

#[derive(Deserialize)]
struct Probe {
    project_version: Option<u32>,
    layout: Option<LabelDocument>,
    studio: Option<Studio>,
}
#[derive(Deserialize)]
struct Studio {
    #[serde(default)]
    active_track: usize,
    tracks: Vec<LoadedTrack>,
}

pub fn serialize_studio_project(
    base_doc: &LabelDocument,
    tracks: &[LoadedTrack],
    active_track: usize,
) -> Result<String, String> {
    if tracks.is_empty() {
        return base_doc.to_toml_string().map_err(|e| e.to_string());
    }
    if active_track >= tracks.len() {
        return Err("Missing selected label".into());
    }
    let mut layout = base_doc.clone();
    for track in tracks {
        track.validate()?;
        track.apply_to(&mut layout);
        layout.version = track
            .elements
            .iter()
            .fold(layout.version, |v, e| v.max(e.minimum_version()));
        let text = layout
            .to_toml_string()
            .map_err(|e| format!("{}: {e}", track.name))?;
        if tracks.len() == 1
            && track.name == "Label 1"
            && !track.custom_margins
            && track.manual_width_mm.is_none()
            && !track.joined_with_next
        {
            return Ok(text);
        }
    }
    layout.elements.clear();
    layout.flip_h = false;
    layout.flip_v = false;
    toml::to_string(&ProjectFile {
        project_version: 1,
        layout,
        studio: StudioRef {
            active_track,
            tracks,
        },
    })
    .map_err(|e| e.to_string())
}

pub fn parse_studio_project(text: &str) -> Result<LoadedProject, String> {
    let probe: Probe = toml::from_str(text).map_err(|e| e.to_string())?;
    let mut document = match (probe.project_version, probe.layout) {
        (None, None) => LabelDocument::from_toml_str(text).map_err(|e| e.to_string())?,
        (Some(1), Some(header)) if probe.studio.is_some() && header.elements.is_empty() => header,
        _ => return Err("Unsupported or incomplete label project".into()),
    };
    // Also read projects written by the original experimental [studio] extension.
    let Some(Studio {
        mut tracks,
        active_track,
    }) = probe.studio
    else {
        return Ok(LoadedProject {
            tracks: vec![LoadedTrack::from_document(&document)],
            document,
            active_track: 0,
        });
    };
    if active_track >= tracks.len() {
        return Err("Missing selected label".into());
    }
    for (index, track) in tracks.iter_mut().enumerate() {
        track.validate()?;
        if track.name.trim().is_empty() {
            track.name = format!("Label {}", index + 1);
        }
        track.apply_to(&mut document);
        document.version = document
            .elements
            .iter()
            .fold(document.version, |v, e| v.max(e.minimum_version()));
        document
            .validate_and_decode()
            .map_err(|e| format!("{}: {e}", track.name))?;
        track.elements = std::mem::take(&mut document.elements);
    }
    tracks[active_track].apply_to(&mut document);
    Ok(LoadedProject {
        document,
        tracks,
        active_track,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plain_labels_stay_portable_and_projects_cannot_be_flattened() {
        let doc = LabelDocument::from_toml_str(include_str!("../../../examples/patch-panel.ptl"))
            .unwrap();
        let first = LoadedTrack::from_document(&doc);
        assert_eq!(
            serialize_studio_project(&doc, std::slice::from_ref(&first), 0).unwrap(),
            doc.to_toml_string().unwrap()
        );
        let mut second = first.clone();
        second.name = "Back".into();
        second.flip_h = true;
        second.manual_width_mm = Some(80.0);
        second.custom_margins = true;
        let tracks = [first, second];
        let file = serialize_studio_project(&doc, &tracks, 1).unwrap();
        assert!(LabelDocument::from_toml_str(&file).is_err());
        let open = parse_studio_project(&file).unwrap();
        assert_eq!(open.tracks, tracks);
        assert_eq!(open.active_track, 1);
        assert!(open.document.flip_h);
        assert!(
            parse_studio_project(&file.replace("active_track = 1", "active_track = 'bad'"))
                .is_err()
        );
        assert!(
            parse_studio_project(&file.replace("active_track = 1", "active_track = 2")).is_err()
        );
        assert!(
            parse_studio_project(&(doc.to_toml_string().unwrap() + "\n[studio]\ntracks='bad'"))
                .is_err()
        );
    }
}
