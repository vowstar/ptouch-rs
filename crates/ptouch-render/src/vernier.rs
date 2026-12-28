// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Procedural 180-degree reversal Vernier scale calibration strips.
//!
//! Printing two strips (`TopNormal` and `BottomRotated180`) with identical
//! single-label cut margins lets the user measure horizontal margin asymmetry
//! ($m_R - m_L$) directly without a ruler:
//!
//! 1. Hold the Top strip right-side up.
//! 2. Rotate the Bottom strip 180 degrees so its ticks meet the Top strip's
//!    ticks edge-to-edge (all text on the Bottom strip is pre-rotated 180
//!    degrees so it reads right-side up once flipped).
//! 3. Align both left cut edges flush (`< LEFT`).
//! 4. Compare ticks with the **same value** on the two strips. Count short
//!    ticks as half units. Ignore lines that join different values.
//! 5. Choose the closest pair. If adjacent readings look equally good, try
//!    the one nearer zero first and check the result on a sample label.
//!
//! Geometry proof:
//! - Top strip tick $k$: $X_1(k) = m_L + W/2 + k \cdot p_1$ ($p_1 = 3.00\text{ mm}$)
//! - Bottom strip (rotated 180°) tick $k$: $X_2(k) = m_R + W/2 + k \cdot p_2$ ($p_2 = 2.50\text{ mm}$)
//! - Alignment $X_1(k) = X_2(k) \iff m_R - m_L = k \cdot (p_1 - p_2) = k \cdot 0.50\text{ mm}$.
//!
//! Entering reading $k$ sets `offset_mm = k * 0.50`, adding leading blank when
//! $m_R > m_L$ ($k > 0$) or trimming leading blank when $m_L > m_R$ ($k < 0$).

use crate::bitmap::LabelBitmap;

/// Physical horizontal offset (in mm) represented by 1.0 Vernier unit.
pub const VERNIER_MM_PER_UNIT: f64 = 0.5;
/// Minimum Vernier scale reading (unitless).
pub const VERNIER_MIN_UNITS: f64 = -10.0;
/// Maximum Vernier scale reading (unitless).
pub const VERNIER_MAX_UNITS: f64 = 10.0;

const TOP_PITCH_MM: f64 = 3.00;
const BOTTOM_PITCH_MM: f64 = 2.50;
/// Blank margin kept on both ends of the bitmap so even `-10` (-5.0 mm)
/// verification passes `apply_calibration` without clipping ink (accounting for
/// half the width of the `-10` / `+10` labels centered over the outer ticks).
const SIDE_PAD_MM: f64 = 7.5;
const TOTAL_WIDTH_MM: f64 = 20.0 * TOP_PITCH_MM + 2.0 * SIDE_PAD_MM; // 75.0 mm

/// Which strip of the 2-strip Vernier calibration pair to render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VernierStrip {
    /// Held in normal orientation above the seam; ticks touch the bottom edge.
    TopNormal,
    /// Pre-rotated 180 degrees; user rotates the printed label 180 degrees and
    /// places it below the Top strip so its ticks touch the top edge.
    BottomRotated180,
}

impl VernierStrip {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::TopNormal => "Vernier Top Strip",
            Self::BottomRotated180 => "Vernier Bottom Strip (180°)",
        }
    }
}

/// Convert a unitless Vernier reading (`-10.0` .. `+10.0`) to `offset_mm`.
pub fn vernier_units_to_mm(units: f64) -> f64 {
    (units * VERNIER_MM_PER_UNIT * 1000.0).round() / 1000.0
}

/// Convert `offset_mm` to unitless Vernier units.
pub fn mm_to_vernier_units(offset_mm: f64) -> f64 {
    offset_mm / VERNIER_MM_PER_UNIT
}

/// Render one Vernier calibration strip at exact physical dimensions.
///
/// `head_dpi` is the vertical printhead resolution (across tape height, e.g. 180),
/// while `feed_dpi` is the horizontal feed resolution (along tape length, e.g. 180
/// for Standard or 360 for 180×360 High-Res).
pub fn render_vernier_strip(
    strip: VernierStrip,
    height_px: u32,
    head_dpi: u16,
    feed_dpi: u16,
) -> LabelBitmap {
    let h = height_px.max(24);
    let head = head_dpi.max(90);
    let feed = feed_dpi.max(90);
    let w = ((TOTAL_WIDTH_MM * f64::from(feed) / 25.4).round() as u32).max(64);
    let mut bmp = LabelBitmap::new(w, h);

    let x_ratio = ((f64::from(feed) / f64::from(head)).round() as u32).max(1);
    let tick_w = x_ratio;
    let center_x = (w as f64 - 1.0) * 0.5;
    // Scale vertical typography to fit cleanly on any tape width (6 mm .. 36 mm).
    let sy: u32 = if h >= 96 { 2 } else { 1 };
    let sx: u32 = sy * x_ratio;
    let glyph_h = 6 * sy;

    let major_tick_h = ((h as f32 * 0.34).round() as u32).clamp(6, h / 2);
    let minor_tick_h =
        ((h as f32 * 0.20).round() as u32).clamp(4, major_tick_h.saturating_sub(2).max(4));
    let zero_tick_h = ((h as f32 * 0.42).round() as u32).clamp(major_tick_h, h / 2 + 2);

    // Draw ticks in upright viewer orientation first:
    // - TopNormal: ticks touch the BOTTOM edge (y = h - 1).
    // - BottomRotated180: drawn upright with ticks touching the TOP edge (y = 0),
    //   then rotated 180 degrees at the end so flipping the printed strip makes
    //   all text & ticks upright and edge-mating.
    let ticks_at_bottom = matches!(strip, VernierStrip::TopNormal);
    for half_k in -20_i32..=20_i32 {
        let k = f64::from(half_k) * 0.5;
        // Round the separation once. Rounding each absolute position separately
        // can shift an otherwise exact match by one dot at 180 dpi.
        let dots_per_mm = f64::from(feed) / 25.4;
        let top_x = (center_x + k * TOP_PITCH_MM * dots_per_mm).round() as i32;
        let delta = (k * (TOP_PITCH_MM - BOTTOM_PITCH_MM) * dots_per_mm).round() as i32;
        let x_center = match strip {
            VernierStrip::TopNormal => top_x,
            VernierStrip::BottomRotated180 => top_x - delta,
        };
        let is_zero = half_k == 0;
        let is_major = half_k % 2 == 0;
        let tick_h = if is_zero {
            zero_tick_h
        } else if is_major {
            major_tick_h
        } else {
            minor_tick_h
        };
        let width_here = if is_zero { tick_w * 2 } else { tick_w };
        let x0 = x_center - (width_here as i32) / 2;
        let (y0, y1) = if ticks_at_bottom {
            (h.saturating_sub(tick_h), h)
        } else {
            (0, tick_h.min(h))
        };
        fill_rect(&mut bmp, x0, y0 as i32, width_here, y1 - y0);

        // Label every 2 units (-10, -8, ..., 0, ..., +8, +10).
        if half_k % 4 == 0 {
            let unit = half_k / 2;
            let text = if unit > 0 {
                format!("+{unit}")
            } else {
                format!("{unit}")
            };
            let text_w = measure_text(&text, sx);
            let tx = x_center - (text_w as i32) / 2;
            let gap = (2 * sy).max(2);
            let ty = if ticks_at_bottom {
                h.saturating_sub(zero_tick_h + gap + glyph_h) as i32
            } else {
                (zero_tick_h + gap) as i32
            };
            draw_text(&mut bmp, &text, tx, ty, sx, sy);
        }
    }

    // Header / instruction line in the remaining band away from the seam.
    // Kept strictly inside [SIDE_PAD_MM, TOTAL_WIDTH_MM - SIDE_PAD_MM] so both
    // ends retain > 5.0 mm pure blank even after 180-degree rotation.
    let pad_x = (SIDE_PAD_MM * f64::from(feed) / 25.4).ceil() as i32;
    let avail_w = w.saturating_sub(2 * pad_x as u32);
    let header = match strip {
        VernierStrip::TopNormal => "< ALIGN LEFT  TOP  MATCH SAME MARK",
        VernierStrip::BottomRotated180 => "< ALIGN LEFT  BOTTOM (ROTATE 180)",
    };
    let header_sy = if h >= 110 && measure_text(header, 2 * x_ratio) <= avail_w {
        2
    } else {
        1
    };
    let header_sx = header_sy * x_ratio;
    let header_h = 6 * header_sy;
    let enough_room = h >= zero_tick_h + glyph_h + header_h + 10;
    if enough_room {
        let hy = if ticks_at_bottom {
            2_i32
        } else {
            (h.saturating_sub(header_h + 2)) as i32
        };
        draw_text(&mut bmp, header, pad_x, hy, header_sx, header_sy);
    }

    match strip {
        VernierStrip::TopNormal => bmp,
        VernierStrip::BottomRotated180 => rotate_180(&bmp),
    }
}

fn rotate_180(src: &LabelBitmap) -> LabelBitmap {
    let w = src.width();
    let h = src.height();
    let mut dst = LabelBitmap::new(w, h);
    for y in 0..h {
        let dy = h - 1 - y;
        for x in 0..w {
            if src.get_pixel(x, y) {
                dst.set_pixel(w - 1 - x, dy, true);
            }
        }
    }
    dst
}

fn fill_rect(bmp: &mut LabelBitmap, x0: i32, y0: i32, w: u32, h: u32) {
    let bw = bmp.width() as i32;
    let bh = bmp.height() as i32;
    for dy in 0..h as i32 {
        let y = y0 + dy;
        if y < 0 || y >= bh {
            continue;
        }
        for dx in 0..w as i32 {
            let x = x0 + dx;
            if x >= 0 && x < bw {
                bmp.set_pixel(x as u32, y as u32, true);
            }
        }
    }
}

fn measure_text(text: &str, sx: u32) -> u32 {
    let count = text.chars().count() as u32;
    if count == 0 {
        return 0;
    }
    // 4 px glyph + 1 px inter-character spacing.
    (count * 5 - 1) * sx
}

fn draw_text(bmp: &mut LabelBitmap, text: &str, x0: i32, y0: i32, sx: u32, sy: u32) {
    let mut cx = x0;
    for ch in text.chars() {
        let rows = glyph_4x6(ch);
        for (ry, bits) in rows.iter().enumerate() {
            for rx in 0..4_u32 {
                if (bits >> (3 - rx)) & 1 != 0 {
                    fill_rect(
                        bmp,
                        cx + (rx * sx) as i32,
                        y0 + (ry as u32 * sy) as i32,
                        sx,
                        sy,
                    );
                }
            }
        }
        cx += (5 * sx) as i32;
    }
}

/// Crisp 4×6 pixel font for digits, signs, and uppercase header text.
fn glyph_4x6(ch: char) -> [u8; 6] {
    match ch.to_ascii_uppercase() {
        '0' => [0b0110, 0b1001, 0b1011, 0b1101, 0b1001, 0b0110],
        '1' => [0b0010, 0b0110, 0b0010, 0b0010, 0b0010, 0b0111],
        '2' => [0b0110, 0b1001, 0b0010, 0b0100, 0b1000, 0b1111],
        '3' => [0b1110, 0b0001, 0b0110, 0b0001, 0b0001, 0b1110],
        '4' => [0b1001, 0b1001, 0b1111, 0b0001, 0b0001, 0b0001],
        '5' => [0b1111, 0b1000, 0b1110, 0b0001, 0b0001, 0b1110],
        '6' => [0b0111, 0b1000, 0b1110, 0b1001, 0b1001, 0b0110],
        '7' => [0b1111, 0b0001, 0b0010, 0b0100, 0b0100, 0b0100],
        '8' => [0b0110, 0b1001, 0b0110, 0b1001, 0b1001, 0b0110],
        '9' => [0b0110, 0b1001, 0b0111, 0b0001, 0b0001, 0b1110],
        '+' => [0b0000, 0b0100, 0b1110, 0b0100, 0b0000, 0b0000],
        '-' => [0b0000, 0b0000, 0b1110, 0b0000, 0b0000, 0b0000],
        '<' => [0b0001, 0b0010, 0b0100, 0b0100, 0b0010, 0b0001],
        '(' => [0b0010, 0b0100, 0b0100, 0b0100, 0b0100, 0b0010],
        ')' => [0b0100, 0b0010, 0b0010, 0b0010, 0b0010, 0b0100],
        'A' => [0b0110, 0b1001, 0b1001, 0b1111, 0b1001, 0b1001],
        'B' => [0b1110, 0b1001, 0b1110, 0b1001, 0b1001, 0b1110],
        'C' => [0b0111, 0b1000, 0b1000, 0b1000, 0b1000, 0b0111],
        'K' => [0b1001, 0b1010, 0b1100, 0b1010, 0b1001, 0b1001],
        'S' => [0b0111, 0b1000, 0b0110, 0b0001, 0b0001, 0b1110],
        'D' => [0b1110, 0b1001, 0b1001, 0b1001, 0b1001, 0b1110],
        'E' => [0b1111, 0b1000, 0b1110, 0b1000, 0b1000, 0b1111],
        'F' => [0b1111, 0b1000, 0b1110, 0b1000, 0b1000, 0b1000],
        'G' => [0b0111, 0b1000, 0b1011, 0b1001, 0b1001, 0b0110],
        'H' => [0b1001, 0b1001, 0b1111, 0b1001, 0b1001, 0b1001],
        'I' => [0b0111, 0b0010, 0b0010, 0b0010, 0b0010, 0b0111],
        'L' => [0b1000, 0b1000, 0b1000, 0b1000, 0b1000, 0b1111],
        'M' => [0b1001, 0b1111, 0b1111, 0b1001, 0b1001, 0b1001],
        'N' => [0b1001, 0b1101, 0b1111, 0b1011, 0b1001, 0b1001],
        'O' => [0b0110, 0b1001, 0b1001, 0b1001, 0b1001, 0b0110],
        'P' => [0b1110, 0b1001, 0b1110, 0b1000, 0b1000, 0b1000],
        'R' => [0b1110, 0b1001, 0b1110, 0b1010, 0b1001, 0b1001],
        'T' => [0b1111, 0b0100, 0b0100, 0b0100, 0b0100, 0b0100],
        _ => [0; 6],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calibration::apply_calibration;

    /// Simulate physical tape printing with leading margin `m_l_mm` and
    /// trailing margin `m_r_mm`.
    fn simulate_printed_tape(
        bmp: &LabelBitmap,
        feed_dpi: u16,
        m_l_mm: f64,
        m_r_mm: f64,
    ) -> LabelBitmap {
        let lead = (m_l_mm * f64::from(feed_dpi) / 25.4).round() as u32;
        let trail = (m_r_mm * f64::from(feed_dpi) / 25.4).round() as u32;
        let mut tape = LabelBitmap::new(lead + bmp.width() + trail, bmp.height());
        for y in 0..bmp.height() {
            for x in 0..bmp.width() {
                if bmp.get_pixel(x, y) {
                    tape.set_pixel(lead + x, y, true);
                }
            }
        }
        tape
    }

    fn tick_centers_on_row(bmp: &LabelBitmap, y: u32) -> Vec<f64> {
        let mut centers = Vec::new();
        let mut x = 0;
        while x < bmp.width() {
            if bmp.get_pixel(x, y) {
                let start = x;
                while x < bmp.width() && bmp.get_pixel(x, y) {
                    x += 1;
                }
                centers.push((start as f64 + (x - 1) as f64) * 0.5);
            } else {
                x += 1;
            }
        }
        centers
    }

    #[test]
    fn all_same_value_pairs_encode_the_offset_to_the_nearest_dot() {
        for feed in [180, 360] {
            for height in [24, 48, 96, 128] {
                let top = render_vernier_strip(VernierStrip::TopNormal, height, 180, feed);
                let bottom = rotate_180(&render_vernier_strip(
                    VernierStrip::BottomRotated180,
                    height,
                    180,
                    feed,
                ));
                let upper = tick_centers_on_row(&top, height - 1);
                let lower = tick_centers_on_row(&bottom, 0);
                assert_eq!((upper.len(), lower.len()), (41, 41));
                for (i, (a, b)) in upper.iter().zip(lower.iter()).enumerate() {
                    let mm = vernier_units_to_mm((i as f64 - 20.0) / 2.0);
                    assert_eq!(a - b, (mm * f64::from(feed) / 25.4).round());
                }
            }
        }
    }

    #[test]
    fn rotated_vernier_pair_aligns_at_exact_margin_asymmetry_for_both_dpis() {
        for (head_dpi, feed_dpi) in [(180_u16, 180_u16), (180_u16, 360_u16)] {
            let top_bmp = render_vernier_strip(VernierStrip::TopNormal, 128, head_dpi, feed_dpi);
            let bot_bmp =
                render_vernier_strip(VernierStrip::BottomRotated180, 128, head_dpi, feed_dpi);
            assert_eq!(top_bmp.width(), bot_bmp.width());
            assert_eq!(top_bmp.height(), 128);

            // Test positive, zero, and negative margin asymmetries (m_R - m_L).
            for (m_l, m_r) in [
                (2.0, 2.0),  // delta = 0.0 mm -> tick 0.0
                (2.0, 4.0),  // delta = +2.0 mm -> tick +4.0
                (2.0, 3.25), // delta = +1.25 mm -> tick +2.5
                (4.5, 2.0),  // delta = -2.5 mm -> tick -5.0
                (5.0, 1.5),  // delta = -3.5 mm -> tick -7.0
            ] {
                let printed_top = simulate_printed_tape(&top_bmp, feed_dpi, m_l, m_r);
                let printed_bot = simulate_printed_tape(&bot_bmp, feed_dpi, m_l, m_r);
                // User rotates the bottom printed strip 180 degrees and aligns left cut edges.
                let rotated_bot = rotate_180(&printed_bot);

                let top_ticks = tick_centers_on_row(&printed_top, printed_top.height() - 1);
                let bot_ticks = tick_centers_on_row(&rotated_bot, 0);
                assert_eq!(
                    top_ticks.len(),
                    41,
                    "expected 41 half-unit ticks (-10..+10)"
                );
                assert_eq!(bot_ticks.len(), 41);

                // Find the tick index (0..41 -> -10.0..+10.0) with minimum horizontal mismatch.
                let (best_idx, best_err_px) = top_ticks
                    .iter()
                    .zip(bot_ticks.iter())
                    .enumerate()
                    .map(|(i, (tx, bx))| (i, (tx - bx).abs()))
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .unwrap();

                let measured_units = -10.0 + best_idx as f64 * 0.5;
                let expected_units = mm_to_vernier_units(m_r - m_l);
                assert!(
                    (measured_units - expected_units).abs() < 1e-6,
                    "dpi={head_dpi}x{feed_dpi} m_l={m_l} m_r={m_r}: expected {expected_units}, got {measured_units}"
                );
                assert!(
                    best_err_px <= 1.0,
                    "aligned tick should match within <= 1 dot (got {best_err_px:.2} px)"
                );
            }
        }
    }

    #[test]
    fn vernier_strips_support_full_range_negative_and_positive_calibration_verification() {
        for (head_dpi, feed_dpi) in [(180_u16, 180_u16), (180_u16, 360_u16)] {
            for strip in [VernierStrip::TopNormal, VernierStrip::BottomRotated180] {
                let bmp = render_vernier_strip(strip, 128, head_dpi, feed_dpi);
                // Applying -5.0 mm (-10 units) and +5.0 mm (+10 units) must never error.
                assert!(apply_calibration(&bmp, feed_dpi, Some(-5.0)).is_ok());
                assert!(apply_calibration(&bmp, feed_dpi, Some(5.0)).is_ok());
            }
        }
    }
}
