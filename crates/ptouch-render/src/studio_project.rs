// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Shared multi-track `.ptl` studio project persistence format.
//!
//! Single-track projects with default settings serialize as standard upstream
//! `.ptl` TOML; multi-track projects or tracks with manual width / custom
//! margins / double-height join append a `[studio]` table ignored by older
//! readers.

use serde::{Deserialize, Serialize};

use crate::document::{LabelDocument, LabelElement};

/// Minimum allowed manual label width in millimeters.
pub const MIN_MANUAL_WIDTH_MM: f64 = 8.0;
/// Maximum allowed manual label width in millimeters.
pub const MAX_MANUAL_WIDTH_MM: f64 = 500.0;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct StudioExtension {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    active_track: Option<usize>,
    #[serde(default)]
    tracks: Vec<SerializedTrack>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct SerializedTrack {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    manual_width_mm: Option<f64>,
    #[serde(default)]
    custom_margins: bool,
    #[serde(default = "default_true")]
    equal_margins: bool,
    #[serde(default)]
    margin_left_mm: f64,
    #[serde(default)]
    margin_right_mm: f64,
    #[serde(default)]
    joined_with_next: bool,
    #[serde(default)]
    flip_h: bool,
    #[serde(default)]
    flip_v: bool,
    #[serde(default)]
    elements: Vec<LabelElement>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
struct StudioProbe {
    studio: Option<StudioExtension>,
}

/// Pure-data representation of one track inside a multi-track `.ptl` project.
#[derive(Debug, Clone)]
pub struct LoadedTrack {
    pub name: String,
    pub manual_width_mm: Option<f64>,
    pub custom_margins: bool,
    pub equal_margins: bool,
    pub margin_left_mm: f64,
    pub margin_right_mm: f64,
    pub joined_with_next: bool,
    pub flip_h: bool,
    pub flip_v: bool,
    pub elements: Vec<LabelElement>,
}

impl LoadedTrack {
    pub fn effective_margins_mm(&self) -> (f64, f64) {
        if self.custom_margins {
            let left = self.margin_left_mm.clamp(0.0, 100.0);
            let right = if self.equal_margins {
                left
            } else {
                self.margin_right_mm.clamp(0.0, 100.0)
            };
            (left, right)
        } else {
            (0.0, 0.0)
        }
    }
}

/// Loaded multi-track project: primary [`LabelDocument`] header plus all tracks.
#[derive(Debug, Clone)]
pub struct LoadedProject {
    pub document: LabelDocument,
    pub tracks: Vec<LoadedTrack>,
    pub active_track: usize,
}

/// Serialize a multi-track project to a backward-compatible `.ptl` TOML string.
pub fn serialize_studio_project(
    base_doc: &LabelDocument,
    tracks: &[LoadedTrack],
    active_track: usize,
) -> Result<String, String> {
    let mut primary = base_doc.clone();
    if let Some(first) = tracks.first() {
        primary.elements = first.elements.clone();
        primary.flip_h = first.flip_h;
        primary.flip_v = first.flip_v;
    }
    let mut toml_str = primary.to_toml_string().map_err(|e| e.to_string())?;

    let needs_extension = tracks.len() > 1
        || tracks.first().is_some_and(|t| {
            t.manual_width_mm.is_some()
                || t.custom_margins
                || t.joined_with_next
                || t.name != "Label 1"
        });

    if needs_extension {
        let ext = StudioExtension {
            active_track: Some(active_track.min(tracks.len().saturating_sub(1))),
            tracks: tracks
                .iter()
                .map(|t| SerializedTrack {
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
                .collect(),
        };
        #[derive(Serialize)]
        struct Wrapper {
            studio: StudioExtension,
        }
        let ext_toml = toml::to_string(&Wrapper { studio: ext }).map_err(|e| e.to_string())?;
        toml_str.push('\n');
        toml_str.push_str(&ext_toml);
    }

    Ok(toml_str)
}

/// Parse a `.ptl` TOML string into a [`LoadedProject`].
pub fn parse_studio_project(text: &str) -> Result<LoadedProject, String> {
    let document = LabelDocument::from_toml_str(text).map_err(|e| e.to_string())?;
    let probe: StudioProbe = toml::from_str(text).unwrap_or(StudioProbe { studio: None });

    if let Some(studio) = probe.studio
        && !studio.tracks.is_empty()
    {
        let mut tracks = Vec::with_capacity(studio.tracks.len());
        for (i, t) in studio.tracks.into_iter().enumerate() {
            let mut doc_check = document.clone();
            doc_check.elements = t.elements;
            doc_check.decode_image_caches().map_err(|e| e.to_string())?;
            tracks.push(LoadedTrack {
                name: if t.name.trim().is_empty() {
                    format!("Label {}", i + 1)
                } else {
                    t.name
                },
                manual_width_mm: t
                    .manual_width_mm
                    .filter(|w| w.is_finite() && *w >= MIN_MANUAL_WIDTH_MM),
                custom_margins: t.custom_margins,
                equal_margins: t.equal_margins,
                margin_left_mm: if t.margin_left_mm.is_finite() {
                    t.margin_left_mm.clamp(0.0, 100.0)
                } else {
                    2.0
                },
                margin_right_mm: if t.margin_right_mm.is_finite() {
                    t.margin_right_mm.clamp(0.0, 100.0)
                } else {
                    2.0
                },
                joined_with_next: t.joined_with_next,
                flip_h: t.flip_h,
                flip_v: t.flip_v,
                elements: doc_check.elements,
            });
        }
        let active_track = studio
            .active_track
            .unwrap_or(0)
            .min(tracks.len().saturating_sub(1));
        return Ok(LoadedProject {
            document,
            tracks,
            active_track,
        });
    }

    let track = LoadedTrack {
        name: "Label 1".to_string(),
        manual_width_mm: None,
        custom_margins: false,
        equal_margins: true,
        margin_left_mm: 2.0,
        margin_right_mm: 2.0,
        joined_with_next: false,
        flip_h: document.flip_h,
        flip_v: document.flip_v,
        elements: document.elements.clone(),
    };
    Ok(LoadedProject {
        document,
        tracks: vec![track],
        active_track: 0,
    })
}
