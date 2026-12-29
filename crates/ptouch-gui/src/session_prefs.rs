// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Persistent printer connection and UI preferences recalled across launches.

use std::collections::BTreeMap;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use ptouch_core::protocol::{CutMode, PrintQuality};

use crate::print_preview::MarginPreset;
use crate::state::{AppState, PrinterTarget};

const STORAGE_KEY: &str = "session_prefs";

/// Serializable representation of the last selected/connected printer target.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SavedPrinterTarget {
    #[default]
    Usb,
    Bluetooth {
        name: String,
        address: String,
    },
    Network(String),
}

impl SavedPrinterTarget {
    /// Convert a runtime [`PrinterTarget`] into a persistable target.
    ///
    /// Ephemeral USB bus/address locations fall back to automatic USB so a
    /// replug or reboot never leaves a stale bus number. Wi-Fi targets only
    /// persist when an IP was explicitly saved.
    pub fn from_runtime(target: &PrinterTarget, saved_ip: Option<IpAddr>) -> Option<Self> {
        match target {
            PrinterTarget::Usb | PrinterTarget::UsbAt(_) => Some(Self::Usb),
            #[cfg(windows)]
            PrinterTarget::UsbPrint { .. } => Some(Self::Usb),
            #[cfg(any(target_os = "linux", target_os = "macos", test))]
            PrinterTarget::Bluetooth { name, address } if !address.trim().is_empty() => {
                Some(Self::Bluetooth {
                    name: name.clone(),
                    address: address.clone(),
                })
            }
            #[cfg(any(target_os = "linux", target_os = "macos", test))]
            PrinterTarget::Bluetooth { .. } => None,
            PrinterTarget::Network(_) => saved_ip.map(|ip| Self::Network(ip.to_string())),
        }
    }

    /// Reconstruct a runtime [`PrinterTarget`] for the current platform.
    pub fn into_runtime(self) -> PrinterTarget {
        match self {
            Self::Usb => PrinterTarget::Usb,
            Self::Network(ip) => PrinterTarget::Network(ip),
            #[cfg(any(target_os = "linux", target_os = "macos", test))]
            Self::Bluetooth { name, address } if !address.trim().is_empty() => {
                PrinterTarget::Bluetooth { name, address }
            }
            Self::Bluetooth { .. } => PrinterTarget::Usb,
        }
    }
}

/// Per-printer remembered output and display preferences, recalled
/// automatically whenever the same printer reconnects across app restarts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrinterProfilePrefs {
    pub design_dpi: u16,
    pub print_quality: PrintQuality,
    pub auto_cut: bool,
    pub cut_mode: CutMode,
    pub margin_preset: MarginPreset,
    pub zoom_fit: bool,
    pub zoom: f32,
    pub calibration_enabled: bool,
    pub calibration_name: String,
    pub calibration_offset_mm: f64,
}

impl Default for PrinterProfilePrefs {
    fn default() -> Self {
        Self {
            design_dpi: 180,
            print_quality: PrintQuality::Standard,
            auto_cut: true,
            cut_mode: CutMode::HalfCutCoil,
            margin_preset: MarginPreset::Standard,
            zoom_fit: true,
            zoom: 1.0,
            calibration_enabled: false,
            calibration_name: String::new(),
            calibration_offset_mm: 0.0,
        }
    }
}

impl PrinterProfilePrefs {
    pub fn from_state(state: &AppState) -> Self {
        Self {
            design_dpi: state.design_dpi,
            print_quality: state.print_quality,
            auto_cut: state.auto_cut,
            cut_mode: state.print_preview.cut_mode,
            margin_preset: state.print_preview.margin,
            zoom_fit: state.zoom_fit,
            zoom: state.zoom,
            calibration_enabled: state.calibration_enabled,
            calibration_name: state.calibration.name.clone(),
            calibration_offset_mm: state.calibration.offset_mm,
        }
        .sanitized()
    }

    pub fn sanitized(mut self) -> Self {
        if !matches!(self.design_dpi, 180 | 360) {
            self.design_dpi = 180;
        }
        if !self.zoom.is_finite() || self.zoom <= 0.0 {
            self.zoom = 1.0;
        }
        self.zoom = self.zoom.clamp(0.05, 20.0);
        if !self.calibration_offset_mm.is_finite() {
            self.calibration_offset_mm = 0.0;
        }
        self.calibration_offset_mm = self.calibration_offset_mm.clamp(-100.0, 100.0);
        self
    }
}

/// User preferences remembered between GUI sessions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionPrefs {
    pub last_printer: SavedPrinterTarget,
    pub design_dpi: u16,
    pub print_quality: PrintQuality,
    pub tape_width_mm: u8,
    pub auto_cut: bool,
    pub cut_mode: CutMode,
    pub margin_preset: MarginPreset,
    pub custom_margins: bool,
    pub equal_margins: bool,
    pub margin_left_mm: f64,
    pub margin_right_mm: f64,
    pub font_name: String,
    pub font_margin: u32,
    pub format_apply_all: bool,
    pub snap_enabled: bool,
    pub snap_increment_mm: f64,
    pub zoom_fit: bool,
    pub zoom: f32,
    pub calibration_enabled: bool,
    pub calibration_name: String,
    pub calibration_offset_mm: f64,
    pub printer_profiles: BTreeMap<String, PrinterProfilePrefs>,
}

impl Default for SessionPrefs {
    fn default() -> Self {
        Self {
            last_printer: SavedPrinterTarget::Usb,
            design_dpi: 180,
            print_quality: PrintQuality::Standard,
            tape_width_mm: 12,
            auto_cut: true,
            cut_mode: CutMode::HalfCutCoil,
            margin_preset: MarginPreset::Standard,
            custom_margins: false,
            equal_margins: true,
            margin_left_mm: 2.0,
            margin_right_mm: 2.0,
            font_name: ptouch_render::font::default_latin_family(),
            font_margin: 0,
            format_apply_all: true,
            snap_enabled: true,
            snap_increment_mm: 0.1,
            zoom_fit: true,
            zoom: 1.0,
            calibration_enabled: false,
            calibration_name: String::new(),
            calibration_offset_mm: 0.0,
            printer_profiles: BTreeMap::new(),
        }
    }
}

impl SessionPrefs {
    /// Load saved session preferences from eframe storage, migrating legacy
    /// Wi-Fi keys if `session_prefs` has not been written yet.
    pub fn load(storage: Option<&dyn eframe::Storage>) -> Self {
        let Some(storage) = storage else {
            return Self::default();
        };
        if let Some(prefs) = eframe::get_value::<Self>(storage, STORAGE_KEY) {
            return prefs.sanitized();
        }
        let mut prefs = Self::default();
        let saved_ip: Option<IpAddr> = eframe::get_value(storage, "wifi_address").flatten();
        let wifi_selected: bool = eframe::get_value(storage, "wifi_selected").unwrap_or(false);
        if wifi_selected && let Some(ip) = saved_ip {
            prefs.last_printer = SavedPrinterTarget::Network(ip.to_string());
        }
        prefs
    }

    /// Snapshot current application settings into a [`SessionPrefs`] value.
    ///
    /// When running offline (`printer_cmd_tx.is_none()`), preserves the
    /// previously saved `last_printer` instead of overwriting it with USB.
    pub fn capture(state: &AppState, previous: Option<&Self>) -> Self {
        let last_printer = if state.printer_cmd_tx.is_some() {
            let preferred = state
                .last_connected_target
                .as_ref()
                .unwrap_or(&state.printer_target);
            SavedPrinterTarget::from_runtime(preferred, state.saved_ip)
                .or_else(|| SavedPrinterTarget::from_runtime(&state.printer_target, state.saved_ip))
                .or_else(|| previous.map(|p| p.last_printer.clone()))
                .unwrap_or_default()
        } else {
            previous.map(|p| p.last_printer.clone()).unwrap_or_default()
        };
        let mut printer_profiles = previous
            .map(|p| p.printer_profiles.clone())
            .unwrap_or_default();
        for (k, v) in &state.saved_printer_profiles {
            printer_profiles.insert(k.clone(), v.clone().sanitized());
        }
        if state.printer_connected
            && let Some(key) = state.current_printer_profile_key()
        {
            printer_profiles.insert(key, PrinterProfilePrefs::from_state(state));
        }
        Self {
            last_printer,
            design_dpi: state.design_dpi,
            print_quality: state.print_quality,
            tape_width_mm: state.tape_width_mm,
            auto_cut: state.auto_cut,
            cut_mode: state.print_preview.cut_mode,
            margin_preset: state.print_preview.margin,
            custom_margins: state.custom_margins,
            equal_margins: state.equal_margins,
            margin_left_mm: state.margin_left_mm,
            margin_right_mm: state.margin_right_mm,
            font_name: state.font_name.clone(),
            font_margin: state.font_margin,
            format_apply_all: state.format_apply_all,
            snap_enabled: state.snap_enabled,
            snap_increment_mm: state.snap_increment_mm,
            zoom_fit: state.zoom_fit,
            zoom: state.zoom,
            calibration_enabled: state.calibration_enabled,
            calibration_name: state.calibration.name.clone(),
            calibration_offset_mm: state.calibration.offset_mm,
            printer_profiles,
        }
        .sanitized()
    }

    pub fn save(&self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, STORAGE_KEY, self);
    }

    /// Clamp numeric values and validate DPI/tape fields so corrupted storage
    /// can never break startup geometry.
    pub fn sanitized(mut self) -> Self {
        if !matches!(self.design_dpi, 180 | 360) {
            self.design_dpi = 180;
        }
        if ptouch_core::tape::find_tape(self.tape_width_mm, self.design_dpi).is_none() {
            self.tape_width_mm = 12;
        }
        if !self.margin_left_mm.is_finite() {
            self.margin_left_mm = 2.0;
        }
        self.margin_left_mm = self.margin_left_mm.clamp(0.0, 100.0);
        if !self.margin_right_mm.is_finite() {
            self.margin_right_mm = self.margin_left_mm;
        }
        self.margin_right_mm = if self.equal_margins {
            self.margin_left_mm
        } else {
            self.margin_right_mm.clamp(0.0, 100.0)
        };
        if !self.snap_increment_mm.is_finite() {
            self.snap_increment_mm = 0.1;
        }
        self.snap_increment_mm = self.snap_increment_mm.clamp(0.05, 25.0);
        self.font_margin = self.font_margin.min(64);
        if !self.zoom.is_finite() || self.zoom <= 0.0 {
            self.zoom = 1.0;
        }
        self.zoom = self.zoom.clamp(0.05, 20.0);
        if !self.calibration_offset_mm.is_finite() {
            self.calibration_offset_mm = 0.0;
        }
        self.calibration_offset_mm = self.calibration_offset_mm.clamp(-100.0, 100.0);
        for profile in self.printer_profiles.values_mut() {
            *profile = profile.clone().sanitized();
        }
        self
    }

    /// Apply loaded preferences to a freshly initialized [`AppState`].
    ///
    /// Returns `true` when the startup target should be polled immediately
    /// (Bluetooth or Network).
    pub fn apply_to(
        &self,
        state: &mut AppState,
        enable_printer: bool,
        cli_network: Option<IpAddr>,
    ) -> bool {
        let prefs = self.clone().sanitized();

        state.design_dpi = prefs.design_dpi;
        state.print_quality = prefs.print_quality;
        state.tape_width_mm = prefs.tape_width_mm;
        state.update_tape_pixels();
        state.print_preview.cut_mode = prefs.cut_mode;
        state.print_preview.margin = prefs.margin_preset;
        state.custom_margins = prefs.custom_margins;
        state.equal_margins = prefs.equal_margins;
        state.margin_left_mm = prefs.margin_left_mm;
        state.margin_right_mm = prefs.margin_right_mm;
        state.font_margin = prefs.font_margin;
        state.format_apply_all = prefs.format_apply_all;
        state.snap_enabled = prefs.snap_enabled;
        state.snap_increment_mm = prefs.snap_increment_mm;
        state.calibration_enabled = prefs.calibration_enabled;
        state.calibration.name = prefs.calibration_name;
        state.calibration.offset_mm = prefs.calibration_offset_mm;
        state.zoom_fit = prefs.zoom_fit;
        state.zoom = prefs.zoom;
        state.saved_printer_profiles = prefs.printer_profiles;

        let resolved_font = ptouch_render::font::resolve_installed_family(&prefs.font_name)
            .unwrap_or_else(|| prefs.font_name.clone());
        if !resolved_font.is_empty()
            && (state.available_fonts.is_empty()
                || state.available_fonts.iter().any(|f| f == &resolved_font))
        {
            state.font_name = resolved_font;
        } else {
            state.font_name = ptouch_render::font::default_latin_family();
        }

        // Mirror margin preferences onto the initial blank track so track 0
        // and AppState start in sync.
        state.ensure_tracks_nonempty();
        if let Some(track) = state.tracks.get_mut(0) {
            track.custom_margins = state.custom_margins;
            track.equal_margins = state.equal_margins;
            track.margin_left_mm = state.margin_left_mm;
            track.margin_right_mm = state.margin_right_mm;
        }

        state.save_track_baseline();
        let mut auto_poll = false;
        if enable_printer {
            let target = if let Some(ip) = cli_network {
                PrinterTarget::Network(ip.to_string())
            } else {
                prefs.last_printer.clone().into_runtime()
            };
            if cli_network.is_none() {
                state.last_connected_target = Some(target.clone());
            }
            if target.is_bluetooth() {
                state.bluetooth_targets = vec![target.clone()];
                state.auto_cut = false;
                state.printer_status = Some("Connecting...".to_string());
                auto_poll = true;
            } else if target.is_network() {
                state.auto_cut = prefs.auto_cut;
                auto_poll = true;
            } else {
                state.auto_cut = prefs.auto_cut;
            }
            state.printer_target = target;
        } else {
            state.auto_cut = prefs.auto_cut;
        }

        // Keep the fresh startup document marked unmodified so closing an
        // untouched window does not prompt to save.
        state.document_session.reset(&state.document());
        state.mark_all_tracks_dirty();
        auto_poll
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::mpsc;

    #[derive(Default)]
    struct MemStorage(HashMap<String, String>);

    impl eframe::Storage for MemStorage {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }
        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.into(), value);
        }
        fn remove_string(&mut self, key: &str) {
            self.0.remove(key);
        }
        fn flush(&mut self) {}
    }

    #[test]
    fn round_trip_persists_bluetooth_target_dpi_margins_and_ui_settings() {
        let mut storage = MemStorage::default();
        let (tx, _rx) = mpsc::channel();
        let bt = PrinterTarget::Bluetooth {
            name: "PT-E560BT_4402".into(),
            address: "20:70:6A:20:00:00".into(),
        };

        let mut state = AppState {
            printer_cmd_tx: Some(tx),
            printer_target: bt.clone(),
            last_connected_target: Some(bt.clone()),
            design_dpi: 360,
            print_quality: PrintQuality::HighRes,
            tape_width_mm: 24,
            custom_margins: true,
            equal_margins: false,
            margin_left_mm: 3.5,
            margin_right_mm: 5.0,
            font_name: "DejaVuSans".into(),
            format_apply_all: false,
            snap_enabled: true,
            snap_increment_mm: 0.5,
            ..Default::default()
        };
        state.print_preview.cut_mode = CutMode::FullCutEach;
        state.print_preview.margin = MarginPreset::Tight;

        let captured = SessionPrefs::capture(&state, None);
        captured.save(&mut storage);

        let loaded = SessionPrefs::load(Some(&storage));
        assert_eq!(loaded, captured);

        let mut restored = AppState {
            available_fonts: vec!["DejaVuSans".into()],
            ..Default::default()
        };
        let auto_poll = loaded.apply_to(&mut restored, true, None);
        assert!(auto_poll);
        assert_eq!(restored.printer_target, bt);
        assert_eq!(restored.bluetooth_targets, vec![bt]);
        assert_eq!(restored.design_dpi, 360);
        assert_eq!(restored.print_quality, PrintQuality::HighRes);
        assert_eq!(restored.tape_width_mm, 24);
        assert!(restored.custom_margins);
        assert!(!restored.equal_margins);
        assert!((restored.margin_left_mm - 3.5).abs() < 1e-9);
        assert!((restored.margin_right_mm - 5.0).abs() < 1e-9);
        assert!(restored.tracks[0].custom_margins);
        assert!((restored.tracks[0].margin_left_mm - 3.5).abs() < 1e-9);
        assert_eq!(restored.print_preview.cut_mode, CutMode::FullCutEach);
        assert_eq!(restored.print_preview.margin, MarginPreset::Tight);
        assert!(!restored.format_apply_all);
        assert!((restored.snap_increment_mm - 0.5).abs() < 1e-9);
        assert!(restored.zoom_fit);
        assert!(!restored.document_session.is_modified(&restored.document()));
    }

    #[test]
    fn offline_save_preserves_previously_saved_bluetooth_printer() {
        let previous = SessionPrefs {
            last_printer: SavedPrinterTarget::Bluetooth {
                name: "PT-E560BT_4402".into(),
                address: "20:70:6A:20:00:00".into(),
            },
            ..Default::default()
        };
        let offline_state = AppState {
            printer_cmd_tx: None,
            printer_target: PrinterTarget::Usb,
            design_dpi: 360,
            ..Default::default()
        };
        let captured = SessionPrefs::capture(&offline_state, Some(&previous));
        assert_eq!(captured.last_printer, previous.last_printer);
        assert_eq!(captured.design_dpi, 360);
    }

    #[test]
    fn migrates_legacy_wifi_storage_and_sanitizes_invalid_values() {
        let mut storage = MemStorage::default();
        let ip: IpAddr = "192.0.2.10".parse().unwrap();
        eframe::set_value(&mut storage, "wifi_address", &Some(ip));
        eframe::set_value(&mut storage, "wifi_selected", &true);

        let migrated = SessionPrefs::load(Some(&storage));
        assert_eq!(
            migrated.last_printer,
            SavedPrinterTarget::Network("192.0.2.10".into())
        );

        let bad = SessionPrefs {
            design_dpi: 999,
            tape_width_mm: 250,
            margin_left_mm: f64::NAN,
            margin_right_mm: -5.0,
            equal_margins: false,
            snap_increment_mm: 0.0,
            ..Default::default()
        }
        .sanitized();
        assert_eq!(bad.design_dpi, 180);
        assert_eq!(bad.tape_width_mm, 12);
        assert_eq!(bad.margin_left_mm, 2.0);
        assert_eq!(bad.margin_right_mm, 0.0);
        assert_eq!(bad.snap_increment_mm, 0.05);
    }

    #[test]
    fn dpi_rescaling_preserves_physical_zoom_scale_when_not_auto_fit() {
        let mut state = AppState {
            design_dpi: 180,
            zoom_fit: false,
            zoom: 4.0,
            ..Default::default()
        };
        state.set_design_dpi(360);
        assert!((state.zoom - 2.0).abs() < 1e-6);

        state.set_design_dpi(180);
        assert!((state.zoom - 4.0).abs() < 1e-6);

        // When zoom_fit is active, DPI changes leave zoom_fit enabled so the
        // canvas keeps auto-fitting to the viewport.
        state.zoom_fit = true;
        state.zoom = 3.0;
        state.set_design_dpi(360);
        assert!(state.zoom_fit);
        assert!((state.zoom - 3.0).abs() < 1e-6);
    }

    #[test]
    fn tape_height_change_rescales_objects_and_manual_width_proportionally() {
        let mut state = AppState {
            tape_width_mm: 24,
            tape_width_px: 128,
            printer_dpi: 180,
            preview_uses_printer: true,
            manual_width_mm: Some(40.0),
            ..Default::default()
        };
        state.add_text();
        if let Some(ptouch_render::document::LabelElement::Object(obj)) = state.elements.get_mut(0)
        {
            obj.frame.x_mm = 4.0;
            obj.frame.y_mm = 2.0;
            obj.frame.width_mm = 20.0;
            obj.frame.height_mm = 12.0;
            if let ptouch_render::document::ObjectContent::Text { font_size, .. } = &mut obj.content
            {
                *font_size = Some(24.0);
            }
        }
        let old_h = state.printable_height_mm();
        state.tape_width_mm = 12;
        state.tape_width_px = 64;
        let new_h = state.printable_height_mm();
        state.rescale_all_tracks_for_tape_height(old_h, new_h);

        assert!((state.manual_width_mm.unwrap() - 20.0).abs() < 1e-6);
        let obj = state.elements[0].as_object().unwrap();
        assert!((obj.frame.x_mm - 2.0).abs() < 1e-6);
        assert!((obj.frame.y_mm - 1.0).abs() < 1e-6);
        assert!((obj.frame.width_mm - 10.0).abs() < 1e-6);
        assert!((obj.frame.height_mm - 6.0).abs() < 1e-6);
        if let ptouch_render::document::ObjectContent::Text { font_size, .. } = &obj.content {
            assert!((font_size.unwrap() - 12.0).abs() < 1e-4);
        } else {
            panic!("expected text object");
        }
        assert!(state.zoom_fit);
    }

    #[test]
    fn per_printer_profile_restores_high_res_360_dpi_and_cut_mode_on_reconnect() {
        let mut storage = MemStorage::default();
        let (tx, _rx) = mpsc::channel();
        let bt = PrinterTarget::Bluetooth {
            name: "PT-E560BT_4402".into(),
            address: "20:70:6A:20:00:00".into(),
        };
        let mut state = AppState {
            printer_cmd_tx: Some(tx),
            printer_target: bt.clone(),
            printer_connected: true,
            printer_quality_modes: true,
            print_quality: PrintQuality::HighRes,
            ..Default::default()
        };
        state.print_preview.cut_mode = CutMode::HalfCutCoil;
        state.print_preview.margin = MarginPreset::Tight;
        state.remember_current_printer_profile();
        SessionPrefs::capture(&state, None).save(&mut storage);

        let loaded = SessionPrefs::load(Some(&storage));
        let mut fresh = AppState::default();
        loaded.apply_to(&mut fresh, true, None);
        // Simulate a temporary reset to Standard before the printer reconnects.
        fresh.print_quality = PrintQuality::Standard;
        fresh.print_preview.cut_mode = CutMode::FullCutEach;
        fresh.printer_target = bt;
        fresh.restore_printer_profile(true);
        assert_eq!(fresh.print_quality, PrintQuality::HighRes);
        assert_eq!(fresh.print_preview.cut_mode, CutMode::HalfCutCoil);
        assert_eq!(fresh.print_preview.margin, MarginPreset::Tight);
    }

    #[test]
    fn dejavusans_alias_supports_latin_and_blank_text_focuses_editor() {
        assert!(ptouch_render::font::font_supports_latin("DejaVuSans"));
        if let Some(spaced) = ptouch_render::font::list_font_metadata()
            .into_iter()
            .find(|m| m.supports_latin && m.family.contains(' '))
        {
            let spaceless: String = spaced
                .family
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            let resolved = ptouch_render::font::resolve_installed_family(&spaceless)
                .expect("spaceless font alias should resolve to an installed family");
            assert!(ptouch_render::font::font_supports_latin(&resolved));
            assert!(ptouch_render::font::font_supports_latin(&spaceless));
        }
        let mut state = AppState::default();
        state.add_blank_text();
        assert!(state.focus_text_editor);
        assert_eq!(state.active_text_cursor, Some((0, 0, 0)));
        assert_eq!(state.active_preview_sample_text(), None);

        let mut tr = ptouch_render::text::TextRenderer::new();
        let f0 = tr
            .measure_cursor_fraction(
                "Hello",
                &state.font_name,
                ptouch_render::text::TextAlign::Left,
                1.2,
                &[],
                12.0,
                0,
            )
            .unwrap();
        let f3 = tr
            .measure_cursor_fraction(
                "Hello",
                &state.font_name,
                ptouch_render::text::TextAlign::Left,
                1.2,
                &[],
                12.0,
                3,
            )
            .unwrap();
        let f5 = tr
            .measure_cursor_fraction(
                "Hello",
                &state.font_name,
                ptouch_render::text::TextAlign::Left,
                1.2,
                &[],
                12.0,
                5,
            )
            .unwrap();
        assert!(f0.0 < f3.0 && f3.0 < f5.0, "{f0:?} {f3:?} {f5:?}");
    }
}
