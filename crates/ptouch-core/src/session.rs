// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>
// SPDX-FileCopyrightText: Dominic Radermacher and the ptouch-print contributors
//
// Portions derived from ptouch-print, licensed GPL-3.0-or-later:
// https://git.familie-radermacher.ch/linux/ptouch-print.git

//! Transport-independent printer state and command lifecycle.

use crate::CancellationToken;
use crate::model::{Dialect, ModelProfile};
use crate::p300bt;
use crate::{
    device::{DeviceFlags, PrinterInfo},
    error::{PtouchError, Result},
    protocol,
    status::{PrinterStatus, STATUS_PACKET_SIZE},
};
use log::{debug, info, warn};
use std::time::{Duration, Instant};

/// Internal byte transport. Native handles need not be Send or Sync.
pub(crate) trait Transport {
    fn send(&self, data: &[u8], timeout: Duration) -> Result<()>;
    fn receive(&self, buf: &mut [u8], timeout: Duration) -> Result<usize>;
    fn close(self) -> Result<()>;
}

/// Default timeout for byte transfers.
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(5);

/// PT-18RZ pauses USB reception while feeding an internal buffer. A five-second
/// write deadline truncates long jobs; measured pauses fit within 30 seconds.
/// The USB transport polls cancellation while waiting for buffer space.
pub(crate) const PRINT_TRANSFER_TIMEOUT: Duration = Duration::from_secs(30);

/// Short timeout for flushing stale input.
const FLUSH_TIMEOUT: Duration = Duration::from_millis(100);

/// Delay between status read retries.
const STATUS_RETRY_DELAY: Duration = Duration::from_millis(100);

/// Maximum number of status read retries.
const STATUS_MAX_RETRIES: usize = 10;

/// Maximum time to wait without hearing anything from the printer after a
/// print command. The deadline restarts on every status transfer, so a label
/// that takes minutes to feed is bounded by printer silence, not by the total
/// length of the job.
const PRINT_STATUS_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// Bound each USB read so transient silence cannot consume the whole idle
/// deadline in a single transfer.
const PRINT_STATUS_POLL_TIMEOUT: Duration = Duration::from_millis(250);

/// Never hand libusb a zero timeout, which means "wait forever".
const PRINT_STATUS_MIN_POLL_TIMEOUT: Duration = Duration::from_millis(1);

/// Pace the loop after a zero-length bulk transfer so a printer that keeps
/// completing empty reads cannot spin a core until the deadline expires.
const ZERO_LENGTH_TRANSFER_DELAY: Duration = Duration::from_millis(10);

/// Result of a submitted job. A USB write does not prove physical completion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintOutcome {
    /// The printer confirmed completion.
    Completed,
    /// All data was sent, but the printer did not confirm completion.
    SubmittedUnconfirmed,
}

pub(crate) struct PrinterSession<T: Transport> {
    pub(crate) transport: T,
    pub(crate) profile: ModelProfile,
    status_frames: StatusFrameBuffer,
    status: Option<PrinterStatus>,
    tape_width_px: Option<u16>,
    initialized: bool,
    prepared_width_mm: Option<u8>,
    next_page: bool,
    /// A page was printed since the last initialization.
    page_printed: bool,
    pub(crate) cancellation: CancellationToken,
    pub(crate) job_timeout: Duration,
}

impl<T: Transport> PrinterSession<T> {
    pub(crate) fn new(transport: T, profile: ModelProfile) -> Self {
        Self {
            transport,
            profile,
            status_frames: StatusFrameBuffer::new(),
            status: None,
            tape_width_px: None,
            initialized: false,
            prepared_width_mm: None,
            next_page: false,
            page_printed: false,
            cancellation: CancellationToken::default(),
            job_timeout: Duration::from_secs(600),
        }
    }
    pub(crate) fn set_job_timeout(&mut self, timeout: Duration) -> Result<()> {
        if timeout < Duration::from_millis(1) {
            return Err(PtouchError::UnsupportedOperation(
                "Job timeout must be at least one millisecond",
            ));
        }
        self.job_timeout = timeout;
        Ok(())
    }

    /// Get the device flags.
    pub fn flags(&self) -> DeviceFlags {
        self.profile.flags
    }

    /// Get the most recently read printer status, if available.
    pub fn status(&self) -> Option<&PrinterStatus> {
        self.status.as_ref()
    }

    /// Get the tape width in pixels, if known.
    pub fn tape_width_px(&self) -> Option<u16> {
        self.tape_width_px
    }

    /// Get the raster transfer width, which may exceed the printable area.
    pub fn raster_width_px(&self) -> u16 {
        self.profile.raster_width_px
    }

    /// Whether the device has been initialized.
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// True after sending a chained intermediate page on a `HOST_CUT_MODE`
    /// printer (PT-E560BT). Per Brother's E560BT Raster Reference §6.4,
    /// subsequent pages follow `Phase change: Waiting to receive` directly
    /// without injecting an intermediate `ESC i S` status query.
    #[cfg(any(
        test,
        all(feature = "bluetooth", any(target_os = "linux", target_os = "macos"))
    ))]
    pub(crate) fn is_mid_chain(&self) -> bool {
        self.next_page && self.profile.flags.contains(DeviceFlags::HOST_CUT_MODE)
    }

    /// Send raw bytes through the selected transport.
    pub fn send(&self, data: &[u8]) -> Result<()> {
        self.cancellation.check()?;
        self.transport.send(data, TRANSFER_TIMEOUT)
    }

    pub fn receive(&self, buf: &mut [u8]) -> Result<usize> {
        self.receive_with_timeout(buf, TRANSFER_TIMEOUT)
    }

    fn receive_with_timeout(&self, buf: &mut [u8], timeout: Duration) -> Result<usize> {
        self.cancellation.check()?;
        self.transport.receive(buf, timeout)
    }

    fn flush_input(&mut self) -> Result<()> {
        self.status_frames.clear();
        drain_input(
            |buf, timeout| {
                self.cancellation.check()?;
                self.transport.receive(buf, timeout)
            },
            FLUSH_TIMEOUT,
            4096,
        )
    }

    /// Initialize the printer.
    ///
    /// Sends the init sequence (100 zeros + ESC @) and queries the status.
    /// Raster start is sent per-job in `print_raster()`.
    pub fn init(&mut self) -> Result<()> {
        self.initialized = false;
        self.prepared_width_mm = None;
        self.next_page = false;
        self.page_printed = false;
        // Flush any stale data from previous sessions
        self.flush_input()?;

        // Send the init command (200 zeros + ESC @ on E560BT per manual §2.1;
        // 100 zeros + ESC @ on legacy raster devices).
        match self.profile.dialect {
            Dialect::Raster if self.profile.flags.contains(DeviceFlags::HOST_CUT_MODE) => {
                self.send(&protocol::cmd_init_e560bt())?;
            }
            Dialect::Raster => self.send(&protocol::cmd_init())?,
            Dialect::P300Bt => self.send(&p300bt::cmd_init())?,
        }

        // Retain diagnostics, but do not initialize a device reporting an
        // error or power-off notification for a new print job.
        print_status_is_ready(self.get_status()?)?;
        if self.profile.flags.contains(DeviceFlags::E550W_RASTER) {
            let status = self.status.as_ref().ok_or(PtouchError::NotInitialized)?;
            if !matches!(status.media_type, 0x01 | 0x03) {
                return Err(PtouchError::UnsupportedOperation(
                    "PT-E550W currently supports TZe tape only",
                ));
            }
            self.profile
                .tape_width_px(status.media_width)
                .ok_or(PtouchError::UnknownTapeWidth(status.media_width))?;
            self.prepared_width_mm = Some(status.media_width);
        }

        // HOST_CUT_MODE (PT-E560BT) sends `ESC i ! 00` right after `ESC i a 01`
        // at the start of each page (manual §2.1 & §2.2.3), after all `ESC i S`
        // preflight queries complete.
        if self
            .profile
            .flags
            .contains(DeviceFlags::AUTO_STATUS_NOTIFICATION)
            && !self.profile.flags.contains(DeviceFlags::HOST_CUT_MODE)
        {
            // Enable the phase changes used by the post-print readiness handshake.
            self.send(&protocol::cmd_auto_status_notification(true))?;
        }

        self.initialized = true;
        info!(
            "Device initialized: {}, tape={}mm ({}px), media_type=0x{:02x} ({})",
            self.profile.name,
            self.status.as_ref().map_or(0, |s| s.media_width),
            self.tape_width_px.unwrap_or(0),
            self.status.as_ref().map_or(0, |s| s.media_type),
            self.status
                .as_ref()
                .map_or("unknown", |s| s.media_type_name())
        );

        Ok(())
    }

    /// Read the idle printer once and resolve the cassette against this connection.
    pub fn query_info(&mut self) -> Result<PrinterInfo> {
        let profile = self.profile;
        let status = self.read_idle_status()?.cloned();
        let (tape_width_px, tape) = match (&status, self.tape_width_px) {
            (Some(reply), Some(px)) if reply.has_usable_media() => {
                (Some(px), profile.tape_info(reply.media_width))
            }
            _ => (None, None),
        };
        Ok(PrinterInfo {
            model_name: profile.name,
            dpi: profile.dpi,
            raster_width_px: profile.raster_width_px,
            flags: profile.flags,
            supports_chain: profile.supports_chain(),
            supports_precut: profile.supports_precut(),
            status,
            tape_width_px,
            tape,
        })
    }

    /// Query printer status without sending the init command.
    ///
    /// Flushes stale input and reads the printer status. Unlike
    /// [`init`](Self::init), this does not send the 100-zero + ESC @
    /// reset sequence. Call only while the printer is idle.
    pub fn query_status(&mut self) -> Result<&PrinterStatus> {
        self.flush_input()?;
        self.get_status()
    }

    fn read_idle_status(&mut self) -> Result<Option<&PrinterStatus>> {
        if !self.profile.flags.contains(DeviceFlags::E550W_RASTER) {
            return self.query_status().map(Some);
        }
        self.flush_input()?;
        self.probe_e550w_status()
    }

    /// The PT-E550W media probe distinguishes silence from a printer fault.
    /// Only silence permits manual tape selection in the editor and print path.
    pub fn probe_status(&mut self) -> Result<Option<&PrinterStatus>> {
        let e550w = self.profile.flags.contains(DeviceFlags::E550W_RASTER);
        let status = self.read_idle_status()?;
        if e550w && let Some(reply) = status {
            print_status_is_ready(reply)?;
        }
        Ok(status)
    }

    fn probe_e550w_status(&mut self) -> Result<Option<&PrinterStatus>> {
        self.status = None;
        self.tape_width_px = None;
        let started = Instant::now();
        self.cancellation.check()?;
        self.transport
            .send(&protocol::cmd_status_request(), Duration::from_secs(2))?;
        let mut frames = StatusFrameBuffer::new();
        let mut received_bytes = 0;
        for _ in 0..128 {
            let Some(remaining) = Duration::from_secs(2).checked_sub(started.elapsed()) else {
                break;
            };
            if remaining < PRINT_STATUS_MIN_POLL_TIMEOUT {
                break;
            }
            let mut buf = [0; STATUS_PACKET_SIZE];
            match self.receive_with_timeout(&mut buf, remaining.min(PRINT_STATUS_POLL_TIMEOUT)) {
                Ok(n) if n > buf.len() => {
                    return Err(PtouchError::StatusError("Invalid transport length".into()));
                }
                Ok(0) => std::thread::sleep(ZERO_LENGTH_TRANSFER_DELAY),
                Ok(n) => {
                    received_bytes += n;
                    frames.push(&buf[..n]);
                    while let Some(packet) = frames.pop() {
                        let status = parse_status_packet(&packet, "Invalid status header")?;
                        if status.model_code != 0x66 {
                            return Err(PtouchError::StatusError(
                                "Unexpected PT-E550W model code".into(),
                            ));
                        }
                        if status.is_status_response() {
                            self.tape_width_px = if matches!(status.media_type, 0x01 | 0x03) {
                                self.profile.tape_width_px(status.media_width)
                            } else {
                                None
                            };
                            self.status = Some(status);
                            return Ok(self.status.as_ref());
                        }
                    }
                }
                Err(PtouchError::Timeout) => {}
                Err(error) => return Err(error),
            }
        }
        if received_bytes != 0 {
            return Err(PtouchError::StatusError(
                "No complete reply to the PT-E550W status request".into(),
            ));
        }
        Ok(None)
    }

    /// Prepare printing, with an explicit TZe width if E550W cannot report media.
    /// Existing models retain the strict initialization path.
    pub fn prepare_print(&mut self, manual_width_mm: Option<u8>) -> Result<()> {
        if !self.profile.flags.contains(DeviceFlags::E550W_RASTER) {
            return self.init();
        }
        self.initialized = false;
        self.prepared_width_mm = None;
        self.next_page = false;
        let width = match self.probe_status()? {
            Some(status) => {
                if status.media_width == 0 || status.media_type == 0 {
                    return Err(PtouchError::StatusError("No tape installed".into()));
                }
                if !matches!(status.media_type, 0x01 | 0x03) {
                    return Err(PtouchError::UnsupportedOperation("PT-E550W currently supports TZe tape only"));
                }
                if status.phase_type != 0 {
                    return Err(PtouchError::StatusError("Printer is busy".into()));
                }
                status.media_width
            }
            None => manual_width_mm.ok_or_else(|| PtouchError::StatusError(
                "Tape width is unavailable. Select the installed TZe tape width before printing".into()
            ))?,
        };
        let pixels = self
            .profile
            .tape_width_px(width)
            .ok_or(PtouchError::UnknownTapeWidth(width))?;
        self.send(&protocol::cmd_init())?;
        self.tape_width_px = Some(pixels);
        self.prepared_width_mm = Some(width);
        self.initialized = true;
        info!(
            "Prepared PT-E550W: tape={}mm ({}px), media={}",
            width,
            pixels,
            if self.status.is_some() {
                "detected"
            } else {
                "manual TZe"
            }
        );
        Ok(())
    }

    /// Submit a job with explicit cut options while preserving unconfirmed
    /// E550W completion as an outcome.
    pub fn print_raster_outcome(
        &mut self,
        lines: &[Vec<u8>],
        chain_print: bool,
        precut: bool,
        half_cut: bool,
        special_tape: bool,
        quality: protocol::PrintQuality,
    ) -> Result<PrintOutcome> {
        self.print_raster(lines, chain_print, precut, half_cut, special_tape, quality)
            .map(|()| PrintOutcome::Completed)
            .or_else(|error| match error {
                PtouchError::CompletionUnknown
                    if self.profile.flags.contains(DeviceFlags::E550W_RASTER) =>
                {
                    Ok(PrintOutcome::SubmittedUnconfirmed)
                }
                error => Err(error),
            })
    }

    /// Request and read the printer status.
    ///
    /// Sends the status request command and reads the 32-byte response.
    /// Retries up to STATUS_MAX_RETRIES times with STATUS_RETRY_DELAY
    /// between attempts.
    /// Updates internal status and tape width fields.
    pub fn get_status(&mut self) -> Result<&PrinterStatus> {
        if self.profile.bluetooth {
            return self.get_bluetooth_status();
        }
        if self.profile.flags.contains(DeviceFlags::E550W_RASTER) {
            return self.probe_e550w_status()?.ok_or_else(|| {
                PtouchError::StatusError("PT-E550W did not reply to the status request".into())
            });
        }
        self.send(&protocol::cmd_status_request())?;

        let mut buf = [0u8; STATUS_PACKET_SIZE];
        let mut frames = StatusFrameBuffer::new();
        let mut response = None;

        // Retry loop: sleep then read
        for attempt in 0..STATUS_MAX_RETRIES {
            std::thread::sleep(STATUS_RETRY_DELAY);

            match self.receive_with_timeout(&mut buf, TRANSFER_TIMEOUT) {
                Ok(0) => {
                    debug!("Empty status read (attempt {})", attempt + 1);
                    continue;
                }
                Ok(n) if n > buf.len() => {
                    return Err(PtouchError::StatusError(
                        "Transport returned more bytes than the receive buffer".into(),
                    ));
                }
                Ok(n) => {
                    frames.push(&buf[..n]);
                    while let Some(packet) = frames.pop() {
                        // A late phase/completion notification from an earlier
                        // page is not a reply to this status request.
                        let status = match parse_status_packet(&packet, "Invalid status header") {
                            Ok(status) => status,
                            Err(error) => {
                                self.flush_input()?;
                                return Err(error);
                            }
                        };
                        self.profile.check_status_identity(&status)?;
                        if status.is_status_response() {
                            response = Some(status);
                            break;
                        }
                        debug!(
                            "Ignoring {} while awaiting a status reply",
                            status.status_type_name()
                        );
                    }
                }
                Err(PtouchError::Timeout) => {
                    debug!("Status read timeout (attempt {})", attempt + 1);
                    continue;
                }
                Err(e) => return Err(e),
            }

            if response.is_some() {
                break;
            }
            debug!(
                "Short status read ({} bytes, attempt {})",
                frames.len(),
                attempt + 1
            );
        }

        let Some(status) = response else {
            // Flush junk data before returning error
            self.flush_input()?;
            return Err(PtouchError::StatusError(format!(
                "Status packet too short: {} bytes (expected {})",
                frames.len(),
                STATUS_PACKET_SIZE
            )));
        };

        debug!(
            "Status: type={}, media_width={}mm, media_type={}, tape_color={}, text_color={}",
            status.status_type_name(),
            status.media_width,
            status.media_type_name(),
            status.tape_color_name(),
            status.text_color_name()
        );

        if status.has_error() {
            warn!("Printer reports error: {}", status.error_description());
        }

        // Resolve tape width to pixel count for this printer's resolution,
        // clamped to the head width (wide tapes exceed narrow heads).
        self.tape_width_px = self.profile.tape_width_px(status.media_width);
        if self.tape_width_px.is_none() && status.media_width != 0 {
            warn!("Unknown tape width: {} mm", status.media_width);
        }

        self.status = Some(status);

        // The unwrap is safe because we just assigned Some above
        Ok(self.status.as_ref().unwrap())
    }

    /// Print one label using a complete [`protocol::JobOptions`] specification.
    pub fn print_raster_with_job_options(
        &mut self,
        lines: &[Vec<u8>],
        opts: protocol::JobOptions,
    ) -> Result<()> {
        self.print_raster_job(lines, opts, self.profile.flags)
    }

    /// An explicit USB request applies only to this page. Keep the profile
    /// unchanged for status queries and subsequent automatic cutter choices.
    pub(crate) fn print_raster_with_precut(
        &mut self,
        lines: &[Vec<u8>],
        chain_print: bool,
        quality: protocol::PrintQuality,
    ) -> Result<()> {
        let flags = self.profile.flags | DeviceFlags::HAS_PRECUT;
        self.print_raster_job(
            lines,
            protocol::JobOptions {
                chain_print,
                precut: true,
                quality,
                ..Default::default()
            },
            flags,
        )
    }

    pub(crate) fn print_batch_page_with_precut(
        &mut self,
        lines: &[Vec<u8>],
        more_pages: bool,
        quality: protocol::PrintQuality,
    ) -> Result<()> {
        // A standalone --chain job can end without a following page. Only
        // change framing when the caller can guarantee a final page.
        if self.profile.name != "PT-E310BT" || !(more_pages || self.next_page) {
            return self.print_raster_with_precut(lines, more_pages, quality);
        }
        let flags =
            (self.profile.flags - DeviceFlags::D460BT_MAGIC) | DeviceFlags::E310BT_MULTIPAGE;
        self.print_raster_job(
            lines,
            protocol::JobOptions {
                chain_print: more_pages,
                precut: true,
                quality,
                ..Default::default()
            },
            flags,
        )
    }

    pub fn print_raster(
        &mut self,
        lines: &[Vec<u8>],
        chain_print: bool,
        precut: bool,
        half_cut: bool,
        special_tape: bool,
        quality: protocol::PrintQuality,
    ) -> Result<()> {
        self.print_raster_with_job_options(
            lines,
            protocol::JobOptions {
                chain_print,
                precut,
                half_cut,
                special_tape,
                quality,
                ..Default::default()
            },
        )
    }

    fn reset_between_pages(&mut self) -> Result<()> {
        if self.page_printed
            && self
                .profile
                .flags
                .contains(DeviceFlags::RESET_BETWEEN_PAGES)
        {
            self.init()?;
        }
        Ok(())
    }

    fn print_raster_job(
        &mut self,
        lines: &[Vec<u8>],
        opts: protocol::JobOptions,
        job_flags: DeviceFlags,
    ) -> Result<()> {
        if !self.initialized {
            return Err(PtouchError::NotInitialized);
        }

        let host_cut = job_flags.contains(DeviceFlags::HOST_CUT_MODE);
        let special = opts.special_tape || opts.cut_mode == protocol::CutMode::NoCut;
        let half = opts.half_cut || opts.cut_mode == protocol::CutMode::HalfCutCoil;
        if special && (opts.precut || half) {
            return Err(PtouchError::UnsupportedOperation(
                "Conflicting cutting options",
            ));
        }
        if (half || special) && !host_cut && !job_flags.uses_tze_page_settings() {
            return Err(PtouchError::UnsupportedOperation(
                "This printer cannot apply the selected cutting option",
            ));
        }
        if !host_cut && opts.cut_mode != protocol::CutMode::ContinuousStrip {
            return Err(PtouchError::UnsupportedOperation(
                "This printer does not support host cutting modes",
            ));
        }
        if half
            && self
                .status
                .as_ref()
                .is_some_and(|s| matches!(s.media_type, 0x03 | 0x04 | 0x11 | 0x17))
        {
            return Err(PtouchError::UnsupportedOperation(
                "This tape does not support half cuts",
            ));
        }
        if self.profile.flags.uses_tze_page_settings()
            && (lines.len() > 7086 || lines.iter().any(|line| line.len() != 16))
        {
            return Err(PtouchError::SendFailed(format!(
                "{} requires 16-byte lines and at most 7086 raster lines per label",
                self.profile.name
            )));
        }

        if let Some(status) = &self.status {
            print_status_is_ready(status)?;
            if self.profile.flags.contains(DeviceFlags::E550W_RASTER)
                && status.status_type == 0
                && !matches!(status.media_type, 0x01 | 0x03)
            {
                return Err(PtouchError::UnsupportedOperation(
                    "PT-E550W currently supports TZe tape only",
                ));
            }
        }

        let supports_quality = match opts.quality {
            protocol::PrintQuality::Standard => true,
            protocol::PrintQuality::HighRes => {
                self.profile.flags.contains(DeviceFlags::LEGACY_HIRES)
                    || self.profile.flags.contains(DeviceFlags::HOST_CUT_MODE)
            }
            protocol::PrintQuality::Draft => self.profile.flags.contains(DeviceFlags::LEGACY_HIRES),
        };
        if !supports_quality {
            return Err(PtouchError::UnsupportedQuality(
                self.profile.name.to_string(),
            ));
        }
        // Brother PT-E310BT/E510/E560BT Raster Command Reference p. 37:
        // "PT-E510 / E560BT support high-resolution printing only on laminated tape."
        // Include the Flexible ID variants verified on the PT-E560BT.
        if self.profile.flags.contains(DeviceFlags::HOST_CUT_MODE)
            && opts.quality == protocol::PrintQuality::HighRes
            && let Some(status) = &self.status
            && !status.supports_e560bt_high_res()
        {
            return Err(PtouchError::UnsupportedOperation(
                "Use Laminated or Flexible ID tape for 180x360 on PT-E560BT, or select 180x180 Standard",
            ));
        }

        if self.profile.dialect == Dialect::P300Bt {
            let status = self.status.as_ref().ok_or(PtouchError::NotInitialized)?;
            if (opts.chain_print && !self.profile.supports_chain())
                || (opts.precut && !self.profile.supports_precut())
            {
                return Err(PtouchError::UnsupportedOperation(
                    "PT-P300BT has a manual cutter and prints each label separately",
                ));
            }
            let job = p300bt::build_print_job(lines, status, opts.chain_print)?;
            let started = Instant::now();
            let result = self
                .send_job(job)
                .and_then(|_| self.receive_p300bt_completion(started));
            if result.is_err() {
                self.initialized = false;
            }
            return result;
        }

        self.reset_between_pages()?;
        let effective_opts = protocol::JobOptions {
            media_width: self
                .prepared_width_mm
                .or_else(|| self.status.as_ref().map(|s| s.media_width))
                .unwrap_or(opts.media_width),
            ..opts
        };

        // Send one page at a time and wait for the printer's phase-change
        // handshake (`Printing` -> `Printing completed` -> `Waiting to receive`)
        // before transmitting the next page, per Brother's PT-E560BT Raster
        // Command Reference §6.4 ("Buffered printing normal flow for
        // USB/Bluetooth connection"). Concatenating multiple pages into a
        // single write burst violates §1 step 3 ("No command can be sent ...
        // until completion is confirmed") and overflows the printer's ~1.6 KB
        // Bluetooth receive buffer mid-batch, stalling the printer on
        // "Receiving...".
        let job = protocol::build_print_page(lines, job_flags, &effective_opts, self.next_page);
        let chained = job.last().is_some_and(|c| c == &[0x0C]);
        let header_hex: Vec<String> = job
            .iter()
            .take_while(|c| c.first() != Some(&0x47) && *c != &[0x5a])
            .map(|c| {
                c.iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        let non_blank_lines = job.iter().filter(|c| c.first() == Some(&0x47)).count();
        let feed_dpi = if self.profile.flags.contains(DeviceFlags::HOST_CUT_MODE)
            && effective_opts.quality == protocol::PrintQuality::HighRes
        {
            u32::from(self.profile.dpi) * 2
        } else {
            u32::from(self.profile.dpi)
        };
        info!(
            "Print job: model={}, tape={}mm, input_lines={}, non_blank={}, length={:.2}mm, feed_dpi={}, quality={:?}, cut={:?}, chain={}, next_page={}, wire_bytes={}, headers=[{}], final={:02x?}",
            self.profile.name,
            effective_opts.media_width,
            lines.len(),
            non_blank_lines,
            lines.len() as f64 * 25.4 / f64::from(feed_dpi),
            feed_dpi,
            effective_opts.quality,
            effective_opts.cut_mode,
            chained,
            self.next_page,
            job.iter().map(Vec::len).sum::<usize>(),
            header_hex.join(" | "),
            job.last().unwrap_or(&Vec::new())
        );
        let started = Instant::now();
        if let Err(error) = self.send_job(job) {
            self.initialized = false;
            return Err(error);
        }

        let result = if self
            .profile
            .flags
            .contains(DeviceFlags::WAIT_FOR_RECEIVE_READY)
        {
            self.wait_until_ready(started)
        } else {
            self.receive_print_completion(started)
        };
        if result.is_err() {
            self.initialized = false;
        } else {
            self.next_page = chained;
            self.page_printed = true;
            // Per Brother PT-E560BT Raster Reference §2.2.3 (item 17) & §5,
            // reset the dynamic command mode back to default (`ESC i a FF`)
            // after the final page finishes so subsequent connections start
            // from the same clean state as power-on.
            if !chained && self.profile.flags.contains(DeviceFlags::HOST_CUT_MODE) {
                match self.send(&protocol::cmd_reset_command_mode()) {
                    Ok(()) => info!("Sent ESC i a FF (reset dynamic command mode to default)"),
                    Err(err) => warn!("Post-job ESC i a FF reset skipped: {err}"),
                }
            }
        }
        result
    }
    /// Feed tape forward and cut.
    ///
    /// Prints a minimal blank strip (a few blank raster lines) then
    /// ejects and cuts. The printer needs actual raster data to engage
    /// the feed mechanism.
    pub fn feed_and_cut(&mut self) -> Result<()> {
        if self.profile.dialect == Dialect::P300Bt {
            return Err(PtouchError::UnsupportedOperation(
                "PT-P300BT has a manual cutter",
            ));
        }
        if !self.initialized {
            return Err(PtouchError::NotInitialized);
        }

        if let Some(status) = &self.status {
            print_status_is_ready(status)?;
        }

        self.reset_between_pages()?;
        // One blank line makes the printer engage the feed mechanism.
        let lines = vec![protocol::rasterline_blank(self.profile.raster_width_px)];
        let opts = protocol::JobOptions {
            media_width: self
                .prepared_width_mm
                .or_else(|| self.status.as_ref().map(|s| s.media_width))
                .unwrap_or(0),
            precut: self.profile.flags.contains(DeviceFlags::E550W_RASTER),
            ..protocol::JobOptions::default()
        };

        let job = protocol::build_print_page(&lines, self.profile.flags, &opts, self.next_page);
        let started = Instant::now();
        if let Err(error) = self.send_job(job) {
            self.initialized = false;
            return Err(error);
        }

        if self
            .profile
            .flags
            .contains(DeviceFlags::WAIT_FOR_RECEIVE_READY)
        {
            if let Err(error) = self.wait_until_ready(started) {
                self.initialized = false;
                return Err(error);
            }
        } else if let Err(error) = self.receive_print_completion(started) {
            self.initialized = false;
            return Err(error);
        }
        info!("Feed and cut");
        self.next_page = false;
        // The blank strip also ends a page on the PT-D610BT.
        self.page_printed = true;
        Ok(())
    }

    fn send_job(&self, job: Vec<Vec<u8>>) -> Result<()> {
        // On Bluetooth RFCOMM (`SOCK_STREAM`) for PT-E560BT, sending 800+ tiny
        // 1..10-byte `send()` calls floods the printer's embedded SPP controller
        // with fragmented frames (~4 KB/s). Coalesce consecutive raster lines
        // into <= 256-byte frames while keeping control headers and the final
        // page command (`0x0C`/`0x1A`) as distinct writes.
        let coalesce_bt_raster =
            self.profile.bluetooth && self.profile.flags.contains(DeviceFlags::HOST_CUT_MODE);
        const BT_RASTER_FRAME_BYTES: usize = 256;

        let frames: Vec<(Vec<u8>, usize)> = if coalesce_bt_raster {
            let mut out: Vec<(Vec<u8>, usize)> = Vec::with_capacity(job.len() / 16 + 16);
            let mut pending_buf: Vec<u8> = Vec::with_capacity(BT_RASTER_FRAME_BYTES);
            let mut pending_lines: usize = 0;
            for chunk in job {
                let is_raster = chunk.first() == Some(&0x47) || chunk == [0x5a];
                if is_raster {
                    if !pending_buf.is_empty()
                        && pending_buf.len() + chunk.len() > BT_RASTER_FRAME_BYTES
                    {
                        out.push((
                            std::mem::replace(
                                &mut pending_buf,
                                Vec::with_capacity(BT_RASTER_FRAME_BYTES),
                            ),
                            pending_lines,
                        ));
                        pending_lines = 0;
                    }
                    pending_buf.extend_from_slice(&chunk);
                    pending_lines += 1;
                } else {
                    if !pending_buf.is_empty() {
                        out.push((
                            std::mem::replace(
                                &mut pending_buf,
                                Vec::with_capacity(BT_RASTER_FRAME_BYTES),
                            ),
                            pending_lines,
                        ));
                        pending_lines = 0;
                    }
                    out.push((chunk, 0));
                }
            }
            if !pending_buf.is_empty() {
                out.push((pending_buf, pending_lines));
            }
            out
        } else {
            job.into_iter()
                .map(|chunk| {
                    let lines = usize::from(chunk.first() == Some(&0x47) || chunk == [0x5a]);
                    (chunk, lines)
                })
                .collect()
        };

        let start = Instant::now();
        let total_chunks = frames.len();
        let mut sent_bytes = 0usize;
        let mut sent_lines = 0usize;
        let mut next_progress_lines = 256usize;
        for (index, (chunk, chunk_lines)) in frames.into_iter().enumerate() {
            self.cancellation.check()?;
            let remaining = self
                .job_timeout
                .checked_sub(start.elapsed())
                .filter(|duration| *duration >= PRINT_STATUS_MIN_POLL_TIMEOUT)
                .ok_or(PtouchError::Timeout)?;
            let transfer_timeout = match self.profile.dialect {
                Dialect::Raster => PRINT_TRANSFER_TIMEOUT,
                Dialect::P300Bt => TRANSFER_TIMEOUT,
            };
            let command_started = Instant::now();
            if let Err(error) = self.transport.send(&chunk, remaining.min(transfer_timeout)) {
                warn!(
                    "Print transfer stopped at frame {}/{}, after {} raster lines and {} bytes ({:.3}s elapsed, frame_len={}, head={:02x?}): {}",
                    index + 1,
                    total_chunks,
                    sent_lines,
                    sent_bytes,
                    start.elapsed().as_secs_f64(),
                    chunk.len(),
                    &chunk[..chunk.len().min(20)],
                    error
                );
                // Probe briefly for any asynchronous 32-byte error/status frame
                // the printer may have sent back while our write was blocked.
                let mut rx = [0u8; STATUS_PACKET_SIZE * 2];
                match self.transport.receive(&mut rx, Duration::from_millis(250)) {
                    Ok(n) if n > 0 => {
                        let slice = &rx[..n.min(rx.len())];
                        if slice.len() >= STATUS_PACKET_SIZE
                            && let Some(st) =
                                PrinterStatus::from_bytes(&slice[..STATUS_PACKET_SIZE])
                        {
                            warn!(
                                "Printer RX after write failure ({} B): type={} phase={:#04x}/{:#06x} err1={:#04x} err2={:#04x} ({}) raw={:02x?}",
                                n,
                                st.status_type_name(),
                                st.phase_type,
                                st.phase_number(),
                                st.error_info_1,
                                st.error_info_2,
                                st.error_description(),
                                slice
                            );
                        } else {
                            warn!("Printer RX after write failure ({} B): {:02x?}", n, slice);
                        }
                    }
                    Ok(_) => warn!("Printer RX after write failure: 0 bytes"),
                    Err(rx_err) => warn!("Printer RX probe after write failure: {}", rx_err),
                }
                return Err(error);
            }
            if command_started.elapsed() >= Duration::from_millis(250) {
                info!(
                    "Frame {}/{} resumed after {:.3}s flow control (sent {} lines, {} bytes)",
                    index + 1,
                    total_chunks,
                    command_started.elapsed().as_secs_f64(),
                    sent_lines,
                    sent_bytes
                );
            }
            sent_bytes += chunk.len();
            sent_lines += chunk_lines;
            if sent_lines >= next_progress_lines {
                info!(
                    "Sent {} raster lines, {} bytes ({:.3}s)",
                    sent_lines,
                    sent_bytes,
                    start.elapsed().as_secs_f64()
                );
                while next_progress_lines <= sent_lines {
                    next_progress_lines += 256;
                }
            }
        }
        info!(
            "Sent all {} frames, {} raster lines, {} bytes in {:.3}s; awaiting device status",
            total_chunks,
            sent_lines,
            sent_bytes,
            start.elapsed().as_secs_f64()
        );
        Ok(())
    }

    fn wait_until_ready(&mut self, started: Instant) -> Result<()> {
        let remaining = self
            .job_timeout
            .checked_sub(started.elapsed())
            .unwrap_or_default();
        let result = receive_print_status_bounded(
            self.profile,
            |buf, timeout| self.receive_with_timeout(buf, timeout),
            PRINT_STATUS_IDLE_TIMEOUT,
            remaining,
        );
        match result {
            Ok(status) => {
                self.status = Some(status);
                Ok(())
            }
            Err(PtouchError::Timeout) => Err(PtouchError::CompletionUnknown),
            Err(PtouchError::Bluetooth(error)) => {
                warn!("Bluetooth disconnected while waiting for print confirmation: {error}");
                Err(PtouchError::CompletionUnknown)
            }
            Err(error) => Err(error),
        }
    }

    /// Models without a readiness handshake still need a completion notification.
    fn receive_print_completion(&mut self, job_started: Instant) -> Result<()> {
        let started = Instant::now();
        let completion_timeout = self
            .job_timeout
            .checked_sub(job_started.elapsed())
            .unwrap_or_default();
        let completion_timeout = if self.profile.flags.contains(DeviceFlags::E550W_RASTER) {
            completion_timeout.min(PRINT_STATUS_IDLE_TIMEOUT)
        } else {
            completion_timeout
        };
        let mut frames = StatusFrameBuffer::new();
        loop {
            let remaining = completion_timeout
                .checked_sub(started.elapsed())
                .filter(|duration| *duration >= PRINT_STATUS_MIN_POLL_TIMEOUT)
                .ok_or(PtouchError::CompletionUnknown)?;
            let mut response = [0u8; STATUS_PACKET_SIZE];
            match self.receive_with_timeout(&mut response, remaining.min(PRINT_STATUS_POLL_TIMEOUT))
            {
                Ok(n) if n > response.len() => {
                    return Err(PtouchError::StatusError("Invalid transport length".into()));
                }
                Ok(0) => std::thread::sleep(ZERO_LENGTH_TRANSFER_DELAY),
                Ok(n) => {
                    frames.push(&response[..n]);
                    if let Some(packet) = frames.pop() {
                        let status = parse_status_packet(&packet, "Invalid completion header")?;
                        self.profile.check_status_identity(&status)?;
                        if self.profile.flags.contains(DeviceFlags::E550W_RASTER)
                            && status.model_code != 0x66
                        {
                            return Err(PtouchError::StatusError(
                                "Unexpected PT-E550W completion model code".into(),
                            ));
                        }
                        // Streaming models can report a receiving phase between
                        // internal buffers, before the final raster data prints.
                        // Only a completion notification confirms this page.
                        print_status_is_ready(&status)?;
                        if status.status_type == 1 {
                            self.status = Some(status);
                            return Ok(());
                        }
                    }
                }
                Err(PtouchError::Timeout) => {}
                Err(PtouchError::Bluetooth(_)) => return Err(PtouchError::CompletionUnknown),
                Err(error) => return Err(error),
            }
        }
    }

    fn get_bluetooth_status(&mut self) -> Result<&PrinterStatus> {
        self.send(&protocol::cmd_status_request())?;
        let transport = &self.transport;
        let cancellation = &self.cancellation;
        let status = read_bluetooth_status(
            self.profile,
            &mut self.status_frames,
            |buf, timeout| {
                cancellation.check()?;
                transport.receive(buf, timeout)
            },
            Duration::from_secs(10),
            false,
        )?;
        self.tape_width_px = self.profile.tape_width_px(status.media_width);
        self.status = Some(status);
        Ok(self.status.as_ref().unwrap())
    }

    fn receive_p300bt_completion(&mut self, started: Instant) -> Result<()> {
        // A fixed total deadline; phase changes alone never complete the job.
        let transport = &self.transport;
        let cancellation = &self.cancellation;
        self.status = Some(read_bluetooth_status(
            self.profile,
            &mut self.status_frames,
            |buf, timeout| {
                cancellation.check()?;
                transport.receive(buf, timeout)
            },
            self.job_timeout
                .saturating_sub(started.elapsed())
                .min(Duration::from_secs(60)),
            true,
        )?);
        Ok(())
    }

    pub(crate) fn close(self) -> Result<()> {
        self.transport.close()?;
        info!("Device closed: {}", self.profile.name);
        Ok(())
    }
}

fn read_bluetooth_status<F>(
    profile: ModelProfile,
    frames: &mut StatusFrameBuffer,
    mut receive: F,
    timeout: Duration,
    wait_for_completion: bool,
) -> Result<PrinterStatus>
where
    F: FnMut(&mut [u8], Duration) -> Result<usize>,
{
    let start = Instant::now();
    let mut reply = None;
    loop {
        while let Some(packet) = frames.pop() {
            let status = parse_status_packet(&packet, "Invalid Bluetooth status header")?;
            profile.check_status_identity(&status)?;
            if wait_for_completion {
                print_status_is_ready(&status)?;
                if status.status_type == 1 {
                    return Ok(status);
                }
            } else if status.has_error() || matches!(status.status_type, 2 | 4) {
                return Ok(status);
            } else if status.status_type == 0 {
                // P300BT keeps this buffer for completion. The raster models
                // start a new reader after sending the page, so first check
                // notifications that arrived with the reply for faults.
                if profile.dialect == Dialect::P300Bt {
                    return Ok(status);
                }
                reply = Some(status);
            }
        }
        if frames.len() == 0
            && let Some(status) = reply.take()
        {
            return Ok(status);
        }
        let remaining = timeout
            .checked_sub(start.elapsed())
            .filter(|d| !d.is_zero())
            .ok_or(PtouchError::Timeout)?;
        // Finish a partial trailing notification without starting another one.
        let mut bytes = [0u8; STATUS_PACKET_SIZE * 4];
        let limit = if reply.is_some() {
            STATUS_PACKET_SIZE - frames.len()
        } else {
            bytes.len()
        };
        match receive(
            &mut bytes[..limit],
            remaining.min(PRINT_STATUS_POLL_TIMEOUT),
        ) {
            Ok(n) if n > limit => {
                return Err(PtouchError::StatusError(
                    "Transport returned more bytes than the receive buffer".into(),
                ));
            }
            Ok(0) => std::thread::sleep(ZERO_LENGTH_TRANSFER_DELAY),
            Ok(n) => frames.push(&bytes[..n]),
            Err(PtouchError::Timeout) => {}
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
fn usb_profile(flags: DeviceFlags) -> ModelProfile {
    ModelProfile {
        dialect: Dialect::Raster,
        bluetooth: false,
        status_model: None,
        name: "Test USB",
        raster_width_px: 128,
        dpi: 180,
        flags,
    }
}

#[cfg(test)]
fn receive_print_status<F>(receive: F) -> Result<PrinterStatus>
where
    F: FnMut(&mut [u8], Duration) -> Result<usize>,
{
    receive_print_status_bounded(
        usb_profile(DeviceFlags::NONE),
        receive,
        PRINT_STATUS_IDLE_TIMEOUT,
        Duration::from_secs(600),
    )
}

/// Bounded drain shared by USB and Bluetooth. Non-timeout errors are preserved.
fn drain_input<F>(mut receive: F, timeout: Duration, byte_limit: usize) -> Result<()>
where
    F: FnMut(&mut [u8], Duration) -> Result<usize>,
{
    let started = Instant::now();
    let mut total = 0usize;
    let mut bytes = [0u8; 64];
    loop {
        let remaining = timeout
            .checked_sub(started.elapsed())
            .filter(|duration| *duration >= PRINT_STATUS_MIN_POLL_TIMEOUT)
            .ok_or(PtouchError::InputNotIdle)?;
        match receive(&mut bytes, remaining) {
            Ok(0) | Err(PtouchError::Timeout) => return Ok(()),
            Ok(n) if n > bytes.len() => {
                return Err(PtouchError::StatusError(
                    "Transport returned more bytes than the receive buffer".into(),
                ));
            }
            Ok(n) => {
                total += n;
                if total >= byte_limit {
                    return Err(PtouchError::InputNotIdle);
                }
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
fn receive_print_status_with_timeout<F>(receive: F, idle_timeout: Duration) -> Result<PrinterStatus>
where
    F: FnMut(&mut [u8], Duration) -> Result<usize>,
{
    receive_print_status_bounded(
        usb_profile(DeviceFlags::NONE),
        receive,
        idle_timeout,
        Duration::from_secs(600),
    )
}

fn receive_print_status_bounded<F>(
    profile: ModelProfile,
    mut receive: F,
    idle_timeout: Duration,
    total_timeout: Duration,
) -> Result<PrinterStatus>
where
    F: FnMut(&mut [u8], Duration) -> Result<usize>,
{
    let started = Instant::now();
    let mut last_transfer = Instant::now();
    let mut frames = StatusFrameBuffer::new();
    // While a manual-cutter printer waits for the tape to be cut nothing
    // arrives, so only the job deadline applies.
    let mut waiting_for_cut = false;

    loop {
        let remaining = if waiting_for_cut {
            idle_timeout
        } else {
            match idle_timeout.checked_sub(last_transfer.elapsed()) {
                Some(remaining) => remaining,
                None => return Err(PtouchError::Timeout),
            }
        };

        let total_remaining = total_timeout
            .checked_sub(started.elapsed())
            .filter(|duration| *duration >= PRINT_STATUS_MIN_POLL_TIMEOUT)
            .ok_or(PtouchError::Timeout)?;
        let remaining = remaining.min(total_remaining);
        let mut transfer = [0u8; STATUS_PACKET_SIZE];
        let read_timeout = remaining
            .min(PRINT_STATUS_POLL_TIMEOUT)
            .max(PRINT_STATUS_MIN_POLL_TIMEOUT);
        let read = match receive(&mut transfer, read_timeout) {
            Ok(read) => read,
            Err(PtouchError::Timeout) => {
                debug!("No print status available yet");
                continue;
            }
            Err(error) => return Err(error),
        };

        if read > transfer.len() {
            return Err(PtouchError::StatusError(format!(
                "USB read reported {} bytes for a {}-byte buffer",
                read,
                transfer.len()
            )));
        }

        // A successful zero-byte bulk transfer is USB framing, not a Brother
        // status packet. Keep waiting within the overall deadline.
        if read == 0 {
            debug!("Ignoring zero-length USB transfer after print");
            std::thread::sleep(ZERO_LENGTH_TRANSFER_DELAY);
            continue;
        }

        // Real bytes mean the job is still alive. Restart the idle deadline so
        // a label that feeds for a long time is not cut short mid-print.
        last_transfer = Instant::now();

        frames.push(&transfer[..read]);
        if frames.len() < STATUS_PACKET_SIZE {
            debug!(
                "Accumulated {} of {} print-status bytes",
                frames.len(),
                STATUS_PACKET_SIZE
            );
            continue;
        }

        let Some(response) = frames.pop() else {
            continue;
        };
        let status = parse_status_packet(&response, "Invalid status header after print")?;
        profile.check_status_identity(&status)?;

        info!(
            "Print status ({:.3}s): type={}, phase_type={:#04x}, phase={:#04x}{:02x}, err1={:#04x}, err2={:#04x}, notification={:#04x}",
            started.elapsed().as_secs_f64(),
            status.status_type_name(),
            status.phase_type,
            status.phase_number_hi,
            status.phase_number_lo,
            status.error_info_1,
            status.error_info_2,
            status.notification_number
        );

        if status.is_cut_wait_started() {
            info!("Printer is waiting for the tape to be cut");
            waiting_for_cut = true;
        } else if status.is_cut_wait_finished() {
            debug!("Tape cut, printer continues");
            waiting_for_cut = false;
        }

        if print_status_is_ready(&status)? {
            debug!("Printer is ready to receive the next page");
            return Ok(status);
        }
    }
}

struct StatusFrameBuffer {
    pending: Vec<u8>,
}

impl StatusFrameBuffer {
    fn new() -> Self {
        Self {
            pending: Vec::with_capacity(STATUS_PACKET_SIZE * 2),
        }
    }

    fn push(&mut self, bytes: &[u8]) {
        self.pending.extend_from_slice(bytes);
    }

    fn clear(&mut self) {
        self.pending.clear();
    }

    fn len(&self) -> usize {
        self.pending.len()
    }

    fn pop(&mut self) -> Option<[u8; STATUS_PACKET_SIZE]> {
        if self.pending.len() < STATUS_PACKET_SIZE {
            return None;
        }

        let mut frame = [0u8; STATUS_PACKET_SIZE];
        frame.copy_from_slice(&self.pending[..STATUS_PACKET_SIZE]);
        self.pending.drain(..STATUS_PACKET_SIZE);
        Some(frame)
    }
}

fn parse_status_packet(
    response: &[u8; STATUS_PACKET_SIZE],
    invalid_header_message: &str,
) -> Result<PrinterStatus> {
    debug!("Raw printer status: {:02x?}", response);
    let status = PrinterStatus::from_bytes(response)
        .ok_or_else(|| PtouchError::StatusError("Failed to parse status packet".to_string()))?;

    if status.print_head_mark != 0x80 || status.size != 0x20 {
        return Err(PtouchError::StatusError(format!(
            "{}: mark={:#04x} size={:#04x}",
            invalid_header_message, status.print_head_mark, status.size
        )));
    }

    Ok(status)
}

pub(crate) fn print_status_is_ready(status: &PrinterStatus) -> Result<bool> {
    if status.has_error() || status.status_type == 0x02 {
        return Err(PtouchError::StatusError(status.error_description()));
    }

    if status.status_type == 0x04 {
        return Err(PtouchError::StatusError("Printer turned off".to_string()));
    }

    Ok(status.is_waiting_to_receive())
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    #[test]
    fn drain_rejects_continuous_input_and_preserves_transport_errors() {
        let mut reads = 0;
        let result = drain_input(
            |buf, timeout| {
                assert!(!timeout.is_zero());
                reads += 1;
                buf.fill(0xff);
                Ok(buf.len())
            },
            Duration::from_secs(1),
            128,
        );
        assert!(matches!(result, Err(PtouchError::InputNotIdle)));
        assert_eq!(reads, 2);
        assert!(matches!(
            drain_input(
                |_, _| Err(PtouchError::UsbError(rusb::Error::NoDevice)),
                Duration::from_secs(1),
                128
            ),
            Err(PtouchError::UsbError(rusb::Error::NoDevice))
        ));
        assert!(drain_input(|buf, _| Ok(buf.len() + 1), Duration::from_secs(1), 128).is_err());
    }

    #[test]
    fn repeated_printing_status_cannot_extend_total_job_deadline() {
        let packet = status_packet(6, 1);
        let mut reads = 0;
        let result = receive_print_status_bounded(
            usb_profile(DeviceFlags::NONE),
            |buf, _| {
                reads += 1;
                if reads > 1000 {
                    return Err(PtouchError::UnsupportedOperation("test watchdog"));
                }
                std::thread::sleep(Duration::from_millis(1));
                buf.copy_from_slice(&packet);
                Ok(packet.len())
            },
            Duration::from_secs(1),
            Duration::from_millis(10),
        );
        assert!(matches!(result, Err(PtouchError::Timeout)));
    }

    #[test]
    fn cancellation_stops_initialization_before_any_write() {
        let mut session = usb_session(DeviceFlags::NONE);
        session.cancellation.cancel();
        assert!(matches!(session.init(), Err(PtouchError::Cancelled)));
        assert!(session.transport.writes.borrow().is_empty());
    }

    #[test]
    fn unconfirmed_readiness_stops_later_pages() {
        let mut session = usb_session(DeviceFlags::WAIT_FOR_RECEIVE_READY);
        session.init().unwrap();
        session.job_timeout = Duration::from_millis(5);
        let result = session.print_raster(
            &[vec![0; 16]],
            true,
            false,
            false,
            false,
            protocol::PrintQuality::Standard,
        );
        assert!(matches!(result, Err(PtouchError::CompletionUnknown)));
        let writes = session.transport.writes.borrow().len();
        assert!(matches!(
            session.print_raster(
                &[vec![0; 16]],
                false,
                false,
                false,
                false,
                protocol::PrintQuality::Standard
            ),
            Err(PtouchError::NotInitialized)
        ));
        assert_eq!(session.transport.writes.borrow().len(), writes);
    }

    fn status_packet(status_type: u8, phase_type: u8) -> [u8; STATUS_PACKET_SIZE] {
        let mut packet = [0u8; STATUS_PACKET_SIZE];
        packet[0] = 0x80;
        packet[1] = 0x20;
        packet[18] = status_type;
        packet[19] = phase_type;
        packet
    }

    struct ScriptedTransport {
        writes: std::cell::RefCell<Vec<Vec<u8>>>,
        fail_on_write: std::cell::Cell<Option<usize>>,
        reads: std::cell::RefCell<VecDeque<Vec<u8>>>,
        first_read_delay: std::cell::Cell<Duration>,
        write_timeouts: std::cell::RefCell<Vec<Duration>>,
        status_reply: std::cell::Cell<Option<[u8; STATUS_PACKET_SIZE]>>,
        suppress_status: std::cell::Cell<bool>,
        status_chunks: std::cell::RefCell<Option<Vec<Vec<u8>>>>,
        replies_after_page: std::cell::RefCell<Vec<Vec<u8>>>,
        // Prove the session works with a transport that cannot cross threads.
        _owner: std::rc::Rc<()>,
    }
    impl ScriptedTransport {
        fn new() -> Self {
            Self {
                writes: Default::default(),
                fail_on_write: Default::default(),
                reads: Default::default(),
                first_read_delay: Default::default(),
                write_timeouts: Default::default(),
                status_reply: Default::default(),
                suppress_status: Default::default(),
                status_chunks: Default::default(),
                replies_after_page: Default::default(),
                _owner: std::rc::Rc::new(()),
            }
        }
    }
    impl Transport for ScriptedTransport {
        fn send(&self, data: &[u8], timeout: Duration) -> Result<()> {
            self.writes.borrow_mut().push(data.to_vec());
            self.write_timeouts.borrow_mut().push(timeout);
            if self.fail_on_write.get() == Some(self.writes.borrow().len()) {
                return Err(PtouchError::SendFailed("Injected transfer failure".into()));
            }
            if data == [0x1a] {
                let replies = self.replies_after_page.borrow().clone();
                self.reads.borrow_mut().extend(replies);
            }
            if data == [0x1b, 0x69, 0x53] {
                if self.suppress_status.get() {
                    return Ok(());
                }
                if let Some(chunks) = self.status_chunks.borrow_mut().take() {
                    self.reads.borrow_mut().extend(chunks);
                    return Ok(());
                }
                let mut packet = status_packet(0, 0);
                packet[2] = 0x42;
                packet[3] = 0x30;
                packet[4] = 0x72;
                packet[10] = 12;
                let packet = self.status_reply.take().unwrap_or(packet);
                self.reads
                    .borrow_mut()
                    .extend([packet[..11].to_vec(), packet[11..].to_vec()]);
            }
            Ok(())
        }
        fn receive(&self, buf: &mut [u8], _timeout: Duration) -> Result<usize> {
            std::thread::sleep(self.first_read_delay.replace(Duration::ZERO));
            let bytes = self
                .reads
                .borrow_mut()
                .pop_front()
                .ok_or(PtouchError::Timeout)?;
            buf[..bytes.len()].copy_from_slice(&bytes);
            Ok(bytes.len())
        }
        fn close(self) -> Result<()> {
            Ok(())
        }
    }
    fn usb_session(flags: DeviceFlags) -> PrinterSession<ScriptedTransport> {
        PrinterSession::new(ScriptedTransport::new(), usb_profile(flags))
    }

    fn e550w_session() -> PrinterSession<ScriptedTransport> {
        let info = crate::device::find_device(0x04f9, 0x2060).unwrap();
        let session = PrinterSession::new(ScriptedTransport::new(), info.into());
        session.transport.suppress_status.set(true);
        session
    }

    #[test]
    fn info_matches_across_transports_and_uses_the_active_tape_table() {
        for (device, bt, model, mm, pixels, margin, extra_flags) in [
            (
                crate::device::PT_D610BT,
                ModelProfile::d610bt_bluetooth(),
                0x7c,
                12,
                76,
                2.0,
                DeviceFlags::AUTO_STATUS_NOTIFICATION,
            ),
            (
                crate::device::PT_P710BT,
                ModelProfile::p710bt_bluetooth(),
                0x76,
                24,
                128,
                3.0,
                DeviceFlags::P700_INIT | DeviceFlags::USE_INFO_CMD | DeviceFlags::P710BT_RASTER,
            ),
        ] {
            let mut reply = status_packet(0, 0);
            reply[2..5].copy_from_slice(&[0x42, 0x30, model]);
            reply[10..12].copy_from_slice(&[mm, 1]);
            reply[24..26].copy_from_slice(&[0x0b, 8]);
            reply[31] = 0xa5;
            let mut usb = PrinterSession::new(ScriptedTransport::new(), (&device).into());
            let mut bluetooth = PrinterSession::new(ScriptedTransport::new(), bt);
            let mut expected = PrinterInfo {
                model_name: device.name,
                dpi: 180,
                raster_width_px: 128,
                flags: device.flags,
                supports_chain: true,
                supports_precut: true,
                status: PrinterStatus::from_bytes(&reply),
                tape_width_px: Some(pixels),
                tape: Some(crate::TapeInfo {
                    width_mm: mm,
                    pixels,
                    margin_mm: margin,
                }),
            };
            for session in [&mut usb, &mut bluetooth] {
                let mut stale = reply;
                stale[18] = 5;
                session
                    .transport
                    .reads
                    .borrow_mut()
                    .push_back(stale.to_vec());
                let stream = [stale, reply].concat();
                let chunk = if session.profile.bluetooth { 60 } else { 23 };
                *session.transport.status_chunks.borrow_mut() =
                    Some(stream.chunks(chunk).map(<[u8]>::to_vec).collect());
                let snapshot = session.query_info().unwrap();
                assert_eq!(snapshot, expected);
                assert_eq!(session.status(), snapshot.status.as_ref());
                assert!(!session.is_initialized());
                assert_eq!(
                    *session.transport.writes.borrow(),
                    [protocol::cmd_status_request()]
                );
                expected.flags |= extra_flags;
                if device.pid == crate::device::PT_D610BT.pid {
                    expected.flags.remove(
                        DeviceFlags::WAIT_FOR_RECEIVE_READY | DeviceFlags::RESET_BETWEEN_PAGES,
                    );
                }

                let mut wrong = reply;
                wrong[4] ^= 1;
                session.transport.status_reply.set(Some(wrong));
                assert!(matches!(
                    session.query_info(),
                    Err(PtouchError::StatusError(_))
                ));
                assert_eq!(snapshot.status.unwrap().to_bytes(), reply);
            }
            if model == 0x76 {
                reply[10] = 12;
                for (session, width) in [(&mut usb, 76), (&mut bluetooth, 70)] {
                    session.transport.status_reply.set(Some(reply));
                    let info = session.query_info().unwrap();
                    assert_eq!(info.tape_width_px, Some(width));
                    assert_eq!(info.tape.unwrap().pixels, width);
                }
            }
        }
    }

    #[test]
    fn info_omits_unverified_dimensions_and_preserves_faults() {
        let mut session = PrinterSession::new(ScriptedTransport::new(), ModelProfile::P300BT);
        let mut packet = p300bt_packet(0, 0);
        packet[11] = 1;
        session.transport.status_reply.set(Some(packet));
        let info = session.query_info().unwrap();
        assert_eq!((info.tape_width_px, info.tape), (Some(64), None));
        assert!(!info.supports_chain && !info.supports_precut);

        let mut session = e550w_session();
        let info = session.query_info().unwrap();
        assert_eq!(
            (info.status, info.tape_width_px, info.tape),
            (None, None, None)
        );
        session.transport.suppress_status.set(false);
        packet[4] = 0x66;
        for (kind, media, width) in [(2, 1, Some(70)), (4, 1, Some(70)), (0, 0x11, None)] {
            packet[11] = media;
            packet[18] = kind;
            session.transport.status_reply.set(Some(packet));
            let info = session.query_info().unwrap();
            assert_eq!(info.status.unwrap().to_bytes(), packet);
            assert_eq!(info.tape_width_px, width);
            assert_eq!(info.tape.map(|t| t.pixels), width);
            session.transport.status_reply.set(Some(packet));
            assert!(session.prepare_print(Some(12)).is_err());
        }
        assert!(
            session
                .transport
                .writes
                .borrow()
                .iter()
                .all(|cmd| cmd == &protocol::cmd_status_request())
        );
    }

    #[test]
    fn bluetooth_raster_queries_keep_faults_that_follow_an_idle_reply() {
        for profile in [
            ModelProfile::p710bt_bluetooth(),
            ModelProfile::d610bt_bluetooth(),
        ] {
            let mut idle = p300bt_packet(0, 0);
            idle[4] = profile.status_model.unwrap();
            idle[11] = 1;
            let mut ready = idle;
            ready[18] = 6;
            let mut fault = idle;
            fault[18] = 2;
            fault[9] = 0x10;
            for prefix in 1..=STATUS_PACKET_SIZE {
                let mut session = PrinterSession::new(ScriptedTransport::new(), profile);
                let mut chunks = vec![[idle.as_slice(), &ready, &fault[..prefix]].concat()];
                if prefix < STATUS_PACKET_SIZE {
                    chunks.push(fault[prefix..].to_vec());
                }
                session.transport.status_chunks.replace(Some(chunks));
                let error = session.init().unwrap_err();
                assert!(
                    matches!(error, PtouchError::StatusError(ref s) if s.contains("Cover open"))
                );
                assert!(!session.is_initialized());
                assert_eq!(session.transport.writes.borrow().len(), 2);
            }
        }
    }

    #[test]
    fn bluetooth_faults_survive_queries_and_block_initialization_and_completion() {
        for profile in [
            ModelProfile::p710bt_bluetooth(),
            ModelProfile::d610bt_bluetooth(),
        ] {
            for (kind, bits) in [(0, 0x20), (2, 0), (4, 0)] {
                let mut packet = p300bt_packet(kind, 0);
                packet[4] = profile.status_model.unwrap();
                packet[9] = bits;
                packet[11] = 1;
                let mut session = PrinterSession::new(ScriptedTransport::new(), profile);
                session.transport.status_reply.set(Some(packet));
                assert_eq!(
                    session.query_info().unwrap().status.unwrap().to_bytes(),
                    packet
                );
                session.transport.status_reply.set(Some(packet));
                assert!(matches!(session.init(), Err(PtouchError::StatusError(_))));
                assert_eq!(
                    *session.transport.writes.borrow(),
                    [
                        protocol::cmd_status_request(),
                        protocol::cmd_init(),
                        protocol::cmd_status_request()
                    ]
                );
                assert!(!session.is_initialized());
                let mut idle = packet;
                idle[9] = 0;
                idle[18] = 0;
                session.transport.status_reply.set(Some(idle));
                session.init().unwrap();
                session
                    .transport
                    .reads
                    .borrow_mut()
                    .push_back(packet.to_vec());
                session.job_timeout = Duration::from_millis(100);
                assert!(matches!(
                    session.print_raster(
                        &[vec![0; 16]],
                        false,
                        false,
                        false,
                        false,
                        protocol::PrintQuality::Standard
                    ),
                    Err(PtouchError::StatusError(_))
                ));
                assert!(!session.is_initialized());
            }
        }
    }

    #[test]
    fn bluetooth_queries_reject_bad_headers_and_missing_replies() {
        for profile in [
            ModelProfile::p710bt_bluetooth(),
            ModelProfile::d610bt_bluetooth(),
        ] {
            let mut packet = p300bt_packet(0, 0);
            packet[4] = profile.status_model.unwrap();
            for field in 0..5 {
                let mut malformed = packet;
                malformed[field] ^= 1;
                let mut session = PrinterSession::new(ScriptedTransport::new(), profile);
                session.transport.status_reply.set(Some(malformed));
                assert!(matches!(
                    session.query_info(),
                    Err(PtouchError::StatusError(_))
                ));
            }
            let result = read_bluetooth_status(
                profile,
                &mut StatusFrameBuffer::new(),
                |_, _| Err(PtouchError::Timeout),
                Duration::from_millis(1),
                false,
            );
            assert!(matches!(result, Err(PtouchError::Timeout)));
        }
    }

    #[test]
    fn info_preserves_unknown_codes_without_inventing_cassette_dimensions() {
        for profile in [
            ModelProfile::p710bt_bluetooth(),
            ModelProfile::d610bt_bluetooth(),
        ] {
            let mut session = PrinterSession::new(ScriptedTransport::new(), profile);
            for (width, media, error) in [(19, 1, 0), (12, 0, 0), (12, 0xff, 0), (12, 1, 1)] {
                let mut packet = status_packet(0, 0);
                packet[2..5].copy_from_slice(&[0x42, 0x30, profile.status_model.unwrap()]);
                packet[8] = error;
                packet[10..12].copy_from_slice(&[width, media]);
                packet[24..26].copy_from_slice(&[0x0b, 0xa1]);
                session.transport.status_reply.set(Some(packet));
                let info = session.query_info().unwrap();
                assert_eq!(info.status.unwrap().to_bytes(), packet);
                assert_eq!((info.tape_width_px, info.tape), (None, None));
            }
        }
    }

    #[test]
    fn e550w_optional_probe_never_resets_and_manual_prepare_has_no_fake_status() {
        let mut session = e550w_session();
        assert!(session.probe_status().unwrap().is_none());
        assert_eq!(
            *session.transport.writes.borrow(),
            [protocol::cmd_status_request()]
        );
        assert!(session.prepare_print(None).is_err());
        assert!(!session.is_initialized());
        assert!(
            !session
                .transport
                .writes
                .borrow()
                .contains(&protocol::cmd_init())
        );
        session.prepare_print(Some(12)).unwrap();
        assert!(session.status().is_none());
        assert_eq!(session.tape_width_px(), Some(70));
        assert!(session.is_initialized());
        assert_eq!(
            session.transport.writes.borrow().last(),
            Some(&protocol::cmd_init())
        );
    }

    #[test]
    fn e550w_strict_init_still_requires_status() {
        let mut session = e550w_session();
        assert!(session.init().is_err());
        assert!(!session.is_initialized());
    }

    #[test]
    fn e550w_chain_keeps_prepared_media_when_completion_omits_it() {
        let mut session = e550w_session();
        session.prepare_print(Some(12)).unwrap();
        let mut completion = status_packet(1, 0);
        completion[4] = 0x66;
        for chain in [true, false, false] {
            session
                .transport
                .reads
                .borrow_mut()
                .push_back(completion.to_vec());
            session
                .print_raster(
                    &[vec![0xff; 16]],
                    chain,
                    true,
                    false,
                    false,
                    protocol::PrintQuality::Standard,
                )
                .unwrap();
        }
        let writes = session.transport.writes.borrow();
        let infos: Vec<_> = writes
            .iter()
            .filter(|bytes| bytes.starts_with(&[0x1b, 0x69, 0x7a]))
            .collect();
        assert_eq!(
            infos.iter().map(|bytes| bytes[5]).collect::<Vec<_>>(),
            [12, 12, 12]
        );
        assert_eq!(
            infos.iter().map(|bytes| bytes[11]).collect::<Vec<_>>(),
            [0, 1, 0]
        );
    }

    #[test]
    fn e550w_feed_and_cut_explicitly_enables_the_cutter() {
        let mut session = e550w_session();
        session.prepare_print(Some(12)).unwrap();
        let mut completion = status_packet(1, 0);
        completion[4] = 0x66;
        session
            .transport
            .reads
            .borrow_mut()
            .push_back(completion.to_vec());
        let before = session.transport.writes.borrow().len();
        session.feed_and_cut().unwrap();
        let writes = session.transport.writes.borrow();
        let job = &writes[before..];
        assert_eq!(job[2], protocol::cmd_precut(true));
        assert_eq!(job[1][5], 12);
        assert_eq!(job[1][7], 31);
        assert_eq!(
            job.iter()
                .filter(|bytes| bytes.as_slice() == [0x5a])
                .count(),
            31
        );
        assert_eq!(job.last(), Some(&vec![0x1a]));
    }

    #[test]
    fn e550w_valid_status_overrides_manual_media_and_supports_fragmentation() {
        let mut session = e550w_session();
        session.transport.suppress_status.set(false);
        let mut status = status_packet(0, 0);
        status[4] = 0x66;
        status[10] = 9;
        status[11] = 1;
        session.transport.status_reply.set(Some(status));
        session.prepare_print(Some(12)).unwrap();
        assert_eq!(session.tape_width_px(), Some(50));
        assert_eq!(session.status().unwrap().media_width, 9);
        assert_eq!(session.prepared_width_mm, Some(9));
    }

    #[test]
    fn e550w_invalid_status_cannot_fall_back_to_manual_tape() {
        for (model, error, media, phase) in [
            (0x72, 0, 1, 0),
            (0x66, 1, 1, 0),
            (0x66, 0, 0x11, 0),
            (0x66, 0, 1, 1),
        ] {
            let mut session = e550w_session();
            session.transport.suppress_status.set(false);
            let mut packet = status_packet(0, phase);
            packet[4] = model;
            packet[8] = error;
            packet[10] = 12;
            packet[11] = media;
            session.transport.status_reply.set(Some(packet));
            assert!(session.prepare_print(Some(12)).is_err());
            assert!(
                !session
                    .transport
                    .writes
                    .borrow()
                    .contains(&protocol::cmd_init())
            );
        }
        for bytes in [vec![0x80, 0x20, 0x42], vec![0xff; 32]] {
            let mut session = e550w_session();
            session.transport.suppress_status.set(false);
            *session.transport.status_chunks.borrow_mut() = Some(vec![bytes]);
            assert!(session.prepare_print(Some(12)).is_err());
            assert!(!session.is_initialized());
        }
    }

    #[test]
    fn e550w_completion_and_unconfirmed_submission_are_distinct() {
        for confirmed in [true, false] {
            let mut session = e550w_session();
            session.prepare_print(Some(12)).unwrap();
            session.job_timeout = if confirmed {
                Duration::from_secs(1)
            } else {
                Duration::from_millis(5)
            };
            if confirmed {
                let mut packet = status_packet(1, 0);
                packet[4] = 0x66;
                session
                    .transport
                    .reads
                    .borrow_mut()
                    .push_back(packet.to_vec());
            }
            let writes = session.transport.writes.borrow().len();
            let outcome = session
                .print_raster_outcome(
                    &[vec![0xff; 16]],
                    false,
                    true,
                    false,
                    false,
                    protocol::PrintQuality::Standard,
                )
                .unwrap();
            assert_eq!(
                outcome,
                if confirmed {
                    PrintOutcome::Completed
                } else {
                    PrintOutcome::SubmittedUnconfirmed
                }
            );
            let submitted = session.transport.writes.borrow();
            assert!(
                submitted[writes..]
                    .iter()
                    .all(|bytes| bytes != &protocol::cmd_status_request())
            );
            assert_eq!(submitted.last(), Some(&vec![0x1a]));
        }
    }

    #[test]
    fn e550w_strict_print_and_partial_transfer_do_not_report_success() {
        let mut session = e550w_session();
        session.prepare_print(Some(12)).unwrap();
        session.job_timeout = Duration::from_millis(5);
        assert!(matches!(
            session.print_raster(
                &[vec![0xff; 16]],
                false,
                true,
                false,
                false,
                protocol::PrintQuality::Standard
            ),
            Err(PtouchError::CompletionUnknown)
        ));
        assert!(!session.is_initialized());
        session.prepare_print(Some(12)).unwrap();
        session
            .transport
            .fail_on_write
            .set(Some(session.transport.writes.borrow().len() + 2));
        assert!(matches!(
            session.print_raster_outcome(
                &[vec![0xff; 16]],
                false,
                true,
                false,
                false,
                protocol::PrintQuality::Standard
            ),
            Err(PtouchError::SendFailed(_))
        ));
        assert!(!session.is_initialized());
    }

    #[test]
    fn e550w_rejects_unsupported_media_and_invalid_raster_before_submission() {
        let mut session = e550w_session();
        assert!(session.prepare_print(Some(36)).is_err());
        session.prepare_print(Some(12)).unwrap();
        for lines in [vec![vec![0; 15]], vec![vec![0; 16]; 7087]] {
            let writes = session.transport.writes.borrow().len();
            assert!(
                session
                    .print_raster(
                        &lines,
                        false,
                        true,
                        false,
                        false,
                        protocol::PrintQuality::Standard
                    )
                    .is_err()
            );
            assert_eq!(session.transport.writes.borrow().len(), writes);
        }
    }

    #[test]
    fn e720bt_24mm_status_and_complete_usb_job_use_the_reported_protocol() {
        let info = crate::device::find_device(0x04f9, 0x224a).unwrap();
        let transport = ScriptedTransport::new();
        let mut status = status_packet(0, 0);
        status[..13]
            .copy_from_slice(&[0x80, 0x20, 0x42, 0x30, 0x81, 0x30, 0, 0, 0, 0, 24, 0x14, 1]);
        transport.status_reply.set(Some(status));
        let mut session = PrinterSession::new(transport, info.into());
        session.init().unwrap();
        assert_eq!(session.raster_width_px(), 128);
        assert_eq!(session.tape_width_px(), Some(128));
        assert_eq!(session.profile.dpi, 180);
        assert_eq!(session.status().unwrap().model_code, 0x81);
        assert_eq!(
            *session.transport.writes.borrow(),
            vec![protocol::cmd_init(), vec![0x1b, 0x69, 0x53]]
        );

        session.transport.writes.borrow_mut().clear();
        status[18] = 1;
        session
            .transport
            .reads
            .borrow_mut()
            .extend([status[..7].to_vec(), status[7..].to_vec()]);
        session
            .print_raster(
                &[vec![0xff; 16], vec![0; 16]],
                false,
                true,
                false,
                false,
                protocol::PrintQuality::Standard,
            )
            .unwrap();
        let mut raster = vec![0x47, 0x11, 0, 0x0f];
        raster.extend([0xff; 16]);
        assert_eq!(
            *session.transport.writes.borrow(),
            vec![
                vec![0x1b, 0x69, 0x61, 1],
                vec![0x1b, 0x69, 0x4d, 0x40],
                vec![0x4d, 2],
                raster,
                vec![0x5a],
                vec![0x1a],
            ]
        );
    }
    fn p300bt_packet(kind: u8, phase: u8) -> [u8; STATUS_PACKET_SIZE] {
        let mut packet = status_packet(kind, phase);
        packet[2] = 0x42;
        packet[3] = 0x30;
        packet[4] = 0x72;
        packet[10] = 12;
        packet
    }

    #[test]
    fn d610bt_bluetooth_uses_usb_tape_widths_and_page_settings() {
        let profile = ModelProfile::d610bt_bluetooth();
        let usb = ModelProfile::from(&crate::device::PT_D610BT);
        assert_eq!(
            profile.flags,
            usb.flags
                .difference(DeviceFlags::WAIT_FOR_RECEIVE_READY | DeviceFlags::RESET_BETWEEN_PAGES)
        );
        assert_eq!(profile.raster_width_px, usb.raster_width_px);
        for (width, pixels) in [(9, 52), (12, 76), (18, 120), (24, 128)] {
            assert_eq!(profile.tape_width_px(width), Some(pixels));
            assert_eq!(profile.tape_width_px(width), usb.tape_width_px(width));
        }
    }

    #[test]
    fn p710bt_uses_its_raster_profile_and_waits_for_receive_ready() {
        let profile = ModelProfile::p710bt_bluetooth();
        assert_eq!((profile.name, profile.dpi), ("PT-P710BT", 180));
        assert!(profile.supports_chain() && profile.supports_precut());
        assert_eq!(profile.tape_width_px(12), Some(70));
        assert_eq!(profile.tape_width_px(18), Some(112));
        let mut session = PrinterSession::new(ScriptedTransport::new(), profile);
        let mut reply = status_packet(0, 0);
        reply[2..5].copy_from_slice(&[0x42, 0x30, 0x76]);
        reply[10] = 24;
        session.transport.status_reply.set(Some(reply));
        session.init().unwrap();
        assert_eq!(session.tape_width_px(), Some(128));
        assert_eq!(session.raster_width_px(), 128);
        assert_eq!(
            *session.transport.writes.borrow(),
            [
                protocol::cmd_init(),
                vec![0x1b, 0x69, 0x53],
                vec![0x1b, 0x69, 0x21, 0]
            ]
        );
        // The page after a chained label carries the continuation flag.
        for (chain, precut, page) in [(true, false, 0), (false, true, 1), (false, false, 0)] {
            session.transport.writes.borrow_mut().clear();
            let mut completed = reply;
            completed[18] = 1;
            let mut ready = reply;
            ready[18] = 6;
            session.transport.reads.borrow_mut().extend([
                completed.to_vec(),
                ready[..9].to_vec(),
                ready[9..].to_vec(),
            ]);

            let mut marked = vec![0; 16];
            marked[3] = 0x80;
            session
                .print_raster(
                    &[vec![0; 16], marked.clone()],
                    chain,
                    precut,
                    false,
                    false,
                    protocol::PrintQuality::Standard,
                )
                .unwrap();
            let mut expected = vec![
                vec![0x1b, 0x69, 0x61, 1],
                vec![0x1b, 0x69, 0x21, 0],
                vec![0x1b, 0x69, 0x7a, 0x84, 0, 24, 0, 31, 0, 0, 0, page, 0],
                vec![0x1b, 0x69, 0x4d, if precut { 0x40 } else { 0 }],
                vec![0x1b, 0x69, 0x4b, if chain { 0 } else { 8 }],
                vec![0x1b, 0x69, 0x64, 14, 0],
            ];
            let mut literal = vec![0x47, 17, 0, 15];
            literal.extend(marked);
            expected.extend([vec![0x4d, 2], vec![0x5a], literal]);
            expected.extend(vec![vec![0x5a]; 29]);
            expected.push(vec![if chain { 0x0c } else { 0x1a }]);
            assert_eq!(*session.transport.writes.borrow(), expected);
            assert!(session.status().unwrap().is_waiting_to_receive());
        }
    }

    #[test]
    fn p300bt_rejects_automatic_finishing_and_obeys_short_job_timeout() {
        let mut session = PrinterSession::new(ScriptedTransport::new(), ModelProfile::P300BT);
        session.init().unwrap();
        session.transport.writes.borrow_mut().clear();
        for (chain, precut) in [(true, false), (false, true)] {
            assert!(matches!(
                session.print_raster(
                    &[vec![0; 16]],
                    chain,
                    precut,
                    false,
                    false,
                    protocol::PrintQuality::Standard
                ),
                Err(PtouchError::UnsupportedOperation(_))
            ));
        }
        assert!(session.transport.writes.borrow().is_empty());
        assert!(session.set_job_timeout(Duration::ZERO).is_err());
        session.set_job_timeout(Duration::from_millis(5)).unwrap();
        assert!(matches!(
            session.print_raster(
                &[vec![0; 16]],
                false,
                false,
                false,
                false,
                protocol::PrintQuality::Standard
            ),
            Err(PtouchError::Timeout)
        ));
        assert!(!session.is_initialized());
    }

    #[test]
    fn p300bt_profile_keeps_printable_and_raster_widths_separate() {
        let mut session = PrinterSession::new(ScriptedTransport::new(), ModelProfile::P300BT);
        session.init().unwrap();
        assert_eq!(session.raster_width_px(), 128);
        assert_eq!(session.tape_width_px(), Some(64));
        assert_eq!(ModelProfile::P300BT.tape_width_px(9), None);
        let mut reset = vec![0; 64];
        reset.extend([0x1b, 0x40, 0x1b, 0x69, 0x61, 1]);
        assert_eq!(
            *session.transport.writes.borrow(),
            vec![reset, vec![0x1b, 0x69, 0x53]]
        );
        assert!(matches!(
            session.feed_and_cut(),
            Err(PtouchError::UnsupportedOperation(_))
        ));
    }
    #[test]
    fn p300bt_failed_job_stops_sending_and_cannot_be_replayed() {
        let mut session = PrinterSession::new(ScriptedTransport::new(), ModelProfile::P300BT);
        session.init().unwrap();
        session.transport.writes.borrow_mut().clear();
        session.transport.fail_on_write.set(Some(2));
        assert!(matches!(
            session.print_raster(
                &[vec![0; 16]],
                false,
                false,
                false,
                false,
                protocol::PrintQuality::Standard
            ),
            Err(PtouchError::SendFailed(_))
        ));
        assert_eq!(session.transport.writes.borrow().len(), 2);
        assert!(!session.is_initialized());
        assert!(matches!(
            session.print_raster(
                &[vec![0; 16]],
                false,
                false,
                false,
                false,
                protocol::PrintQuality::Standard
            ),
            Err(PtouchError::NotInitialized)
        ));
        assert_eq!(session.transport.writes.borrow().len(), 2);
    }

    #[test]
    fn p300bt_completion_handles_fragmented_and_coalesced_notifications() {
        let printing = p300bt_packet(6, 1);
        let done = p300bt_packet(1, 1);
        let mut transfers = VecDeque::from([
            printing[..7].to_vec(),
            [printing[7..].as_ref(), done.as_ref()].concat(),
        ]);
        let result = read_bluetooth_status(
            ModelProfile::P300BT,
            &mut StatusFrameBuffer::new(),
            |buf, _| {
                let bytes = transfers.pop_front().ok_or(PtouchError::Timeout)?;
                buf[..bytes.len()].copy_from_slice(&bytes);
                Ok(bytes.len())
            },
            Duration::from_secs(1),
            true,
        )
        .unwrap();
        assert_eq!(result.status_type, 1);
        assert_eq!(result.phase_type, 1); // No later receiving phase is required.
        assert!(transfers.is_empty());
    }
    #[test]
    fn p300bt_errors_override_completion_and_disconnects_propagate() {
        let mut done = p300bt_packet(1, 1);
        done[8] = 8;
        let result = read_bluetooth_status(
            ModelProfile::P300BT,
            &mut StatusFrameBuffer::new(),
            |buf, _| {
                buf[..32].copy_from_slice(&done);
                Ok(32)
            },
            Duration::from_secs(1),
            true,
        );
        assert!(matches!(result, Err(PtouchError::StatusError(_))));
        let off = p300bt_packet(4, 0);
        assert!(
            read_bluetooth_status(
                ModelProfile::P300BT,
                &mut StatusFrameBuffer::new(),
                |buf, _| {
                    buf[..32].copy_from_slice(&off);
                    Ok(32)
                },
                Duration::from_secs(1),
                true
            )
            .is_err()
        );
        assert!(matches!(
            read_bluetooth_status(
                ModelProfile::P300BT,
                &mut StatusFrameBuffer::new(),
                |_, _| Err(PtouchError::Bluetooth("Disconnected".into())),
                Duration::from_secs(1),
                true
            ),
            Err(PtouchError::Bluetooth(_))
        ));
    }
    #[test]
    fn p300bt_query_skips_stale_notifications_and_checks_identity() {
        let mut transfers = VecDeque::from([p300bt_packet(1, 1), p300bt_packet(0, 0)]);
        let status = read_bluetooth_status(
            ModelProfile::P300BT,
            &mut StatusFrameBuffer::new(),
            |buf, _| {
                let bytes = transfers.pop_front().ok_or(PtouchError::Timeout)?;
                buf[..32].copy_from_slice(&bytes);
                Ok(32)
            },
            Duration::from_secs(1),
            false,
        )
        .unwrap();
        assert_eq!(status.status_type, 0);
        let mut wrong = p300bt_packet(0, 0);
        wrong[4] = 0;
        assert!(
            read_bluetooth_status(
                ModelProfile::P300BT,
                &mut StatusFrameBuffer::new(),
                |buf, _| {
                    buf[..32].copy_from_slice(&wrong);
                    Ok(32)
                },
                Duration::from_secs(1),
                false
            )
            .is_err()
        );
    }
    #[test]
    fn p300bt_phase_changes_do_not_extend_the_completion_deadline() {
        let packet = p300bt_packet(6, 1);
        let result = read_bluetooth_status(
            ModelProfile::P300BT,
            &mut StatusFrameBuffer::new(),
            |buf, _| {
                buf[..32].copy_from_slice(&packet);
                Ok(32)
            },
            Duration::from_millis(2),
            true,
        );
        assert!(matches!(result, Err(PtouchError::Timeout)));
        assert!(matches!(
            read_bluetooth_status(
                ModelProfile::P300BT,
                &mut StatusFrameBuffer::new(),
                |_, _| Ok(0),
                Duration::ZERO,
                true
            ),
            Err(PtouchError::Timeout)
        ));
    }

    #[test]
    fn usb_session_keeps_initialization_sequence_and_tape_resolution() {
        let mut session = usb_session(DeviceFlags::AUTO_STATUS_NOTIFICATION);
        session.init().unwrap();
        let mut reset = vec![0; 100];
        reset.extend([0x1b, 0x40]);
        assert_eq!(
            *session.transport.writes.borrow(),
            vec![reset, vec![0x1b, 0x69, 0x53], vec![0x1b, 0x69, 0x21, 0]]
        );
        assert_eq!(session.tape_width_px(), Some(76));
        assert!(session.is_initialized());
    }

    fn d610bt_reply(kind: u8, phase: u8) -> [u8; STATUS_PACKET_SIZE] {
        let mut packet = status_packet(kind, phase);
        packet[2..5].copy_from_slice(&[0x42, 0x30, 0x7c]);
        packet[10..12].copy_from_slice(&[12, 1]);
        packet
    }

    fn d610bt_usb_session() -> PrinterSession<ScriptedTransport> {
        let device = crate::device::PT_D610BT;
        let mut session = PrinterSession::new(ScriptedTransport::new(), (&device).into());
        session.job_timeout = Duration::from_secs(1);
        *session.transport.replies_after_page.borrow_mut() = [(6, 1), (1, 1), (6, 0)]
            .map(|(k, p)| d610bt_reply(k, p).to_vec())
            .to_vec();
        session.transport.status_reply.set(Some(d610bt_reply(0, 0)));
        session.init().unwrap();
        session
    }

    #[test]
    fn d610bt_usb_batch_sends_each_page_like_a_separate_command() {
        let run = |separate: bool, precut: bool| {
            let mut session = d610bt_usb_session();
            for (page, chain) in [true, true, false].into_iter().enumerate() {
                session.transport.status_reply.set(Some(d610bt_reply(0, 0)));
                if separate && page > 0 {
                    session.init().unwrap();
                }
                session
                    .print_raster(
                        &[vec![0x80 >> page; 16]],
                        chain,
                        precut,
                        false,
                        false,
                        protocol::PrintQuality::Standard,
                    )
                    .unwrap();
                assert!(session.status().unwrap().is_waiting_to_receive());
            }
            session.transport.writes.take()
        };
        for precut in [false, true] {
            let batch = run(false, precut);
            let init = [
                protocol::cmd_init(),
                protocol::cmd_status_request(),
                protocol::cmd_auto_status_notification(true),
            ];
            assert_eq!(batch.windows(init.len()).filter(|w| *w == init).count(), 3);
            assert_eq!(batch, run(true, precut));
        }
    }

    #[test]
    fn d610bt_usb_failed_reset_after_feed_stops_before_sending_raster() {
        let mut session = d610bt_usb_session();
        session.feed_and_cut().unwrap();
        let writes = session.transport.writes.borrow().len();
        session.transport.fail_on_write.set(Some(writes + 1));
        let result = session.print_raster_with_job_options(&[vec![0x80; 16]], Default::default());
        assert!(matches!(result, Err(PtouchError::SendFailed(_))));
        assert!(!session.is_initialized());
        assert_eq!(
            &session.transport.writes.borrow()[writes..],
            &[protocol::cmd_init()]
        );
    }

    #[test]
    fn e310bt_usb_batch_only_feeds_the_last_page() {
        let device = crate::device::find_device(0x04f9, 0x2201).unwrap();
        let mut session = PrinterSession::new(ScriptedTransport::new(), device.into());
        let mut status = status_packet(0, 0);
        status[10] = 18;
        session.transport.status_reply.set(Some(status));
        session.init().unwrap();
        let quality = protocol::PrintQuality::Standard;
        let lines = vec![vec![0x80; 16]; 170];
        for pages in [2, 3, 1] {
            for i in 0..pages {
                let more = i + 1 < pages;
                session.transport.writes.borrow_mut().clear();
                let mut ready = status_packet(6, 0);
                ready[10] = 18;
                session
                    .transport
                    .reads
                    .borrow_mut()
                    .push_back(ready.to_vec());
                session
                    .print_batch_page_with_precut(&lines, more, quality)
                    .unwrap();
                let writes = session.transport.writes.borrow();
                let info = writes
                    .iter()
                    .find(|c| c.starts_with(&[0x1b, 0x69, 0x7a]))
                    .unwrap();
                assert_eq!(info[5], 18);
                assert_eq!(info[11], if more { u8::from(i > 0) } else { 2 });
                assert_eq!(writes.last().unwrap(), &[if more { 0x0c } else { 0x1a }]);
                if pages > 1 {
                    assert_eq!(info[3], 0x84);
                    assert!(writes.contains(&protocol::cmd_page_flags(1)));
                    assert!(writes.contains(&vec![0x4d, 0x00]));
                    assert_eq!(
                        writes
                            .iter()
                            .filter(|cmd| cmd.as_slice() == [0x1b, 0x69, 0x4d, 0x40])
                            .count(),
                        1
                    );
                    assert!(writes.contains(&vec![0x1b, 0x69, 0x41, 1]));
                    assert!(
                        writes.contains(&protocol::cmd_advanced_mode(quality, false, !more, false))
                    );
                } else {
                    assert!(writes.contains(&protocol::cmd_d460bt_magic(1)));
                }
            }
        }
    }

    #[test]
    fn explicit_usb_precut_does_not_change_the_profile_or_later_jobs() {
        let device = crate::device::find_device(0x04f9, 0x202d).unwrap(); // PT-2430PC
        assert!(!device.flags.contains(DeviceFlags::HAS_PRECUT));
        let mut session = PrinterSession::new(ScriptedTransport::new(), device.into());
        session.init().unwrap();
        let lines = [vec![0x80; 16]];
        let quality = protocol::PrintQuality::Standard;
        for explicit in [true, false] {
            session.transport.writes.borrow_mut().clear();
            session
                .transport
                .reads
                .borrow_mut()
                .push_back(status_packet(1, 0).to_vec());
            if explicit {
                session
                    .print_raster_with_precut(&lines, true, quality)
                    .unwrap();
            } else {
                // The editor still requests automatic cutting through the profile.
                session
                    .print_raster(&lines, false, true, false, false, quality)
                    .unwrap();
            }
            let writes = session.transport.writes.borrow();
            let cuts = writes
                .iter()
                .filter(|cmd| cmd.as_slice() == [0x1b, 0x69, 0x4d, 0x40])
                .count();
            assert_eq!(cuts, usize::from(explicit));
            assert_eq!(
                writes.last().unwrap(),
                &[if explicit { 0x0c } else { 0x1a }]
            );
            assert_eq!(session.flags(), device.flags);
        }
    }

    #[test]
    fn usb_session_keeps_plain_job_and_reports_unknown_completion() {
        let mut session = usb_session(DeviceFlags::NONE);
        session.init().unwrap();
        session.transport.writes.borrow_mut().clear();
        // Missing confirmation must not be reported as a completed label.
        session.job_timeout = Duration::from_millis(5);
        let result = session.print_raster(
            &[vec![0; 16], vec![0x80; 16]],
            false,
            false,
            false,
            false,
            protocol::PrintQuality::Standard,
        );
        assert!(matches!(result, Err(PtouchError::CompletionUnknown)));
        assert!(!session.is_initialized());
        let mut raster = vec![0x47, 16, 0];
        raster.extend([0x80; 16]);
        assert_eq!(
            *session.transport.writes.borrow(),
            vec![vec![0x1b, 0x69, 0x52, 1], vec![0x5a], raster, vec![0x1a]]
        );
    }

    #[test]
    fn usb_completion_uses_job_deadline_instead_of_five_second_transfer_timeout() {
        let mut session = usb_session(DeviceFlags::NONE);
        session.initialized = true;
        session.job_timeout = Duration::from_secs(8);
        // The first notification arrives after the old five-second deadline.
        // A printing phase is followed by the actual completion notification.
        session
            .transport
            .first_read_delay
            .set(Duration::from_millis(5100));
        session
            .transport
            .reads
            .borrow_mut()
            .extend([status_packet(6, 1).to_vec(), status_packet(1, 1).to_vec()]);
        session
            .print_raster(
                &[vec![0; 16]],
                false,
                false,
                false,
                false,
                protocol::PrintQuality::Standard,
            )
            .unwrap();
        assert_eq!(session.status().unwrap().status_type, 1);
        assert!(session.is_initialized());
    }

    #[test]
    fn usb_receiving_phase_does_not_hide_a_later_print_error() {
        let mut session = usb_session(DeviceFlags::NONE);
        session.initialized = true;
        let mut error = status_packet(2, 1);
        error[9] = 4;
        session
            .transport
            .reads
            .borrow_mut()
            .extend([status_packet(6, 0).to_vec(), error.to_vec()]);
        assert!(matches!(
            session.print_raster(&[vec![0; 16]],  false,  false, false, false,  protocol::PrintQuality::Standard),
            Err(PtouchError::StatusError(message)) if message == "Communication error"
        ));
        assert!(!session.is_initialized());
    }

    #[test]
    fn usb_status_request_ignores_late_phase_notifications() {
        let mut session = usb_session(DeviceFlags::NONE);
        session
            .transport
            .reads
            .borrow_mut()
            .push_back(status_packet(6, 1).to_vec());
        assert_eq!(session.get_status().unwrap().status_type, 0);
        assert!(session.transport.reads.borrow().is_empty());
    }

    #[test]
    fn usb_initialization_rejects_device_errors_but_retains_diagnostics() {
        for (kind, error_bits, message) in [
            (0, 4, "Communication error"),
            (2, 0, "Printer reported an unspecified error"),
            (4, 0, "Printer turned off"),
        ] {
            let mut session = usb_session(DeviceFlags::AUTO_STATUS_NOTIFICATION);
            let mut packet = status_packet(kind, 0);
            packet[9] = error_bits;
            session.transport.status_reply.set(Some(packet));
            assert!(
                matches!(session.init(), Err(PtouchError::StatusError(actual)) if actual == message)
            );
            assert!(!session.is_initialized());
            assert_eq!(session.status().unwrap().status_type, kind);
            assert_eq!(session.status().unwrap().error_info_2, error_bits);
            assert_eq!(
                *session.transport.writes.borrow(),
                [protocol::cmd_init(), protocol::cmd_status_request()]
            );
        }
    }

    #[test]
    fn usb_print_and_feed_reject_errors_observed_after_initialization() {
        for (kind, error_bits) in [(0, 4), (2, 0), (4, 0)] {
            let mut session = usb_session(DeviceFlags::NONE);
            session.init().unwrap();
            let mut packet = status_packet(kind, 0);
            packet[9] = error_bits;
            session.transport.status_reply.set(Some(packet));
            // Queries still return the device's diagnostic information.
            assert_eq!(session.query_status().unwrap().status_type, kind);
            session.transport.writes.borrow_mut().clear();
            assert!(matches!(
                session.print_raster(
                    &[vec![0; 16]],
                    false,
                    false,
                    false,
                    false,
                    protocol::PrintQuality::Standard
                ),
                Err(PtouchError::StatusError(_))
            ));
            assert!(matches!(
                session.feed_and_cut(),
                Err(PtouchError::StatusError(_))
            ));
            assert!(session.transport.writes.borrow().is_empty());
        }
    }

    #[test]
    fn usb_print_transfer_budget_allows_backpressure_and_respects_job_deadline() {
        for seconds in [2, 60] {
            let mut session = usb_session(DeviceFlags::NONE);
            session.initialized = true;
            session.job_timeout = Duration::from_secs(seconds);
            session
                .transport
                .reads
                .borrow_mut()
                .push_back(status_packet(1, 1).to_vec());
            session
                .print_raster(
                    &[vec![0; 16]],
                    false,
                    false,
                    false,
                    false,
                    protocol::PrintQuality::Standard,
                )
                .unwrap();
            for timeout in session.transport.write_timeouts.borrow().iter() {
                assert!(*timeout >= Duration::from_millis(1));
                assert!(*timeout <= Duration::from_secs(seconds.min(30)));
                if seconds == 60 {
                    assert_eq!(*timeout, Duration::from_secs(30));
                }
            }
        }
    }
    #[test]
    fn usb_session_query_does_not_reset_or_enable_notifications() {
        for (kind, error_bits) in [(0, 0), (0, 4), (2, 0), (4, 0)] {
            let mut session = usb_session(DeviceFlags::AUTO_STATUS_NOTIFICATION);
            let mut packet = status_packet(kind, 0);
            packet[9] = error_bits;
            session.transport.status_reply.set(Some(packet));
            let status = session.query_status().unwrap();
            assert_eq!(status.status_type, kind);
            assert_eq!(status.error_info_2, error_bits);
            assert_eq!(
                *session.transport.writes.borrow(),
                vec![vec![0x1b, 0x69, 0x53]]
            );
            assert!(!session.is_initialized());
        }
    }

    #[test]
    fn print_status_waits_until_reception_is_possible() {
        let mut packets = VecDeque::from([
            status_packet(0x06, 0x01),
            status_packet(0x01, 0x00),
            status_packet(0x06, 0x00),
        ]);

        let status = receive_print_status(|buf, _timeout| {
            let packet = packets.pop_front().ok_or(PtouchError::Timeout)?;
            buf.copy_from_slice(&packet);
            Ok(packet.len())
        })
        .unwrap();

        assert_eq!(status.status_type, 0x06);
        assert_eq!(status.phase_type, 0x00);
        assert!(packets.is_empty());
    }

    #[test]
    fn print_status_does_not_accept_printing_completed_as_ready() {
        let mut packets = VecDeque::from([status_packet(0x01, 0x00)]);

        let result = receive_print_status_with_timeout(
            |buf, _timeout| {
                let packet = packets.pop_front().ok_or(PtouchError::Timeout)?;
                buf.copy_from_slice(&packet);
                Ok(packet.len())
            },
            Duration::from_millis(1),
        );

        assert!(matches!(result, Err(PtouchError::Timeout)));
    }

    #[test]
    fn print_status_propagates_printer_errors() {
        let mut packet = status_packet(0x02, 0x00);
        packet[8] = 0x04;

        let result = receive_print_status(|buf, _timeout| {
            buf.copy_from_slice(&packet);
            Ok(packet.len())
        });

        assert!(matches!(
            result,
            Err(PtouchError::StatusError(message)) if message == "Cutter jam"
        ));
    }

    #[test]
    fn print_status_propagates_power_off() {
        let packet = status_packet(0x04, 0x00);

        let result = receive_print_status(|buf, _timeout| {
            buf.copy_from_slice(&packet);
            Ok(packet.len())
        });

        assert!(matches!(
            result,
            Err(PtouchError::StatusError(message)) if message == "Printer turned off"
        ));
    }

    #[test]
    fn print_status_times_out_after_incomplete_packet() {
        let mut transfers = VecDeque::from([Ok(vec![0u8; 12]), Err(PtouchError::Timeout)]);

        let result = receive_print_status_with_timeout(
            |buf, _timeout| match transfers.pop_front().unwrap_or(Err(PtouchError::Timeout)) {
                Ok(transfer) => {
                    buf[..transfer.len()].copy_from_slice(&transfer);
                    Ok(transfer.len())
                }
                Err(error) => Err(error),
            },
            Duration::from_millis(1),
        );

        assert!(matches!(result, Err(PtouchError::Timeout)));
    }

    #[test]
    fn print_status_waits_through_a_manual_cut() {
        // PT-E310BT with auto cut: silence between "cut wait started" and
        // "cut wait finished" must not trip the idle timeout.
        let mut cut_started = status_packet(0x05, 0x01);
        cut_started[22] = 0x0B;
        let mut cut_finished = status_packet(0x05, 0x01);
        cut_finished[22] = 0x0C;
        let mut transfers = VecDeque::from([
            Ok(status_packet(0x06, 0x01).to_vec()),
            Ok(cut_started.to_vec()),
            Err(PtouchError::Timeout),
            Err(PtouchError::Timeout),
            Err(PtouchError::Timeout),
            Ok(cut_finished.to_vec()),
            Ok(status_packet(0x01, 0x01).to_vec()),
            Ok(status_packet(0x06, 0x00).to_vec()),
        ]);

        let status = receive_print_status_with_timeout(
            |buf, _timeout| match transfers.pop_front().unwrap_or(Err(PtouchError::Timeout)) {
                Ok(transfer) => {
                    std::thread::sleep(Duration::from_millis(2));
                    buf[..transfer.len()].copy_from_slice(&transfer);
                    Ok(transfer.len())
                }
                Err(error) => {
                    std::thread::sleep(Duration::from_millis(2));
                    Err(error)
                }
            },
            Duration::from_millis(1),
        )
        .unwrap();

        assert!(status.is_waiting_to_receive());
        assert!(transfers.is_empty());
    }

    #[test]
    fn print_status_still_times_out_when_idle_without_a_cut_wait() {
        let mut transfers = VecDeque::from([
            Ok(status_packet(0x06, 0x01).to_vec()),
            Err(PtouchError::Timeout),
            Err(PtouchError::Timeout),
        ]);

        let result = receive_print_status_with_timeout(
            |buf, _timeout| match transfers.pop_front().unwrap_or(Err(PtouchError::Timeout)) {
                Ok(transfer) => {
                    buf[..transfer.len()].copy_from_slice(&transfer);
                    Ok(transfer.len())
                }
                Err(error) => {
                    std::thread::sleep(Duration::from_millis(2));
                    Err(error)
                }
            },
            Duration::from_millis(1),
        );

        assert!(matches!(result, Err(PtouchError::Timeout)));
    }

    #[test]
    fn print_status_ignores_zero_length_usb_transfers() {
        let mut transfers = VecDeque::from([
            Vec::new(),
            status_packet(0x06, 0x01).to_vec(),
            status_packet(0x01, 0x00).to_vec(),
            status_packet(0x06, 0x00).to_vec(),
        ]);

        let status = receive_print_status(|buf, _timeout| {
            let transfer = transfers.pop_front().ok_or(PtouchError::Timeout)?;
            buf[..transfer.len()].copy_from_slice(&transfer);
            Ok(transfer.len())
        })
        .unwrap();

        assert!(status.is_waiting_to_receive());
        assert!(transfers.is_empty());
    }

    #[test]
    fn print_status_accumulates_fragmented_packets() {
        let ready = status_packet(0x06, 0x00);
        let mut transfers = VecDeque::from([ready[..11].to_vec(), ready[11..].to_vec()]);

        let status = receive_print_status(|buf, _timeout| {
            let transfer = transfers.pop_front().ok_or(PtouchError::Timeout)?;
            buf[..transfer.len()].copy_from_slice(&transfer);
            Ok(transfer.len())
        })
        .unwrap();

        assert!(status.is_waiting_to_receive());
        assert!(transfers.is_empty());
    }

    #[test]
    fn status_frame_buffer_preserves_partial_next_packet() {
        let first = status_packet(0x01, 0x00);
        let second = status_packet(0x06, 0x00);
        let mut frames = StatusFrameBuffer::new();

        frames.push(&first[..9]);
        frames.push(&[&first[9..], &second[..7]].concat());

        assert_eq!(frames.pop(), Some(first));
        assert_eq!(frames.len(), 7);

        frames.push(&second[7..]);
        assert_eq!(frames.pop(), Some(second));
        assert_eq!(frames.len(), 0);
    }

    #[test]
    fn print_status_tolerates_transient_usb_timeouts() {
        let ready = status_packet(0x06, 0x00);
        let mut transfers = VecDeque::from([
            Err(PtouchError::Timeout),
            Err(PtouchError::Timeout),
            Ok(ready.to_vec()),
        ]);

        let status = receive_print_status(|buf, _timeout| {
            match transfers.pop_front().ok_or(PtouchError::Timeout)? {
                Ok(transfer) => {
                    buf[..transfer.len()].copy_from_slice(&transfer);
                    Ok(transfer.len())
                }
                Err(error) => Err(error),
            }
        })
        .unwrap();

        assert!(status.is_waiting_to_receive());
        assert!(transfers.is_empty());
    }

    #[test]
    fn consecutive_pages_each_wait_for_their_receiving_phase() {
        let mut transfers = VecDeque::from([
            status_packet(0x06, 0x01),
            status_packet(0x01, 0x00),
            status_packet(0x06, 0x00),
            status_packet(0x06, 0x01),
            status_packet(0x01, 0x00),
            status_packet(0x06, 0x00),
        ]);
        let mut receive = |buf: &mut [u8], _timeout: Duration| {
            let packet = transfers.pop_front().ok_or(PtouchError::Timeout)?;
            buf.copy_from_slice(&packet);
            Ok(packet.len())
        };

        let first = receive_print_status(&mut receive).unwrap();
        let second = receive_print_status(&mut receive).unwrap();

        assert!(first.is_waiting_to_receive());
        assert!(second.is_waiting_to_receive());
        assert!(transfers.is_empty());
    }

    #[test]
    fn print_status_has_an_overall_deadline() {
        let result = receive_print_status_with_timeout(|_, _| Ok(0), Duration::ZERO);

        assert!(matches!(result, Err(PtouchError::Timeout)));
    }

    #[test]
    fn print_status_deadline_restarts_on_every_transfer() {
        let mut packets = VecDeque::from([
            status_packet(0x06, 0x01),
            status_packet(0x06, 0x01),
            status_packet(0x01, 0x00),
            status_packet(0x06, 0x00),
        ]);

        // Every gap stays inside the idle deadline while the total elapsed
        // time runs past it, which is what a long label looks like.
        let status = receive_print_status_with_timeout(
            |buf, _timeout| {
                std::thread::sleep(Duration::from_millis(100));
                let packet = packets.pop_front().ok_or(PtouchError::Timeout)?;
                buf.copy_from_slice(&packet);
                Ok(packet.len())
            },
            Duration::from_millis(300),
        )
        .unwrap();

        assert!(status.is_waiting_to_receive());
        assert!(packets.is_empty());
    }

    #[test]
    fn print_status_paces_zero_length_transfers() {
        let mut transfers = 0usize;

        let result = receive_print_status_with_timeout(
            |_, _| {
                transfers += 1;
                Ok(0)
            },
            Duration::from_millis(50),
        );

        assert!(matches!(result, Err(PtouchError::Timeout)));
        assert!(
            transfers <= 50,
            "zero-length transfers were not paced ({} reads)",
            transfers
        );
    }

    #[test]
    fn p300bt_status_stream_preserves_error_notifications_across_calls() {
        fn packet(kind: u8, error: u8) -> Vec<u8> {
            let mut bytes = p300bt_packet(kind, 0).to_vec();
            bytes[8] = error;
            bytes
        }

        for limit in [7, 32, 64] {
            let mut stream: VecDeque<u8> =
                [packet(0, 0), packet(2, 8), packet(1, 0)].concat().into();
            let mut receive = |buf: &mut [u8], _: Duration| {
                if stream.is_empty() {
                    return Err(PtouchError::Timeout);
                }
                let count = stream.len().min(buf.len()).min(limit);
                for byte in &mut buf[..count] {
                    *byte = stream.pop_front().unwrap();
                }
                Ok(count)
            };
            let mut frames = StatusFrameBuffer::new();

            let result = read_bluetooth_status(
                ModelProfile::P300BT,
                &mut frames,
                &mut receive,
                Duration::from_secs(1),
                false,
            )
            .and_then(|_| {
                read_bluetooth_status(
                    ModelProfile::P300BT,
                    &mut frames,
                    &mut receive,
                    Duration::from_secs(1),
                    true,
                )
            })
            .map(|_| ());

            assert!(
                matches!(result, Err(PtouchError::StatusError(ref message)) if message == "Weak battery"),
                "lost error at read limit {limit}: {result:?}"
            );
        }
    }

    fn p300bt_session_after_print(notification_prefix: usize) -> PrinterSession<ScriptedTransport> {
        let mut session = PrinterSession::new(ScriptedTransport::new(), ModelProfile::P300BT);
        session.init().unwrap();

        let completed = p300bt_packet(1, 1);
        let receiving = p300bt_packet(6, 0);
        // A read can include completion and the start of the next notification.
        // Its remaining bytes stay in the transport until the next operation.
        session
            .transport
            .reads
            .borrow_mut()
            .push_back([completed.as_ref(), &receiving[..notification_prefix]].concat());
        if notification_prefix < receiving.len() {
            session
                .transport
                .reads
                .borrow_mut()
                .push_back(receiving[notification_prefix..].to_vec());
        }
        session
            .print_raster(
                &[vec![0; 16]],
                false,
                false,
                false,
                false,
                protocol::PrintQuality::Standard,
            )
            .unwrap();
        session
    }

    #[test]
    fn p300bt_query_after_print_flushes_partial_notifications() {
        for prefix in 0..=STATUS_PACKET_SIZE {
            let mut session = p300bt_session_after_print(prefix);
            let status = session.query_status().unwrap_or_else(|error| {
                panic!("query failed with {prefix} buffered bytes: {error}")
            });
            assert_eq!(status.status_type, 0);
            assert_eq!(status.media_width, 12);
            assert!(!status.has_error());
            assert_eq!(session.tape_width_px(), Some(64));
        }
    }

    #[test]
    fn p300bt_init_after_print_flushes_partial_notifications() {
        for prefix in 0..=STATUS_PACKET_SIZE {
            let mut session = p300bt_session_after_print(prefix);
            session.init().unwrap_or_else(|error| {
                panic!("init failed with {prefix} buffered bytes: {error}")
            });
            let status = session.status().unwrap();
            assert_eq!(status.status_type, 0);
            assert_eq!(status.media_width, 12);
            assert!(!status.has_error());
            assert_eq!(session.tape_width_px(), Some(64));
            assert!(session.is_initialized());
        }
    }

    #[test]
    fn e560bt_host_cut_mode_multi_page_handshakes_between_pages() {
        // Brother PT-E560BT Raster Reference §6.4: each page in a multi-page
        // batch is transmitted individually and must wait for Printing ->
        // Printing completed -> Waiting to receive before the next page starts.
        let mut session =
            PrinterSession::new(ScriptedTransport::new(), ModelProfile::e560bt_bluetooth());
        let mut init_reply = [0u8; STATUS_PACKET_SIZE];
        init_reply[..5].copy_from_slice(&[0x80, 0x20, 0x42, 0x30, 0x7f]);
        init_reply[10] = 24; // 24 mm tape
        init_reply[11] = 1; // Laminated
        session.transport.status_reply.set(Some(init_reply));
        session.init().unwrap();
        session.transport.writes.borrow_mut().clear();

        let phase_packet = |status_type: u8, phase_type: u8| {
            let mut pkt = init_reply;
            pkt[18] = status_type;
            pkt[19] = phase_type;
            pkt.to_vec()
        };

        // Page 1 (intermediate, chain_print = true): must send immediately,
        // finalize with 0x0C, n9 = 1, M = 0x00, K = 0x0C, and wait for
        // Waiting-to-receive before returning.
        session.transport.reads.borrow_mut().extend([
            phase_packet(6, 1), // Phase change: Printing
            phase_packet(1, 0), // Printing completed
            phase_packet(6, 0), // Phase change: Waiting to receive
        ]);
        session
            .print_raster(
                &[vec![0xFF; 16]],
                true,
                false,
                true,
                false,
                protocol::PrintQuality::Standard,
            )
            .unwrap();
        assert!(session.is_mid_chain());
        let page1_sent: Vec<Vec<u8>> = session.transport.writes.borrow_mut().drain(..).collect();
        assert_eq!(page1_sent.last().unwrap(), &vec![0x0C]);
        assert!(
            page1_sent
                .iter()
                .any(|c| c.starts_with(&[0x1B, 0x69, 0x7A]) && c[11] == 1)
        );
        assert!(page1_sent.contains(&vec![0x1B, 0x69, 0x4D, 0x00]));
        assert!(page1_sent.contains(&vec![0x1B, 0x69, 0x41, 0x01]));
        assert!(page1_sent.contains(&vec![0x1B, 0x69, 0x4B, 0x0C]));
        // Page 1 must have consumed its full status handshake.
        assert!(session.transport.reads.borrow().is_empty());

        // Page 2 (final, chain_print = false): must finalize with 0x1A,
        // n9 = 2, M = 0x40, K = 0x0C, and clear is_mid_chain().
        session.transport.reads.borrow_mut().extend([
            phase_packet(6, 1),
            phase_packet(1, 0),
            phase_packet(6, 0),
        ]);
        session
            .print_raster(
                &[vec![0xAA; 16]],
                false,
                false,
                true,
                false,
                protocol::PrintQuality::Standard,
            )
            .unwrap();
        assert!(!session.is_mid_chain());
        let page2_sent: Vec<Vec<u8>> = session.transport.writes.borrow_mut().drain(..).collect();
        // Final page sends 0x1A, waits for completion, then resets dynamic
        // command mode (`ESC i a FF`) per Brother E560BT manual §2.2.3 item 17.
        assert_eq!(page2_sent.last().unwrap(), &vec![0x1B, 0x69, 0x61, 0xFF]);
        assert_eq!(page2_sent[page2_sent.len() - 2], vec![0x1A]);
        assert!(
            page2_sent
                .iter()
                .any(|c| c.starts_with(&[0x1B, 0x69, 0x7A]) && c[11] == 2)
        );
        assert!(page2_sent.contains(&vec![0x1B, 0x69, 0x4D, 0x40]));
        assert!(page2_sent.contains(&vec![0x1B, 0x69, 0x41, 0x01]));
        assert!(page2_sent.contains(&vec![0x1B, 0x69, 0x4B, 0x0C]));
        assert!(page2_sent.contains(&vec![0x1B, 0x69, 0x70, 0x01]));
        assert!(page2_sent.contains(&vec![0x1B, 0x69, 0x4C, 0x00, 0x01, 0x01]));
        assert!(page2_sent.contains(&vec![0x1B, 0x69, 0x43, 0x01, 0xFF, 0xFF, 0xFF]));
        assert!(session.transport.reads.borrow().is_empty());
    }

    #[test]
    fn e560bt_bluetooth_accepts_high_res_180x360_and_rejects_draft() {
        let mut session =
            PrinterSession::new(ScriptedTransport::new(), ModelProfile::e560bt_bluetooth());
        let mut init_reply = [0u8; STATUS_PACKET_SIZE];
        init_reply[..5].copy_from_slice(&[0x80, 0x20, 0x42, 0x30, 0x7f]); // PT-E560BT
        init_reply[10] = 24;
        init_reply[11] = 1;
        session.transport.status_reply.set(Some(init_reply));
        session.init().unwrap();
        session.transport.writes.borrow_mut().clear();

        let phase_packet = |status_type: u8, phase_type: u8| {
            let mut pkt = init_reply;
            pkt[18] = status_type;
            pkt[19] = phase_type;
            pkt.to_vec()
        };
        session.transport.reads.borrow_mut().extend([
            phase_packet(6, 1),
            phase_packet(1, 0),
            phase_packet(6, 0),
        ]);

        // HighRes (180x360 dpi) must succeed and set ESC i K bit 6 (0x40).
        session
            .print_raster(
                &[vec![0xFF; 16]],
                false,
                false,
                false,
                false,
                protocol::PrintQuality::HighRes,
            )
            .unwrap();
        let sent: Vec<Vec<u8>> = session.transport.writes.borrow_mut().drain(..).collect();
        assert!(
            sent.iter()
                .any(|c| c.len() == 4 && c[..3] == [0x1B, 0x69, 0x4B] && (c[3] & 0x40) != 0)
        );

        // Draft is not supported on PT-E560BT.
        let err = session
            .print_raster(
                &[vec![0xFF; 16]],
                false,
                false,
                false,
                false,
                protocol::PrintQuality::Draft,
            )
            .unwrap_err();
        assert!(matches!(err, PtouchError::UnsupportedQuality(_)));

        // Heat-shrink tube (0x11) must reject HighRes before sending bytes,
        // while Flexible ID TZe laminated tape (0x14) is allowed to proceed.
        let mut tube_reply = init_reply;
        tube_reply[11] = 0x11;
        session.transport.status_reply.set(Some(tube_reply));
        session.init().unwrap();
        session.transport.writes.borrow_mut().clear();
        let err = session
            .print_raster(
                &[vec![0xFF; 16]],
                false,
                false,
                false,
                false,
                protocol::PrintQuality::HighRes,
            )
            .unwrap_err();
        assert!(matches!(err, PtouchError::UnsupportedOperation(_)));
        assert!(session.transport.writes.borrow().is_empty());

        let mut flex_reply = init_reply;
        flex_reply[11] = 0x14;
        session.transport.status_reply.set(Some(flex_reply));
        session.init().unwrap();
        session.transport.writes.borrow_mut().clear();
        let mut p1 = flex_reply;
        p1[18] = 0x06;
        p1[19] = 0x01;
        let mut p2 = flex_reply;
        p2[18] = 0x01;
        p2[19] = 0x01;
        let mut p3 = flex_reply;
        p3[18] = 0x06;
        p3[19] = 0x00;
        *session.transport.reads.borrow_mut() =
            VecDeque::from([p1.to_vec(), p2.to_vec(), p3.to_vec()]);
        session
            .print_raster(
                &[vec![0xFF; 16]],
                false,
                false,
                false,
                false,
                protocol::PrintQuality::HighRes,
            )
            .unwrap();
        assert!(!session.transport.writes.borrow().is_empty());
    }

    #[test]
    fn e560bt_standalone_full_cut_each_pages_emit_identical_headers_and_margins() {
        let mut session =
            PrinterSession::new(ScriptedTransport::new(), ModelProfile::e560bt_bluetooth());
        let mut init_reply = [0u8; STATUS_PACKET_SIZE];
        init_reply[..5].copy_from_slice(&[0x80, 0x20, 0x42, 0x30, 0x7f]);
        init_reply[10] = 24;
        init_reply[11] = 1; // Laminated
        session.transport.status_reply.set(Some(init_reply));
        let phase_packet = |status_type: u8, phase_type: u8| {
            let mut pkt = init_reply;
            pkt[18] = status_type;
            pkt[19] = phase_type;
            pkt.to_vec()
        };
        let opts = protocol::JobOptions {
            media_width: 24,
            chain_print: false,
            cut_mode: protocol::CutMode::FullCutEach,
            trailing_margin_dots: Some(14),
            quality: protocol::PrintQuality::HighRes,
            ..Default::default()
        };

        let mut pages = Vec::new();
        for _ in 0..2 {
            session.transport.status_reply.set(Some(init_reply));
            session.init().unwrap();
            session.transport.writes.borrow_mut().clear();
            session.transport.reads.borrow_mut().extend([
                phase_packet(6, 1),
                phase_packet(1, 0),
                phase_packet(6, 0),
            ]);
            session
                .print_raster_with_job_options(&[vec![0xFF; 16]], opts)
                .unwrap();
            assert!(!session.is_mid_chain());
            pages.push(
                session
                    .transport
                    .writes
                    .borrow_mut()
                    .drain(..)
                    .collect::<Vec<_>>(),
            );
        }
        // Both standalone pages must emit byte-identical commands (same n9=2,
        // same M=0x40, same ESC i d 28 00, same 0x1A finalize + ESC i a FF).
        assert_eq!(pages[0], pages[1]);
        assert_eq!(pages[0].last().unwrap(), &vec![0x1B, 0x69, 0x61, 0xFF]);
        assert_eq!(pages[0][pages[0].len() - 2], vec![0x1A]);
    }

    #[test]
    fn e560bt_bluetooth_coalesces_raster_lines_and_uses_200_byte_invalidate() {
        let mut session =
            PrinterSession::new(ScriptedTransport::new(), ModelProfile::e560bt_bluetooth());
        let mut init_reply = [0u8; STATUS_PACKET_SIZE];
        init_reply[..5].copy_from_slice(&[0x80, 0x20, 0x42, 0x30, 0x7f]);
        init_reply[10] = 24;
        init_reply[11] = 1;
        session.transport.status_reply.set(Some(init_reply));
        session.init().unwrap();
        let init_writes: Vec<Vec<u8>> = session.transport.writes.borrow_mut().drain(..).collect();
        // 200 zero bytes + ESC @ = 202 bytes; no premature ESC i ! 00 during init.
        assert_eq!(init_writes[0].len(), 202);
        assert!(init_writes[0][..200].iter().all(|&b| b == 0));
        assert_eq!(&init_writes[0][200..], &[0x1B, 0x40]);
        assert!(!init_writes.contains(&vec![0x1B, 0x69, 0x21, 0x00]));

        let phase_packet = |status_type: u8, phase_type: u8| {
            let mut pkt = init_reply;
            pkt[18] = status_type;
            pkt[19] = phase_type;
            pkt.to_vec()
        };
        session.transport.reads.borrow_mut().extend([
            phase_packet(6, 1),
            phase_packet(1, 0),
            phase_packet(6, 0),
        ]);
        // 200 non-blank raster lines (~5 bytes each in TIFF RLE = ~1000 bytes)
        // must coalesce into far fewer than 200 RFCOMM writes (<= 256 B each).
        let lines = vec![vec![0xFF; 16]; 200];
        session
            .print_raster(
                &lines,
                false,
                false,
                false,
                false,
                protocol::PrintQuality::HighRes,
            )
            .unwrap();
        let writes: Vec<Vec<u8>> = session.transport.writes.borrow_mut().drain(..).collect();
        assert!(
            writes.len() < 30,
            "expected coalesced RFCOMM frames, got {} writes",
            writes.len()
        );
        assert!(writes.iter().all(|w| w.len() <= 256));
    }
}
