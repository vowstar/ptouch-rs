// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>
// SPDX-FileCopyrightText: Dominic Radermacher and the ptouch-print contributors
//
// Portions derived from ptouch-print, licensed GPL-3.0-or-later:
// https://git.familie-radermacher.ch/linux/ptouch-print.git

//! Protocol command construction for Brother P-Touch printers.
//!
//! All functions in this module are pure -- they construct command byte
//! sequences as `Vec<u8>` without performing any I/O. The transport layer
//! is responsible for sending these commands to the printer.

use serde::{Deserialize, Serialize};

use crate::device::DeviceFlags;

/// Print quality mode.
///
/// On 360 dpi printers the head resolution is fixed at 360 dpi across the
/// tape, but the feed resolution along the tape can be doubled (high
/// resolution, 360x720) or halved (draft, 360x180). Physical label length
/// is preserved by duplicating or dropping raster lines.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrintQuality {
    /// Normal 1:1 printing (e.g. 360x360 dpi).
    #[default]
    Standard,
    /// High resolution: double feed resolution (e.g. 360x720 dpi).
    /// Requires laminated TZe or HG tape.
    HighRes,
    /// Draft / high speed: half feed resolution (e.g. 360x180 dpi).
    Draft,
}

/// Construct the initialization sequence.
///
/// Sends 100 zero bytes followed by the ESC @ (initialize) command.
/// This resets the printer to a known state.
pub fn cmd_init() -> Vec<u8> {
    let mut buf = vec![0u8; 100];
    buf.push(0x1B); // ESC
    buf.push(0x40); // @
    buf
}

/// Construct the 200-byte invalidate + initialize sequence required by the
/// Brother PT-E310BT / E510 / E560BT Raster Command Reference (§2.1 & §5).
pub fn cmd_init_e560bt() -> Vec<u8> {
    let mut buf = vec![0u8; 200];
    buf.push(0x1B); // ESC
    buf.push(0x40); // @
    buf
}

/// Reset the dynamic command mode back to default (`ESC i a 0xFF`), sent at
/// the end of a PT-E560BT job per Brother Raster Command Reference §2.2.3
/// (item 17) & §5 (`ESC i a`).
pub fn cmd_reset_command_mode() -> Vec<u8> {
    vec![0x1B, 0x69, 0x61, 0xFF]
}

/// Disable concurrent printing (`ESC i p 0x01`, buffered printing mode) per
/// Brother PT-E560BT Raster Command Reference §2.1 & §5 (`ESC i p`).
pub fn cmd_buffered_printing() -> Vec<u8> {
    vec![0x1B, 0x69, 0x70, 0x01]
}

/// Specify monochrome print line control (`ESC i L 00 01 01`) per Brother
/// PT-E560BT Raster Command Reference §2.1 & §5 (`ESC i L`).
pub fn cmd_print_line_control_mono() -> Vec<u8> {
    vec![0x1B, 0x69, 0x4C, 0x00, 0x01, 0x01]
}

/// Specify black monochrome color information (`ESC i C 01 FF FF FF`) per
/// Brother PT-E560BT Raster Command Reference §2.1 & §5 (`ESC i C`).
pub fn cmd_color_black() -> Vec<u8> {
    vec![0x1B, 0x69, 0x43, 0x01, 0xFF, 0xFF, 0xFF]
}

/// Construct the status request command.
///
/// Sends ESC i S to request a 32-byte status packet from the printer.
pub fn cmd_status_request() -> Vec<u8> {
    vec![0x1B, 0x69, 0x53]
}

/// Construct the automatic status notification command.
///
/// Brother encodes notification as zero and suppression as one. Keeping
/// notifications enabled lets the transport observe the printer's phase
/// changes without guessing from USB transfer completion or sleeping for a
/// model-specific amount of time.
pub fn cmd_auto_status_notification(enabled: bool) -> Vec<u8> {
    vec![0x1B, 0x69, 0x21, if enabled { 0x00 } else { 0x01 }]
}

/// Construct the raster start command.
///
/// For devices with FLAG_P700_INIT, uses "ESC i a 0x01" (switch to raster mode).
/// For other devices, uses "ESC i R 0x01" (standard raster start).
pub fn cmd_raster_start(flags: DeviceFlags) -> Vec<u8> {
    if flags.contains(DeviceFlags::P700_INIT) {
        vec![0x1B, 0x69, 0x61, 0x01]
    } else {
        vec![0x1B, 0x69, 0x52, 0x01]
    }
}

/// Construct the PackBits compression enable command.
///
/// Sends M 0x02 to enable PackBits compression for raster data.
pub fn cmd_enable_packbits() -> Vec<u8> {
    vec![0x4D, 0x02]
}

/// Construct a line feed command.
///
/// Sends 0x5A to advance one raster line without printing.
pub fn cmd_line_feed() -> Vec<u8> {
    vec![0x5A]
}

/// Construct a form feed command.
///
/// Sends 0x0C to end the current page.
pub fn cmd_form_feed() -> Vec<u8> {
    vec![0x0C]
}

/// Construct the finalize (end of print) command.
///
/// HOST_CUT_MODE (E560BT) Mode 1 batch semantics: intermediate rows of a
/// chained batch finalize with 0x0C ("print command" for pages other than
/// the last — the page prints when the next one arrives, manual §6.4, and
/// no end-of-page cut fires), while the last row finalizes with 0x1A whose
/// end-of-page processing feeds and fully cuts, severing the finished coil
/// from the machine. Single-label jobs are never chained, so they keep the
/// verified 1A stream. Legacy D460BT chained pages send 0x0C (form feed);
/// everything else uses 0x1A (eject + cut).
pub fn cmd_finalize(chain_print: bool, flags: DeviceFlags) -> Vec<u8> {
    // HOST_CUT_MODE (E560BT): 0C for intermediate chained rows, 1A for the
    // last row / single labels. Earlier experiments (hardware-verified
    // 2026-12-19) showed a 0C-finalized page prints when the next page
    // arrives, and that an always-1A batch fires the end-of-page cut after
    // every row (separately cut labels).
    if flags.contains(DeviceFlags::HOST_CUT_MODE) {
        return if chain_print { vec![0x0C] } else { vec![0x1A] };
    }
    if chain_print && !flags.contains(DeviceFlags::D460BT_MAGIC) {
        vec![0x0C]
    } else {
        vec![0x1A]
    }
}

/// Construct the info command (ESC i z).
///
/// Sets media width and raster line count. Used by devices with
/// FLAG_USE_INFO_CMD.
///
/// Format: ESC i z 0x00 0x00 <width_mm> 0x00
///         <raster_lines as 4 LE bytes> <n9> 0x00
///
/// For D460BT devices, n9 is set to 0x02 to feed the last label properly.
/// The PT-E550W and Bluetooth PT-P710BT set n1 to 0x84 for tape width validation
/// and printer recovery.
pub fn cmd_info(media_width: u8, raster_lines: u32, flags: DeviceFlags) -> Vec<u8> {
    let mut buf = vec![0x1B, 0x69, 0x7A]; // ESC i z
    buf.push(if flags.uses_tze_page_settings() {
        0x84
    } else {
        0x00
    });
    buf.push(0x00); // n2: media type
    buf.push(media_width); // n3: media width
    buf.push(0x00); // n4
    buf.push((raster_lines & 0xFF) as u8); // n5: raster lines (LE)
    buf.push(((raster_lines >> 8) & 0xFF) as u8);
    buf.push(((raster_lines >> 16) & 0xFF) as u8);
    buf.push(((raster_lines >> 24) & 0xFF) as u8);
    // n9: D460BT feed control (0x02 to feed last label properly)
    buf.push(if flags.contains(DeviceFlags::D460BT_MAGIC) {
        0x02
    } else {
        0x00
    });
    buf.push(0x00); // n10
    buf
}

/// Construct the pre-cut on/off command.
///
/// Sends ESC i M followed by 0x40 (auto-cut on) or 0x00 (auto-cut off).
pub fn cmd_precut(enabled: bool) -> Vec<u8> {
    vec![0x1B, 0x69, 0x4D, if enabled { 0x40 } else { 0x00 }]
}

/// Construct the legacy print information command (ESC i c).
///
/// Used by the PT-9500PC generation of 360 dpi printers.
/// Byte values are verified with those the Windows driver sends.
/// The byte format is almost the same as ESC i z command documented for the PT-P900 series:
///
/// ESC i c {n1} {n2} {n3} {n4} {n5}
/// {n1}:   Valid flag: Specifies which values are valid
///         #define PI_KIND 0x02 // Media type
///         #define PI_WIDTH 0x04 // Media width
///         #define PI_LENGTH 0x08 // Media length
///         #define PI_QUALITY 0x40 // Priority given to print quality (Not used)
///         #define PI_RECOVER 0x80 // Printer recovery always on
/// {n2}:   Media type
///         Laminated/Non-laminated tape: 00h
///         High Grade tape: 09h (required for high-resolution and draft printing)
/// {n3}:   Media width (mm)
/// {n4}:   Media length (mm)
/// {n5}:   Unknown / Undocumented, Windows driver sets it to 0x01 only for high-res printing
pub fn cmd_legacy_info(media_width: u8, quality: PrintQuality) -> Vec<u8> {
    match quality {
        PrintQuality::Draft => vec![0x1B, 0x69, 0x63, 0x86, 0x09, media_width, 0x00, 0x00],
        PrintQuality::Standard => vec![0x1B, 0x69, 0x63, 0x84, 0x00, media_width, 0x00, 0x00],
        PrintQuality::HighRes => vec![0x1B, 0x69, 0x63, 0x86, 0x09, media_width, 0x00, 0x01],
    }
}

/// Construct the advanced mode command (ESC i K)
///
/// Bit 0 selects draft (high speed) printing per the Brother PT-P900 raster reference.
/// Bit 2 enables half-cut for printers with that feature (default true when this command isn't sent)
/// Bit 3 enables cut at the end of the print (default true when this command isn't sent)
/// Bit 4 enables special tape mode (all cuts are disable)
/// Bit 6 selects high-resolution mode
pub fn cmd_advanced_mode(
    quality: PrintQuality,
    special_tape: bool,
    cut_at_end: bool,
    half_cut: bool,
) -> Vec<u8> {
    let flags = ((quality == PrintQuality::HighRes) as u8) << 6
        | (special_tape as u8) << 4
        | (cut_at_end as u8) << 3
        | (half_cut as u8) << 2
        | ((quality == PrintQuality::Draft) as u8);
    vec![0x1B, 0x69, 0x4B, flags]
}

/// Trailing margin in dots for HOST_CUT_MODE devices: the gap between the
/// end of the print area and the cut line (manual §5 "ESC i d Specify
/// margin amount"). Brother documents a 14-dot (2 mm @ 180 dpi) minimum
/// (§2.3.3); the legacy upstream value of 1 dot yields zero trailing
/// margin. 24 dots ≈ 3.4 mm — a readable gap after the text before the
/// cutter engages.
pub(crate) const HOST_CUT_TRAILING_MARGIN_DOTS: u16 = 24;

/// Construct the D460BT magic initialization command.
///
/// Sends ESC i d followed by 4 parameter bytes:
///   n1/n2: margin amount in dots as LE u16 (gap between print-area end
///          and cut line; 0x0001 = minimal margin, legacy upstream value)
///   n3: must be 0x4D or the print gets corrupted
///   n4: reserved (0x00)
pub fn cmd_d460bt_magic(margin_dots: u16) -> Vec<u8> {
    vec![
        0x1B,
        0x69,
        0x64,
        (margin_dots & 0xFF) as u8,
        (margin_dots >> 8) as u8,
        0x4D,
        0x00,
    ]
}

/// Construct the D460BT chain print command.
///
/// Sends ESC i K 0x00 0x00.
/// The trailing 0x00 is a required NUL terminator.
pub fn cmd_d460bt_chain() -> Vec<u8> {
    vec![0x1B, 0x69, 0x4B, 0x00, 0x00]
}

/// Construct a raster data command without PackBits compression.
///
/// Format: G <length as 2 LE bytes> <data>
pub fn cmd_send_raster(data: &[u8]) -> Vec<u8> {
    let len = data.len() as u16;
    let mut buf = Vec::with_capacity(3 + data.len());
    buf.push(0x47); // G
    buf.push((len & 0xFF) as u8);
    buf.push((len >> 8) as u8);
    buf.extend_from_slice(data);
    buf
}

/// Construct a raster data command with PackBits "fake" compression.
///
/// The PackBits variant wraps the data with a header byte that indicates
/// the run length. For our purposes, we send uncompressed data with the
/// PackBits framing: G <total_len as 2 LE bytes> <(data.len()-1) as u8> <data>.
///
/// This is a "fake" PackBits encoding where the entire line is sent as a
/// single literal run.
pub fn cmd_send_raster_packbits(data: &[u8]) -> Vec<u8> {
    if data.is_empty() {
        return cmd_send_raster(data);
    }
    // PackBits literal run: control byte = (count - 1) for literal run
    let control_byte = (data.len() - 1) as u8;
    let total_len = (1 + data.len()) as u16;
    let mut buf = Vec::with_capacity(3 + 1 + data.len());
    buf.push(0x47); // G
    buf.push((total_len & 0xFF) as u8);
    buf.push((total_len >> 8) as u8);
    buf.push(control_byte);
    buf.extend_from_slice(data);
    buf
}

/// Encode one raster line using Brother TIFF PackBits RLE compression
/// (PT-E310BT/E510/E560BT Raster Command Reference §5 "M Select compression mode").
///
/// Runs of 2..=128 identical bytes emit `(1 - len) as i8 as u8` followed by the
/// repeated byte; literal runs of 1..=128 bytes emit `(len - 1) as u8` followed
/// by the bytes. If the encoded output exceeds `data.len()`, falls back to a
/// single literal run (`[data.len() - 1, data...]`, `data.len() + 1` bytes).
pub fn cmd_send_raster_tiff_rle(data: &[u8]) -> Vec<u8> {
    if data.is_empty() {
        return cmd_send_raster(data);
    }
    let mut encoded = Vec::with_capacity(data.len() + 2);
    let mut i = 0;
    while i < data.len() {
        let mut run = 1;
        while i + run < data.len() && run < 128 && data[i + run] == data[i] {
            run += 1;
        }
        if run >= 2 {
            encoded.push((1_i16 - run as i16) as i8 as u8);
            encoded.push(data[i]);
            i += run;
        } else {
            let start = i;
            i += 1;
            while i < data.len() && (i - start) < 128 {
                if i + 1 < data.len() && data[i] == data[i + 1] {
                    break;
                }
                i += 1;
            }
            let lit_len = i - start;
            encoded.push((lit_len - 1) as u8);
            encoded.extend_from_slice(&data[start..i]);
        }
    }
    if encoded.len() > data.len() {
        return cmd_send_raster_packbits(data);
    }
    let total_len = encoded.len() as u16;
    let mut buf = Vec::with_capacity(3 + encoded.len());
    buf.push(0x47); // G
    buf.push((total_len & 0xFF) as u8);
    buf.push((total_len >> 8) as u8);
    buf.extend_from_slice(&encoded);
    buf
}

/// Construct the page flags / margin command.
///
/// Sends ESC i d followed by 2 bytes for the margin value (little-endian).
pub fn cmd_page_flags(margin: u16) -> Vec<u8> {
    vec![
        0x1B,
        0x69,
        0x64,
        (margin & 0xFF) as u8,
        ((margin >> 8) & 0xFF) as u8,
    ]
}

/// Create a blank raster line of the given width in pixels.
///
/// Returns a zeroed byte buffer of length `ceil(max_px / 8)`.
pub fn rasterline_blank(max_px: u16) -> Vec<u8> {
    vec![0u8; (max_px as usize).div_ceil(8)]
}

/// Host-selected finishing / cutting mode for printers with `HOST_CUT_MODE`
/// (such as PT-E560BT) or multi-label print jobs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CutMode {
    /// Mode 1: half-cut between labels, single full cut after the last label.
    HalfCutCoil,
    /// Mode 2: full cut after every label.
    FullCutEach,
    /// Mode 3: continuous strip with no half-cuts between labels and one full cut at the end.
    #[default]
    ContinuousStrip,
    /// Special tape / no cutting: disables both half-cuts and full cuts (scissors required).
    NoCut,
}

/// Options for building a print job command stream.
#[derive(Debug, Clone, Copy, Default)]
pub struct JobOptions {
    /// Media width in mm from the printer status (used by the info command).
    pub media_width: u8,
    /// Chain print: skip the final feed and cut.
    pub chain_print: bool,
    /// Request the precut command (only sent if the device supports it).
    pub precut: bool,
    /// Request half cuts on TZe page or host-controlled devices. Unavailable on
    /// fabric iron-on, heat shrink and non-laminated tapes (Brother manual).
    pub half_cut: bool,
    /// Special tape mode: disables all cutting (ESC i K bit 4). Use for
    /// tapes that must be cut with scissors instead of the cutter.
    pub special_tape: bool,
    /// Host cutting mode for `HOST_CUT_MODE` devices (PT-E560BT).
    pub cut_mode: CutMode,
    /// Optional trailing margin override in dots for `HOST_CUT_MODE` devices
    /// (`None` uses the default `HOST_CUT_TRAILING_MARGIN_DOTS` = 24 dots ≈ 3.4 mm).
    pub trailing_margin_dots: Option<u16>,
    /// Print quality (only acted on if the device supports it).
    pub quality: PrintQuality,
}

/// Build the complete command stream for one print job.
///
/// Returns the commands in send order, one chunk per USB transfer. Keeping
/// the chunks separate preserves the transfer timing of the original
/// per-command sends (a single huge transfer could stall on the printer's
/// internal buffer).
///
/// Sequence: rasterstart -> info -> d460bt_magic -> precut ->
/// d460bt_chain -> packbits -> raster lines -> finalize
///
/// The compression select (M) is the last control code before the raster
/// data, as specified by the Brother raster command references (e.g.
/// PT-P900 reference, section 2.2.3). Printers that boot in ESC/P mode
/// (PT-9700PC) lock up when M arrives before the raster mode switch.
pub fn build_print_job(lines: &[Vec<u8>], flags: DeviceFlags, opts: &JobOptions) -> Vec<Vec<u8>> {
    build_print_page(lines, flags, opts, false)
}

pub(crate) fn build_print_page(
    lines: &[Vec<u8>],
    flags: DeviceFlags,
    opts: &JobOptions,
    next_page: bool,
) -> Vec<Vec<u8>> {
    let use_packbits = flags.contains(DeviceFlags::RASTER_PACKBITS);
    let is_d460bt = flags.contains(DeviceFlags::D460BT_MAGIC);

    // Quality modes change the feed resolution along the tape.
    // - LEGACY_HIRES (PT-9500PC/9700PC): duplicates or drops 1:1 raster lines.
    // - HOST_CUT_MODE (PT-E560BT): supports 180x360 DPI High-Res via ESC i K
    //   bit 6 (0x40); callers supply genuine 360-DPI horizontal columns directly
    //   (repeat = 1) and trailing margin dots double to keep physical length.
    let legacy_hires = flags.contains(DeviceFlags::LEGACY_HIRES);
    let host_hires = flags.contains(DeviceFlags::HOST_CUT_MODE);
    let quality = if legacy_hires {
        opts.quality
    } else if host_hires {
        match opts.quality {
            PrintQuality::HighRes => PrintQuality::HighRes,
            PrintQuality::Standard | PrintQuality::Draft => PrintQuality::Standard,
        }
    } else {
        PrintQuality::Standard
    };
    let (repeat, step) = if legacy_hires {
        match quality {
            PrintQuality::Standard => (1, 1),
            PrintQuality::HighRes => (2, 1),
            PrintQuality::Draft => (1, 2),
        }
    } else {
        (1, 1)
    };
    let selected: Vec<&Vec<u8>> = lines.iter().step_by(step).collect();
    let tze_page = flags.uses_tze_page_settings();
    let line_count = (selected.len() * repeat).max(if tze_page { 31 } else { 0 }) as u32;

    let mut job: Vec<Vec<u8>> = Vec::with_capacity(selected.len() * repeat + 8);

    job.push(cmd_raster_start(flags));
    let e310_batch = flags.contains(DeviceFlags::E310BT_MULTIPAGE);
    if e310_batch
        || flags.contains(DeviceFlags::P710BT_RASTER)
        || flags.contains(DeviceFlags::HOST_CUT_MODE)
    {
        job.push(cmd_auto_status_notification(true));
    }

    // The standard quality path stays byte identical to the verified
    // stream; quality commands are only sent when a non-default mode is
    // requested on a device that supports it.
    if flags.contains(DeviceFlags::LEGACY_HIRES) && quality != PrintQuality::Standard {
        job.push(cmd_legacy_info(opts.media_width, quality));
        job.push(cmd_advanced_mode(quality, false, true, true));
    }

    let effective_cut_mode = if opts.special_tape {
        CutMode::NoCut
    } else if opts.half_cut && opts.cut_mode == CutMode::ContinuousStrip {
        CutMode::HalfCutCoil
    } else {
        opts.cut_mode
    };
    let is_host_cut = flags.contains(DeviceFlags::HOST_CUT_MODE);
    let effective_chain = opts.chain_print;

    if flags.contains(DeviceFlags::USE_INFO_CMD) {
        let mut info = cmd_info(opts.media_width, line_count, flags);
        // PT-E310BT Raster Command Reference, ESC i z: first page 0,
        // intermediate pages 1, final page 2. Only the last page ejects.
        if e310_batch {
            info[3] = 0x84;
            info[11] = if effective_chain {
                u8::from(next_page)
            } else {
                2
            };
        } else if tze_page {
            info[11] = u8::from(next_page);
        }
        // HOST_CUT_MODE (PT-E560BT Raster Command Reference §5 ESC i z):
        // - High-Res (180×360) requires n1 valid flags 0x06 (Media type + Media
        //   width) and n2 = 0x09 (Laminated tape, High-resolution printing).
        // - Intermediate pages in multi-page batches declare n9 = 1 ("other
        //   pages") and finalize with 0x0C; only the last page sends n9 = 2
        //   and 0x1A.
        if is_host_cut {
            if quality == PrintQuality::HighRes {
                info[3] = 0x06;
                info[4] = 0x09;
            }
            if effective_chain {
                info[11] = 1;
            }
        }
        job.push(info);
    }

    if is_d460bt && !is_host_cut {
        job.push(cmd_d460bt_magic(1));
    }

    if is_host_cut {
        let no_cut = effective_cut_mode == CutMode::NoCut;
        let half_cut = matches!(
            effective_cut_mode,
            CutMode::HalfCutCoil | CutMode::FullCutEach
        );
        // Mode 2 (FullCutEach): auto-cut ON on every page (intermediate + final)
        // while keeping n9 = 1 + 0x0C on intermediate pages per Brother §6.4 and
        // hardware-verified Mode 2 DOE.
        let m_byte = if !no_cut && (!effective_chain || effective_cut_mode == CutMode::FullCutEach)
        {
            0x40
        } else {
            0x00
        };
        job.push(vec![0x1b, 0x69, 0x4d, m_byte]);
        if !no_cut {
            let a_byte = match effective_cut_mode {
                CutMode::ContinuousStrip => 0x00,
                _ => 0x01,
            };
            job.push(vec![0x1b, 0x69, 0x41, a_byte]);
        }
        let k_byte = ((quality == PrintQuality::HighRes) as u8) << 6
            | (no_cut as u8) << 4
            | 1 << 3
            | (half_cut as u8) << 2
            | ((quality == PrintQuality::Draft) as u8);
        job.push(vec![0x1b, 0x69, 0x4b, k_byte]);

        // Official PT-E560BT order (manual §2.1 & §2.2.3):
        // ESC i p 01 (buffered printing), ESC i L 00 01 01 (monochrome),
        // ESC i C 01 FF FF FF (black), ESC i d margin, M 02 (TIFF PackBits
        // compression — compresses high-res rasters 3-6x and legally enables
        // 0x5A zero-raster lines).
        job.push(cmd_buffered_printing());
        job.push(cmd_print_line_control_mono());
        job.push(cmd_color_black());
        let base_margin = opts
            .trailing_margin_dots
            .unwrap_or(HOST_CUT_TRAILING_MARGIN_DOTS);
        let margin_dots = if host_hires && quality == PrintQuality::HighRes {
            base_margin.saturating_mul(2)
        } else {
            base_margin
        };
        job.push(cmd_page_flags(margin_dots));
        job.push(cmd_enable_packbits());
    }

    if e310_batch || tze_page {
        job.push(cmd_precut(opts.precut && !opts.special_tape));
        if e310_batch || flags.contains(DeviceFlags::E550W_RASTER) {
            job.push(vec![0x1b, 0x69, 0x41, 1]); // Cut each label when enabled.
        }
        job.push(cmd_advanced_mode(
            PrintQuality::Standard,
            opts.special_tape,
            !opts.chain_print,
            opts.half_cut && !opts.special_tape,
        ));
        if e310_batch {
            // Keep the one-dot margin and uncompressed raster after ESC i K.
            job.push(cmd_page_flags(1));
            job.push(vec![0x4d, 0x00]); // M 00: no compression.
        } else {
            job.push(cmd_page_flags(14)); // 180 dpi minimum feed margin.
        }
    } else if flags.contains(DeviceFlags::HAS_PRECUT) && opts.precut {
        job.push(cmd_precut(true));
    }

    if is_d460bt && opts.chain_print && !is_host_cut {
        // HOST_CUT_MODE devices set chain state through ESC i K in the block
        // above; this legacy command would re-send ESC i K 00 00 and clear
        // the half-cut bit.
        job.push(cmd_d460bt_chain());
    }

    if use_packbits && !is_host_cut {
        job.push(cmd_enable_packbits());
    }

    for line in selected {
        for _ in 0..repeat {
            if rasterline_is_blank(line) {
                job.push(cmd_line_feed());
            } else if is_host_cut {
                job.push(cmd_send_raster_tiff_rle(line));
            } else if use_packbits {
                job.push(cmd_send_raster_packbits(line));
            } else {
                job.push(cmd_send_raster(line));
            }
        }
    }

    if tze_page {
        for _ in lines.len()..31 {
            job.push(cmd_line_feed());
        }
    }
    job.push(cmd_finalize(effective_chain, flags));

    job
}

/// Check if a raster line is entirely blank (all zeros).
pub fn rasterline_is_blank(line: &[u8]) -> bool {
    line.iter().all(|&b| b == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn e560bt_high_res_sets_esc_i_k_bit6_and_doubles_trailing_margin_dots() {
        let flags = crate::device::PT_E560BT.flags;
        let lines = vec![vec![0xff; 16]; 100];
        let std_job = build_print_job(
            &lines,
            flags,
            &JobOptions {
                media_width: 24,
                cut_mode: CutMode::HalfCutCoil,
                trailing_margin_dots: Some(24),
                quality: PrintQuality::Standard,
                ..Default::default()
            },
        );
        let hires_job = build_print_job(
            &lines,
            flags,
            &JobOptions {
                media_width: 24,
                cut_mode: CutMode::HalfCutCoil,
                trailing_margin_dots: Some(24),
                quality: PrintQuality::HighRes,
                ..Default::default()
            },
        );
        // Standard: ESC i z n1=0x00 n2=0x00, ESC i K = 0x0C, margin = 24 dots, M 0x02 TIFF.
        assert!(std_job.contains(&vec![0x1b, 0x69, 0x4b, 0x0c]));
        assert!(std_job.contains(&vec![0x1b, 0x69, 0x64, 24, 0]));
        assert!(std_job.contains(&vec![0x4d, 0x02]));
        let std_info = std_job
            .iter()
            .find(|c| c.starts_with(&[0x1b, 0x69, 0x7a]))
            .unwrap();
        assert_eq!((std_info[3], std_info[4]), (0x00, 0x00));

        // High-Res (180x360): ESC i z n1=0x06 n2=0x09 (manual p. 37),
        // ESC i K = 0x4C (+ bit 6 = 0x40), margin = 48 dots (0x30), M 0x02 TIFF.
        assert!(hires_job.contains(&vec![0x1b, 0x69, 0x4b, 0x4c]));
        assert!(hires_job.contains(&vec![0x1b, 0x69, 0x64, 48, 0]));
        assert!(hires_job.contains(&vec![0x4d, 0x02]));
        let hires_info = hires_job
            .iter()
            .find(|c| c.starts_with(&[0x1b, 0x69, 0x7a]))
            .unwrap();
        assert_eq!((hires_info[3], hires_info[4]), (0x06, 0x09));

        // High-Res preserves genuine caller raster lines (no naive 2x duplication)
        // and compresses solid 16-byte runs via TIFF PackBits RLE (5 bytes vs 19).
        let hires_rasters: Vec<&Vec<u8>> = hires_job
            .iter()
            .filter(|c| c.first() == Some(&0x47))
            .collect();
        assert_eq!(hires_rasters.len(), 100);
        assert_eq!(hires_rasters[0], &vec![0x47, 0x02, 0x00, 0xf1, 0xff]);
    }

    #[test]
    fn tiff_packbits_rle_matches_brother_manual_page_44_example() {
        let input = [
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x22, 0x22, 0x23, 0xba, 0xbf, 0xa2,
            0x22, 0x2b,
        ];
        let cmd = cmd_send_raster_tiff_rle(&input);
        assert_eq!(
            cmd,
            vec![
                0x47, 0x0b, 0x00, // G, len = 11
                0xf9, 0x00, // 8x 0x00
                0xff, 0x22, // 2x 0x22
                0x05, 0x23, 0xba, 0xbf, 0xa2, 0x22, 0x2b, // 6 literals
            ]
        );
    }

    #[test]
    fn e550w_jobs_set_media_cut_state_and_compression_explicitly() {
        let flags = crate::device::find_device(0x04f9, 0x2060).unwrap().flags;
        for (cut, chain) in [(true, false), (false, false), (false, true)] {
            let job = build_print_job(
                &[vec![0xff; 16]],
                flags,
                &JobOptions {
                    media_width: 12,
                    precut: cut,
                    chain_print: chain,
                    ..Default::default()
                },
            );
            assert_eq!(job[0], [0x1b, 0x69, 0x61, 1]);
            assert_eq!(
                job[1],
                [0x1b, 0x69, 0x7a, 0x84, 0, 12, 0, 31, 0, 0, 0, 0, 0]
            );
            assert_eq!(job[2], cmd_precut(cut));
            assert_eq!(job[3], [0x1b, 0x69, 0x41, 1]);
            assert_eq!(job[4], [0x1b, 0x69, 0x4b, if chain { 0 } else { 8 }]);
            assert_eq!(job[5], [0x1b, 0x69, 0x64, 14, 0]);
            assert_eq!(job[6], [0x4d, 2]);
            let mut literal = vec![0x47, 17, 0, 15];
            literal.extend([0xff; 16]);
            assert_eq!(job[7], literal);
            assert_eq!(job[8..38], vec![vec![0x5a]; 30]);
            assert_eq!(job.last(), Some(&vec![if chain { 0x0c } else { 0x1a }]));
        }
    }

    #[test]
    fn tze_page_jobs_encode_half_cut_and_special_tape_bits() {
        let flags = crate::device::find_device(0x04f9, 0x2060).unwrap().flags;
        // ESC i K flags: bit 2 = half cut, bit 3 = cut at end, bit 4 = special tape.
        // Standard quality contributes no extra bits; chain is off so cut-at-end is set.
        for (half, special, expected) in [
            (false, false, 0x08u8), // full cut after the label (default behavior)
            (true, false, 0x0cu8),  // perf (half cut) instead of a full cut
            (false, true, 0x18u8),  // special tape: firmware disables all cutting
            (true, true, 0x18u8),   // special tape suppresses the half-cut bit
        ] {
            let job = build_print_job(
                &[vec![0xff; 16]],
                flags,
                &JobOptions {
                    media_width: 12,
                    half_cut: half,
                    special_tape: special,
                    ..Default::default()
                },
            );
            assert_eq!(job[4], [0x1b, 0x69, 0x4b, expected]);
        }
    }

    #[test]
    fn tze_precut_and_half_cut_are_independent() {
        let flags = crate::device::find_device(0x04f9, 0x2060).unwrap().flags;
        let job = build_print_job(
            &[vec![0xff; 16]],
            flags,
            &JobOptions {
                media_width: 12,
                precut: true,
                half_cut: true,
                ..Default::default()
            },
        );
        assert_eq!(job[2], cmd_precut(true));
        assert_eq!(job[4], [0x1b, b'i', b'K', 0x0c]);
    }

    #[test]
    fn host_cut_mode_sends_autocut_and_cut_at_end_before_raster() {
        let flags = crate::device::find_device(0x04f9, 0x2203).unwrap().flags; // PT-E560BT
        assert!(flags.contains(crate::device::DeviceFlags::HOST_CUT_MODE));
        let job = build_print_job(
            &[vec![0xff; 16], vec![0x00; 16]],
            flags,
            &JobOptions {
                media_width: 24,
                cut_mode: CutMode::HalfCutCoil,
                ..Default::default()
            },
        );
        // Official Brother PT-E560BT driver sequence (§2.1 & §2.2.3):
        // ESC i a 01, ESC i ! 00, ESC i z, ESC i M 0x40, ESC i A 0x01,
        // ESC i K 0x0C, ESC i p 01, ESC i L 00 01 01, ESC i C 01 FF FF FF,
        // ESC i d margin, M 0x02 TIFF.
        let r = job.iter().position(|c| *c == [0x1b, 0x69, 0x61, 0x01]);
        let notif = job.iter().position(|c| *c == [0x1b, 0x69, 0x21, 0x00]);
        let m = job.iter().position(|c| *c == [0x1b, 0x69, 0x4d, 0x40]);
        let a = job.iter().position(|c| *c == [0x1b, 0x69, 0x41, 0x01]);
        let k = job.iter().position(|c| *c == [0x1b, 0x69, 0x4b, 0x0c]);
        let p = job.iter().position(|c| *c == [0x1b, 0x69, 0x70, 0x01]);
        let l = job
            .iter()
            .position(|c| *c == [0x1b, 0x69, 0x4c, 0x00, 0x01, 0x01]);
        let col = job
            .iter()
            .position(|c| *c == [0x1b, 0x69, 0x43, 0x01, 0xff, 0xff, 0xff]);
        let d = job
            .iter()
            .position(|c| *c == [0x1b, 0x69, 0x64, 0x18, 0x00]);
        let tiff = job.iter().position(|c| *c == [0x4d, 0x02]);
        assert!(r.is_some(), "ESC i a 01 missing");
        assert!(notif.is_some(), "ESC i ! 00 missing");
        assert!(m.is_some(), "ESC i M 0x40 (auto-cut on) missing");
        assert!(a.is_some(), "ESC i A 0x01 (cut each label) missing");
        assert!(k.is_some(), "ESC i K 0x0C (half-cut, no chain) missing");
        assert!(p.is_some(), "ESC i p 01 (buffered printing) missing");
        assert!(l.is_some(), "ESC i L (mono line control) missing");
        assert!(col.is_some(), "ESC i C (black color) missing");
        assert!(d.is_some(), "ESC i d margin missing");
        assert!(tiff.is_some(), "M 0x02 TIFF compression missing");
        assert!(
            r < notif
                && notif < m
                && m < a
                && a < k
                && k < p
                && p < l
                && l < col
                && col < d
                && d < tiff
        );
        assert_eq!(*job.last().unwrap(), [0x1a]);
        assert!(
            tiff < Some(job.len() - 1),
            "mode commands must precede raster/finalize"
        );
    }

    #[test]
    fn host_cut_mode_chain_rows_use_mode1_bytes_with_ff_finalize() {
        // Mode 1 batches (printer menu Cut Option 1): every row sends
        // Brother's driver default — ESC i M 0x40 (auto-cut on), ESC i A
        // 0x01 (cut each label), ESC i K 0x0C (half-cut perforations +
        // bit3=1 feed+cut after the last page). The batch shape comes from
        // the finalize byte: intermediate rows end with 0C so no end-of-page
        // cut fires (the page prints when the next one arrives, manual
        // §6.4); only the last row (chain_print=false) ends with 1A, whose
        // end-of-page processing feeds and fully cuts to sever the coil.
        let flags = crate::device::find_device(0x04f9, 0x2203).unwrap().flags; // PT-E560BT
        let opts = JobOptions {
            media_width: 24,
            chain_print: true,
            cut_mode: CutMode::HalfCutCoil,
            ..Default::default()
        };
        let job = build_print_job(&[vec![0x01]], flags, &opts);
        assert!(
            job.contains(&vec![0x1b, 0x69, 0x4d, 0x00]),
            "ESC i M 0x00 (auto-cut off) required on intermediate pages — \
             M40 fires the per-page end-of-page cut (hardware-verified)"
        );
        assert!(
            !job.contains(&vec![0x1b, 0x69, 0x4d, 0x40]),
            "intermediate pages must not enable auto-cut"
        );
        assert!(
            job.contains(&vec![0x1b, 0x69, 0x41, 0x01]),
            "ESC i A 0x01 (cut each label) missing for chained rows"
        );
        assert!(
            job.contains(&vec![0x1b, 0x69, 0x4b, 0x0c]),
            "ESC i K 0x0C (half-cut + feed after page) missing"
        );
        assert!(
            !job.contains(&vec![0x1b, 0x69, 0x4b, 0x00, 0x00]),
            "legacy d460bt chain command would clear the half-cut bit"
        );
        let info = job
            .iter()
            .find(|c| c.len() > 11 && c[0] == 0x1b && c[1] == 0x69 && c[2] == 0x7a)
            .expect("info command");
        assert_eq!(
            info[11], 1,
            "intermediate pages declare n9=1 (other pages) so K bit3's \
             feed+cut-after-last does not fire per page"
        );
        assert_eq!(
            *job.last().unwrap(),
            [0x0c],
            "intermediate rows finalize with 0C so no end-of-page cut fires"
        );
    }

    #[test]
    fn e560bt_only_requests_half_cuts_when_selected() {
        for (half_cut, special_tape, k) in [
            (false, false, 0x08),
            (true, false, 0x0c),
            (false, true, 0x18),
        ] {
            let opts = JobOptions {
                half_cut,
                special_tape,
                media_width: 24,
                ..Default::default()
            };
            let job = build_print_job(&[vec![0xff; 16]], crate::device::PT_E560BT.flags, &opts);
            assert!(job.contains(&vec![0x1b, b'i', b'K', k]));
            assert!(job.contains(&vec![0x1b, b'i', b'M', if special_tape { 0 } else { 0x40 }]));
        }
    }

    #[test]
    fn host_cut_mode_special_tape_disables_autocut() {
        let flags = crate::device::find_device(0x04f9, 0x2203).unwrap().flags;
        let job = build_print_job(
            &[vec![0xff; 16]],
            flags,
            &JobOptions {
                media_width: 24,
                special_tape: true,
                ..Default::default()
            },
        );
        assert!(job.contains(&vec![0x1b, 0x69, 0x4d, 0x00])); // auto-cut OFF
        assert!(job.contains(&vec![0x1b, 0x69, 0x4b, 0x18])); // special-tape bits
    }

    #[test]
    fn host_cut_mode_variants_emit_verified_cut_bytes() {
        let flags = crate::device::find_device(0x04f9, 0x2203).unwrap().flags;

        // Mode 2 (FullCutEach): intermediate page sends M=0x40 (auto-cut ON)
        // with n9=1 and 0x0C so multi-page jobs follow Brother §6.4 cleanly.
        let full_cut = build_print_job(
            &[vec![0xff; 16]],
            flags,
            &JobOptions {
                media_width: 24,
                chain_print: true,
                cut_mode: CutMode::FullCutEach,
                trailing_margin_dots: Some(14),
                ..Default::default()
            },
        );
        assert!(full_cut.contains(&vec![0x1b, 0x69, 0x64, 14, 0]));
        assert!(full_cut.contains(&vec![0x4d, 0x02]));
        assert!(full_cut.contains(&vec![0x1b, 0x69, 0x4d, 0x40]));
        assert!(full_cut.contains(&vec![0x1b, 0x69, 0x41, 0x01]));
        assert!(full_cut.contains(&vec![0x1b, 0x69, 0x4b, 0x0c]));
        let fc_info = full_cut
            .iter()
            .find(|c| c.starts_with(&[0x1b, 0x69, 0x7a]))
            .unwrap();
        assert_eq!(fc_info[11], 1);
        assert_eq!(*full_cut.last().unwrap(), [0x0c]);

        // Mode 3 (ContinuousStrip): A=0x00, K=0x08 (half-cut OFF, cut-at-end ON).
        let strip_mid = build_print_job(
            &[vec![0xff; 16]],
            flags,
            &JobOptions {
                media_width: 24,
                chain_print: true,
                cut_mode: CutMode::ContinuousStrip,
                ..Default::default()
            },
        );
        assert!(strip_mid.contains(&vec![0x1b, 0x69, 0x4d, 0x00]));
        assert!(strip_mid.contains(&vec![0x1b, 0x69, 0x41, 0x00]));
        assert!(strip_mid.contains(&vec![0x1b, 0x69, 0x4b, 0x08]));
        assert_eq!(*strip_mid.last().unwrap(), [0x0c]);

        // NoCut: M=0x00, K=0x18 (special tape), no ESC i A.
        let no_cut = build_print_job(
            &[vec![0xff; 16]],
            flags,
            &JobOptions {
                media_width: 24,
                cut_mode: CutMode::NoCut,
                ..Default::default()
            },
        );
        assert!(no_cut.contains(&vec![0x1b, 0x69, 0x4d, 0x00]));
        assert!(no_cut.contains(&vec![0x1b, 0x69, 0x4b, 0x18]));
        assert!(!no_cut.iter().any(|c| c.starts_with(&[0x1b, 0x69, 0x41])));
    }

    #[test]
    fn devices_without_host_cut_mode_send_no_cut_mode_commands() {
        // Same D460BT base flags without HOST_CUT_MODE: the verified stream
        // must stay byte-identical (no ESC i M / ESC i K added).
        let flags = crate::device::DeviceFlags::P700_INIT
            | crate::device::DeviceFlags::USE_INFO_CMD
            | crate::device::DeviceFlags::D460BT_MAGIC;
        let job = build_print_job(
            &[vec![0xff; 16]],
            flags,
            &JobOptions {
                media_width: 24,
                ..Default::default()
            },
        );
        assert!(!job.contains(&vec![0x1b, 0x69, 0x4d, 0x40]));
        assert!(!job.contains(&vec![0x1b, 0x69, 0x41, 0x01]));
        assert!(!job.contains(&vec![0x1b, 0x69, 0x4b, 0x0c]));
    }

    #[test]
    fn test_cmd_init() {
        let cmd = cmd_init();
        assert_eq!(cmd.len(), 102);
        assert!(cmd[..100].iter().all(|&b| b == 0));
        assert_eq!(cmd[100], 0x1B);
        assert_eq!(cmd[101], 0x40);
    }

    #[test]
    fn test_cmd_status_request() {
        assert_eq!(cmd_status_request(), vec![0x1B, 0x69, 0x53]);
    }

    #[test]
    fn test_cmd_auto_status_notification() {
        assert_eq!(
            cmd_auto_status_notification(true),
            vec![0x1B, 0x69, 0x21, 0x00]
        );
        assert_eq!(
            cmd_auto_status_notification(false),
            vec![0x1B, 0x69, 0x21, 0x01]
        );
    }

    #[test]
    fn test_cmd_raster_start_normal() {
        let cmd = cmd_raster_start(DeviceFlags::NONE);
        assert_eq!(cmd, vec![0x1B, 0x69, 0x52, 0x01]);
    }

    #[test]
    fn test_cmd_raster_start_p700() {
        let cmd = cmd_raster_start(DeviceFlags::P700_INIT);
        assert_eq!(cmd, vec![0x1B, 0x69, 0x61, 0x01]);
    }

    #[test]
    fn test_cmd_finalize_eject() {
        assert_eq!(cmd_finalize(false, DeviceFlags::NONE), vec![0x1A]);
    }

    #[test]
    fn test_cmd_finalize_chain() {
        assert_eq!(cmd_finalize(true, DeviceFlags::NONE), vec![0x0C]);
    }

    #[test]
    fn test_cmd_finalize_chain_d460bt() {
        // D460BT always uses eject
        assert_eq!(cmd_finalize(true, DeviceFlags::D460BT_MAGIC), vec![0x1A]);
    }

    #[test]
    fn test_cmd_finalize_chain_host_cut_mode() {
        // E560BT Mode 1 batches: intermediate chained rows finalize with 0C
        // (the page prints when the next one arrives, manual §6.4 — no
        // end-of-page cut), the last row / single labels with 1A (end-of-
        // page feed + full cut severs the coil). Legacy D460BT keeps
        // upstream chaining: 0C for chained pages, 1A otherwise.
        let flags = DeviceFlags::D460BT_MAGIC.union(DeviceFlags::HOST_CUT_MODE);
        assert_eq!(cmd_finalize(true, flags), vec![0x0C]);
        assert_eq!(cmd_finalize(false, flags), vec![0x1A]);
        // Upstream behavior preserved elsewhere: chained pages on non-D460BT
        // devices get the 0C form feed; D460BT devices always eject.
        assert_eq!(cmd_finalize(true, DeviceFlags::NONE), vec![0x0C]);
        assert_eq!(cmd_finalize(true, DeviceFlags::D460BT_MAGIC), vec![0x1A]);
        assert_eq!(cmd_finalize(false, DeviceFlags::NONE), vec![0x1A]);
    }

    #[test]
    fn test_cmd_precut() {
        assert_eq!(cmd_precut(true), vec![0x1B, 0x69, 0x4D, 0x40]);
        assert_eq!(cmd_precut(false), vec![0x1B, 0x69, 0x4D, 0x00]);
    }

    #[test]
    fn test_cmd_send_raster() {
        let data = vec![0xFF, 0x00, 0xAA];
        let cmd = cmd_send_raster(&data);
        assert_eq!(cmd[0], 0x47);
        assert_eq!(cmd[1], 0x03); // length low
        assert_eq!(cmd[2], 0x00); // length high
        assert_eq!(&cmd[3..], &data[..]);
    }

    #[test]
    fn test_cmd_send_raster_packbits() {
        let data = vec![0xFF, 0x00, 0xAA];
        let cmd = cmd_send_raster_packbits(&data);
        assert_eq!(cmd[0], 0x47);
        assert_eq!(cmd[1], 0x04); // total_len = 1 + 3 = 4
        assert_eq!(cmd[2], 0x00);
        assert_eq!(cmd[3], 0x02); // control byte = 3 - 1 = 2
        assert_eq!(&cmd[4..], &data[..]);
    }

    #[test]
    fn test_cmd_info() {
        let cmd = cmd_info(24, 100, DeviceFlags::NONE);
        assert_eq!(cmd.len(), 13);
        assert_eq!(cmd[0], 0x1B);
        assert_eq!(cmd[1], 0x69);
        assert_eq!(cmd[2], 0x7A);
        assert_eq!(cmd[3], 0x00); // n1: quality flags = 0
        assert_eq!(cmd[4], 0x00); // n2: media type = 0
        assert_eq!(cmd[5], 24); // n3: width
        assert_eq!(cmd[6], 0x00); // n4
        assert_eq!(cmd[7], 100); // n5: raster lines low byte
        assert_eq!(cmd[8], 0x00);
        assert_eq!(cmd[9], 0x00);
        assert_eq!(cmd[10], 0x00);
        assert_eq!(cmd[11], 0x00); // n9: not D460BT
        assert_eq!(cmd[12], 0x00); // n10
    }

    #[test]
    fn test_cmd_info_d460bt() {
        let cmd = cmd_info(24, 100, DeviceFlags::D460BT_MAGIC);
        assert_eq!(cmd[11], 0x02); // n9: D460BT feed control
    }

    #[test]
    fn test_cmd_d460bt_magic() {
        assert_eq!(
            cmd_d460bt_magic(1),
            vec![0x1B, 0x69, 0x64, 0x01, 0x00, 0x4D, 0x00]
        );
        assert_eq!(
            cmd_d460bt_magic(HOST_CUT_TRAILING_MARGIN_DOTS),
            vec![0x1B, 0x69, 0x64, 0x18, 0x00, 0x4D, 0x00]
        );
    }

    #[test]
    fn test_cmd_d460bt_chain() {
        assert_eq!(cmd_d460bt_chain(), vec![0x1B, 0x69, 0x4B, 0x00, 0x00]);
    }

    #[test]
    fn test_cmd_page_flags() {
        let cmd = cmd_page_flags(0x0300);
        assert_eq!(cmd, vec![0x1B, 0x69, 0x64, 0x00, 0x03]);
    }

    // -- Whole-job byte stream tests --
    //
    // These pin the exact command sequence sent to the printer so protocol
    // changes are visible in review as byte-level diffs.

    fn flat(job: &[Vec<u8>]) -> Vec<u8> {
        job.concat()
    }

    #[test]
    fn test_job_plain_raster() {
        // Device without packbits (e.g. PT-2430PC): raw G lines only.
        let lines = vec![vec![0xFF, 0x00], vec![0x00, 0x00]];
        let opts = JobOptions {
            media_width: 12,
            chain_print: false,
            precut: false,
            half_cut: false,
            special_tape: false,
            quality: PrintQuality::Standard,
            ..Default::default()
        };
        let job = build_print_job(&lines, DeviceFlags::NONE, &opts);
        let expected: Vec<u8> = [
            vec![0x1B, 0x69, 0x52, 0x01],       // ESC i R 01 raster start
            vec![0x47, 0x02, 0x00, 0xFF, 0x00], // G len data
            vec![0x5A],                         // Z blank line
            vec![0x1A],                         // print with feeding
        ]
        .concat();
        assert_eq!(flat(&job), expected);
    }

    #[test]
    fn test_job_packbits_p700() {
        // PT-P700 class: packbits framing plus ESC i a mode switch.
        let lines = vec![vec![0xAA, 0x55]];
        let flags = DeviceFlags::RASTER_PACKBITS
            .union(DeviceFlags::P700_INIT)
            .union(DeviceFlags::HAS_PRECUT);
        let opts = JobOptions {
            media_width: 24,
            chain_print: false,
            precut: true,
            half_cut: false,
            special_tape: false,
            quality: PrintQuality::Standard,
            ..Default::default()
        };
        let job = build_print_job(&lines, flags, &opts);
        let expected: Vec<u8> = [
            vec![0x1B, 0x69, 0x61, 0x01],             // ESC i a 01 raster mode
            vec![0x1B, 0x69, 0x4D, 0x40],             // ESC i M precut on
            vec![0x4D, 0x02],                         // M 02, last before data
            vec![0x47, 0x03, 0x00, 0x01, 0xAA, 0x55], // G with packbits run
            vec![0x1A],
        ]
        .concat();
        assert_eq!(flat(&job), expected);
    }

    #[test]
    fn test_job_compression_select_is_last_control_code() {
        // Brother raster references place the compression select (M)
        // immediately before the raster data. Windows driver captures
        // (rasterprynt, PT-9800PCN) confirm this order. Printers that
        // boot in ESC/P mode lock up when M arrives earlier.
        let lines = vec![vec![0xFF]];
        let flags = DeviceFlags::RASTER_PACKBITS.union(DeviceFlags::HAS_PRECUT);
        let opts = JobOptions {
            media_width: 12,
            chain_print: false,
            precut: true,
            half_cut: false,
            special_tape: false,
            quality: PrintQuality::Standard,
            ..Default::default()
        };
        let job = build_print_job(&lines, flags, &opts);
        let m_pos = job.iter().position(|c| c == &vec![0x4D, 0x02]).unwrap();
        assert_eq!(job[m_pos + 1][0], 0x47, "raster data must follow M");
    }

    #[test]
    fn test_job_chain_print() {
        let lines = vec![vec![0x01]];
        let opts = JobOptions {
            media_width: 12,
            chain_print: true,
            precut: false,
            half_cut: false,
            special_tape: false,
            quality: PrintQuality::Standard,
            ..Default::default()
        };
        let job = build_print_job(&lines, DeviceFlags::NONE, &opts);
        assert_eq!(job.last().unwrap(), &vec![0x0C]); // form feed, no cut
    }

    #[test]
    fn d600_precut_is_independent_of_final_feed() {
        let device = crate::device::find_device(0x04f9, 0x2074).unwrap();
        let lines = [vec![0x80; 16]];
        for (precut, chain_print) in [(false, false), (false, true), (true, false), (true, true)] {
            let options = JobOptions {
                media_width: 12,
                precut,
                chain_print,
                ..Default::default()
            };
            let mut expected = vec![vec![0x1b, 0x69, 0x52, 1]];
            if precut {
                expected.push(vec![0x1b, 0x69, 0x4d, 0x40]);
            }
            expected.push(vec![0x4d, 2]);
            expected.push(cmd_send_raster_packbits(&lines[0]));
            expected.push(vec![if chain_print { 0x0c } else { 0x1a }]);
            assert_eq!(build_print_job(&lines, device.flags, &options), expected);
        }
    }

    #[test]
    fn test_job_precut_requires_device_support() {
        let lines = vec![vec![0x01]];
        let opts = JobOptions {
            media_width: 12,
            chain_print: false,
            precut: true,
            half_cut: false,
            special_tape: false,
            quality: PrintQuality::Standard,
            ..Default::default()
        };
        let job = build_print_job(&lines, DeviceFlags::NONE, &opts);
        assert!(!flat(&job).windows(3).any(|w| w == [0x1B, 0x69, 0x4D]));
    }

    #[test]
    fn test_job_d460bt() {
        let lines = vec![vec![0x01]];
        let flags = DeviceFlags::P700_INIT
            .union(DeviceFlags::USE_INFO_CMD)
            .union(DeviceFlags::D460BT_MAGIC);
        let opts = JobOptions {
            media_width: 12,
            chain_print: true,
            precut: false,
            half_cut: false,
            special_tape: false,
            quality: PrintQuality::Standard,
            ..Default::default()
        };
        let job = build_print_job(&lines, flags, &opts);
        let expected: Vec<u8> = [
            vec![0x1B, 0x69, 0x61, 0x01], // raster mode
            vec![
                0x1B, 0x69, 0x7A, 0x00, 0x00, 12, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, 0x00,
            ], // ESC i z info
            vec![0x1B, 0x69, 0x64, 0x01, 0x00, 0x4D, 0x00], // D460BT magic
            vec![0x1B, 0x69, 0x4B, 0x00, 0x00], // D460BT chain
            vec![0x47, 0x01, 0x00, 0x01],
            vec![0x1A], // D460BT always ejects
        ]
        .concat();
        assert_eq!(flat(&job), expected);
    }

    /// Flags of the PT-9700PC as listed in the device table.
    fn pt9700_flags() -> DeviceFlags {
        DeviceFlags::RASTER_PACKBITS
            .union(DeviceFlags::P700_INIT)
            .union(DeviceFlags::HAS_PRECUT)
            .union(DeviceFlags::LEGACY_HIRES)
    }

    #[test]
    fn test_job_standard_quality_has_no_quality_commands() {
        // The hardware-verified standard path must stay byte identical:
        // no ESC i c and no ESC i K may appear.
        let lines = vec![vec![0xFF]];
        let opts = JobOptions {
            media_width: 24,
            ..JobOptions::default()
        };
        let job = build_print_job(&lines, pt9700_flags(), &opts);
        let bytes = flat(&job);
        assert!(!bytes.windows(3).any(|w| w == [0x1B, 0x69, 0x63]));
        assert!(!bytes.windows(3).any(|w| w == [0x1B, 0x69, 0x4B]));
    }

    #[test]
    fn test_job_hires_quality() {
        let lines = vec![vec![0xAA], vec![0x55]];
        let opts = JobOptions {
            media_width: 24,
            quality: PrintQuality::HighRes,
            ..JobOptions::default()
        };
        let job = build_print_job(&lines, pt9700_flags(), &opts);
        let expected: Vec<u8> = [
            vec![0x1B, 0x69, 0x61, 0x01],                       // raster mode
            vec![0x1B, 0x69, 0x63, 0x86, 0x09, 24, 0x00, 0x01], // ESC i c hires
            vec![0x1B, 0x69, 0x4B, 0x4c], // ESC i K hires bit with default half-cut and cut-at-end bits
            vec![0x4D, 0x02],             // packbits
            vec![0x47, 0x02, 0x00, 0x00, 0xAA], // line 1
            vec![0x47, 0x02, 0x00, 0x00, 0xAA], // line 1 repeated
            vec![0x47, 0x02, 0x00, 0x00, 0x55], // line 2
            vec![0x47, 0x02, 0x00, 0x00, 0x55], // line 2 repeated
            vec![0x1A],
        ]
        .concat();
        assert_eq!(flat(&job), expected);
    }

    #[test]
    fn test_job_draft_quality() {
        // Draft halves the feed resolution: every other line is dropped.
        let lines = vec![vec![0x01], vec![0x02], vec![0x03]];
        let opts = JobOptions {
            media_width: 12,
            quality: PrintQuality::Draft,
            ..JobOptions::default()
        };
        let job = build_print_job(&lines, pt9700_flags(), &opts);
        let expected: Vec<u8> = [
            vec![0x1B, 0x69, 0x61, 0x01],                       // raster mode
            vec![0x1B, 0x69, 0x63, 0x86, 0x09, 12, 0x00, 0x00], // ESC i c to require HG tape as draft mode needs it
            vec![0x1B, 0x69, 0x4B, 0x0d], // ESC i K draft bit with default half-cut and cut-at-end bits
            vec![0x4D, 0x02],             // packbits
            vec![0x47, 0x02, 0x00, 0x00, 0x01], // line 1
            vec![0x47, 0x02, 0x00, 0x00, 0x03], // line 3 (line 2 dropped)
            vec![0x1A],
        ]
        .concat();
        assert_eq!(flat(&job), expected);
    }

    #[test]
    fn test_job_quality_ignored_without_device_support() {
        let lines = vec![vec![0xFF]];
        let opts = JobOptions {
            media_width: 12,
            quality: PrintQuality::HighRes,
            ..JobOptions::default()
        };
        let job = build_print_job(&lines, DeviceFlags::RASTER_PACKBITS, &opts);
        let bytes = flat(&job);
        assert!(!bytes.windows(3).any(|w| w == [0x1B, 0x69, 0x63]));
        // Lines are not duplicated either.
        assert_eq!(bytes.iter().filter(|&&b| b == 0x47).count(), 1);
    }
}
