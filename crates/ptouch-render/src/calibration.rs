// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Optional job placement, separate from portable label coordinates.

use crate::{RenderError, Result, bitmap::LabelBitmap};
use serde::{Deserialize, Serialize};

/// A user-measured profile for one printer and print/cut mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrintCalibration {
    pub name: String,
    /// Positive adds leading blank tape; negative removes only leading blank.
    pub offset_mm: f64,
}

impl PrintCalibration {
    pub fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() || self.name.len() > 256 {
            return Err(RenderError::Layout(
                "calibration profile needs a name (up to 256 bytes)".into(),
            ));
        }
        if !self.offset_mm.is_finite() || self.offset_mm.abs() > 100.0 {
            return Err(RenderError::Layout(
                "calibration offset must be between -100 and 100 mm".into(),
            ));
        }
        Ok(())
    }

    pub fn from_toml(text: &str) -> Result<Self> {
        let profile: Self = toml::from_str(text)?;
        profile.validate()?;
        Ok(profile)
    }

    pub fn to_toml(&self) -> Result<String> {
        self.validate()?;
        Ok(toml::to_string(self)?)
    }
}

/// Apply a signed correction after rendering/mirroring, before raster encoding.
/// Default and zero corrections preserve every pixel and the label length.
/// The trailing space stays unchanged; all content moves together.
pub fn apply_calibration(
    bitmap: &LabelBitmap,
    dpi: u16,
    offset_mm: Option<f64>,
) -> Result<LabelBitmap> {
    let Some(offset) = offset_mm else {
        return Ok(bitmap.clone());
    };
    if dpi == 0 || !offset.is_finite() || offset.abs() > 100.0 {
        return Err(RenderError::Layout(
            "calibration needs a valid DPI and an offset between -100 and 100 mm".into(),
        ));
    }
    let dots = (offset * f64::from(dpi) / 25.4).round() as i64;
    if dots == 0 {
        return Ok(bitmap.clone());
    }
    let width = i64::from(bitmap.width()) + dots;
    if width <= 0 || width > 1_000_000 || width as u64 * u64::from(bitmap.height()) > 67_108_864 {
        return Err(RenderError::DimensionMismatch(
            "calibration would create an invalid or excessive label length".into(),
        ));
    }
    if dots < 0 {
        for x in 0..(-dots) as u32 {
            if (0..bitmap.height()).any(|y| bitmap.get_pixel(x, y)) {
                return Err(RenderError::Layout("negative calibration would remove printed content; reduce the correction or add leading space".into()));
            }
        }
    }
    let mut corrected = LabelBitmap::new(width as u32, bitmap.height());
    for x in 0..bitmap.width() {
        let target = i64::from(x) + dots;
        if target >= 0 {
            for y in 0..bitmap.height() {
                if bitmap.get_pixel(x, y) {
                    corrected.set_pixel(target as u32, y, true);
                }
            }
        }
    }
    Ok(corrected)
}

/// Apply a global horizontal centering correction that works on every label
/// regardless of auto-width or custom margin settings and never clips ink.
///
/// - Positive `offset_mm` (`m_R > m_L`): prepends leading blank columns so ink
///   shifts right away from the leading cut.
/// - Negative `offset_mm` (`m_L > m_R`): trims as many blank leading columns as
///   are available without touching ink, and appends any remaining deficit to
///   the trailing (right) edge so physical left and right margins match cleanly.
pub fn apply_centering_calibration(
    bitmap: &LabelBitmap,
    dpi: u16,
    offset_mm: Option<f64>,
) -> Result<LabelBitmap> {
    let Some(offset) = offset_mm else {
        return Ok(bitmap.clone());
    };
    if dpi == 0 || !offset.is_finite() || offset.abs() > 100.0 {
        return Err(RenderError::Layout(
            "calibration needs a valid DPI and an offset between -100 and 100 mm".into(),
        ));
    }
    let dots = (offset * f64::from(dpi) / 25.4).round() as i64;
    if dots == 0 {
        return Ok(bitmap.clone());
    }
    if dots > 0 {
        return apply_calibration(bitmap, dpi, Some(offset));
    }

    let need_neg = (-dots) as u32;
    let mut avail_lead = 0u32;
    while avail_lead < bitmap.width()
        && !(0..bitmap.height()).any(|y| bitmap.get_pixel(avail_lead, y))
    {
        avail_lead += 1;
    }
    let trim_left = need_neg.min(avail_lead);
    let pad_right = need_neg - trim_left;
    let new_width = i64::from(bitmap.width()) - i64::from(trim_left) + i64::from(pad_right);
    if new_width <= 0
        || new_width > 1_000_000
        || new_width as u64 * u64::from(bitmap.height()) > 67_108_864
    {
        return Err(RenderError::DimensionMismatch(
            "calibration would create an invalid or excessive label length".into(),
        ));
    }

    let mut corrected = LabelBitmap::new(new_width as u32, bitmap.height());
    for x in trim_left..bitmap.width() {
        let dst_x = x - trim_left;
        for y in 0..bitmap.height() {
            if bitmap.get_pixel(x, y) {
                corrected.set_pixel(dst_x, y, true);
            }
        }
    }
    Ok(corrected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_corrections_preserve_ink_and_trailing_space_at_both_dpis() {
        for dpi in [180, 360] {
            let mut original = LabelBitmap::new(80, 16);
            original.set_pixel(30, 5, true);
            original.set_pixel(50, 6, true);
            for mm in [None, Some(0.0), Some(1.0), Some(-1.0)] {
                let dots = (mm.unwrap_or(0.0) * f64::from(dpi) / 25.4).round() as i64;
                let out = apply_calibration(&original, dpi, mm).unwrap();
                assert_eq!(out.width() as i64, 80 + dots);
                assert!(out.get_pixel((30 + dots) as u32, 5));
                assert!(out.get_pixel((50 + dots) as u32, 6));
                if dots == 0 {
                    assert_eq!(out.data(), original.data());
                }
            }
            assert!(apply_calibration(&original, dpi, Some(-10.0)).is_err());
        }
    }

    #[test]
    fn negative_correction_never_discards_ink() {
        let mut original = LabelBitmap::new(80, 16);
        original.set_pixel(5, 3, true);
        assert!(apply_calibration(&original, 180, Some(-1.0)).is_err());
        assert!(apply_calibration(&original.mirrored(true, false), 180, Some(-1.0)).is_ok());
    }

    #[test]
    fn profiles_validate_round_trip_and_reject_invalid_values() {
        let profile = PrintCalibration {
            name: "Desk PT-18R / no cut".into(),
            offset_mm: -0.4,
        };
        assert_eq!(
            PrintCalibration::from_toml(&profile.to_toml().unwrap()).unwrap(),
            profile
        );
        for value in [f64::NAN, f64::INFINITY, 100.1] {
            assert!(
                PrintCalibration {
                    name: "Desk".into(),
                    offset_mm: value
                }
                .validate()
                .is_err()
            );
        }
        assert!(PrintCalibration::from_toml("name = ''\noffset_mm = 1").is_err());
    }

    #[test]
    fn global_centering_calibration_never_clips_ink_and_preserves_symmetry() {
        for dpi in [180_u16, 360_u16] {
            let mm_to_dots = |mm: f64| (mm * f64::from(dpi) / 25.4).round() as u32;
            let shift_dots = mm_to_dots(1.0);

            // Case 1: tight auto-width label (ink right at x = 0).
            let mut tight = LabelBitmap::new(80, 16);
            tight.set_pixel(0, 4, true);
            tight.set_pixel(79, 4, true);
            let out = apply_centering_calibration(&tight, dpi, Some(-1.0)).unwrap();
            assert_eq!(out.width(), 80 + shift_dots);
            assert!(out.get_pixel(0, 4));
            assert!(out.get_pixel(79, 4));
            // Trailing padding added equals full shift_dots.
            assert!(!(80..out.width()).any(|x| out.get_pixel(x, 4)));

            // Case 2: partial leading blank (3 px < shift_dots): trims 3 px left, pads rest right.
            let mut partial = LabelBitmap::new(80, 16);
            partial.set_pixel(3, 4, true);
            partial.set_pixel(76, 4, true);
            let out = apply_centering_calibration(&partial, dpi, Some(-1.0)).unwrap();
            let expected_trim = 3_u32.min(shift_dots);
            let expected_pad = shift_dots - expected_trim;
            assert_eq!(out.width(), 80 - expected_trim + expected_pad);
            assert!(out.get_pixel(3 - expected_trim, 4));
            assert!(out.get_pixel(76 - expected_trim, 4));

            // Case 3: ample leading blank (30 px > shift_dots): trims only left, zero right pad.
            let mut ample = LabelBitmap::new(100, 16);
            ample.set_pixel(30, 4, true);
            let out = apply_centering_calibration(&ample, dpi, Some(-1.0)).unwrap();
            assert_eq!(out.width(), 100 - shift_dots);
            assert!(out.get_pixel(30 - shift_dots, 4));

            // Case 4: positive offset adds leading blank identically to apply_calibration.
            let pos = apply_centering_calibration(&tight, dpi, Some(1.0)).unwrap();
            assert_eq!(
                pos.data(),
                apply_calibration(&tight, dpi, Some(1.0)).unwrap().data()
            );
        }
    }
}
