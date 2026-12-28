// SPDX-License-Identifier: GPL-3.0-or-later
//! Bluetooth access to paired PT-P710BT and PT-D610BT printers on Linux and PT-P300BT on macOS.
//!
//! This module is gated by the `bluetooth` Cargo feature of `ptouch-core`.
//! The CLI and GUI enable it automatically on Linux and macOS.
//! USB constructors and discovery are unaffected by Bluetooth support.
//!
//! On Linux, pair the printer with BlueZ.
//! On macOS, pair in Bluetooth settings and grant the calling app Bluetooth access.
//! Do not call blocking session methods from an egui frame callback.
//!
//! ```no_run
//! use ptouch_core::{BluetoothDevice, Result};
//!
//! fn main() -> Result<()> {
//!     let mut printer = BluetoothDevice::open("AA:BB:CC:DD:EE:FF")?;
//!     let status = printer.query_status()?;
//!     println!("{} mm {}", status.media_width, status.media_type_name());
//!     printer.close()
//! }
//! ```
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "linux")]
use linux::NativeTransport;
#[cfg(target_os = "macos")]
use macos::NativeTransport;

use crate::{
    device::{DeviceFlags, PrinterInfo},
    error::{PtouchError, Result},
    protocol::PrintQuality,
    session::{PrinterSession, print_status_is_ready},
    status::PrinterStatus,
};

/// A Bluetooth connection to a paired printer.
///
/// On macOS, the connection is neither `Send` nor `Sync`. Use it on the
/// main thread so blocking calls can service its run loop.
///
/// The PT-P300BT profile accepts only the verified 12 mm tape. Supply
/// 16-byte raster lines in bottom-to-top dot order. Only the middle 64 dots
/// may be marked.
#[cfg_attr(
    target_os = "macos",
    doc = r#"
Native handles cannot be moved across threads.

```compile_fail
fn requires_send<T: Send>() {}
requires_send::<ptouch_core::BluetoothDevice>();
```

Native handles cannot be shared across threads.

```compile_fail
fn requires_sync<T: Sync>() {}
requires_sync::<ptouch_core::BluetoothDevice>();
```
"#
)]
pub struct BluetoothDevice {
    session: PrinterSession<NativeTransport>,
    // Completion notifications replace the session status between copies.
    initialized_tape: Option<PrinterStatus>,
}

/// A Bluetooth device paired with this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedBluetoothDevice {
    /// Display name reported by the device.
    pub name: String,
    /// Stable colon-separated Bluetooth address accepted by
    /// [`BluetoothDevice::open`].
    pub address: String,
}

impl BluetoothDevice {
    /// List paired devices without connecting to them.
    ///
    /// Linux lists supported printers across all BlueZ adapters.
    /// macOS lists all paired devices, including unsupported models, and
    /// requires a call from the main thread.
    pub fn paired_devices() -> Result<Vec<PairedBluetoothDevice>> {
        NativeTransport::paired_devices().map(|devices| {
            devices
                .into_iter()
                .map(|(name, address)| PairedBluetoothDevice { name, address })
                .collect()
        })
    }

    /// Open an already-paired printer by its colon-separated Bluetooth address.
    ///
    /// Call from the main thread on macOS. On Linux the address must match a
    /// printer paired on a single adapter. Call [`Self::init`] before printing.
    pub fn open(address: &str) -> Result<Self> {
        let (transport, profile) = NativeTransport::open(address)?;
        Ok(Self {
            session: PrinterSession::new(transport, profile),
            initialized_tape: None,
        })
    }
    /// Model name, independent of USB identifiers.
    pub fn model_name(&self) -> &'static str {
        self.session.profile.name
    }
    /// Resolution in dots per inch.
    pub fn dpi(&self) -> u16 {
        self.session.profile.dpi
    }
    /// Capabilities and protocol options for the active Bluetooth connection.
    pub fn flags(&self) -> DeviceFlags {
        self.session.flags()
    }
    /// Raster transfer width, distinct from the printable tape width.
    pub fn raster_width_px(&self) -> u16 {
        self.session.raster_width_px()
    }
    /// Whether the printer can leave the tape in place between labels.
    pub fn supports_chain(&self) -> bool {
        self.session.profile.supports_chain()
    }
    /// Whether the printer can cut before a label.
    pub fn supports_precut(&self) -> bool {
        self.session.profile.supports_precut()
    }
    /// Set the time limit for sending one label and waiting for the printer.
    pub fn set_job_timeout(&mut self, timeout: std::time::Duration) -> Result<()> {
        self.session.set_job_timeout(timeout)
    }
    /// Attach a cooperative cancellation token checked between transfers.
    pub fn set_cancellation_token(&mut self, token: crate::CancellationToken) {
        self.session.cancellation = token;
    }
    /// Printable dots across the installed tape, if known.
    pub fn tape_width_px(&self) -> Option<u16> {
        self.session.tape_width_px()
    }
    /// Most recently received status.
    pub fn status(&self) -> Option<&PrinterStatus> {
        self.session.status()
    }
    /// Whether the session is initialized. A failed transfer or completion
    /// check clears this flag. A rejected preflight leaves it set.
    pub fn is_initialized(&self) -> bool {
        self.session.is_initialized()
    }
    /// Initialize the printer and remember the tape for all copies and rows.
    /// After changing tape, initialize again and render for the new dimensions.
    pub fn init(&mut self) -> Result<()> {
        self.initialized_tape = None;
        self.session.init()?;
        self.initialized_tape = self.session.status().cloned();
        Ok(())
    }
    /// Request one status frame while idle, without initializing the printer.
    /// The snapshot retains device errors and power-off reports. Missing,
    /// malformed or mismatched replies and transport failures return an error.
    pub fn query_info(&mut self) -> Result<PrinterInfo> {
        self.session.query_info()
    }
    /// Probe status without reset. Bluetooth requires a reply, so success
    /// always contains a status, even when the printer reports a fault.
    pub fn probe_status(&mut self) -> Result<Option<&PrinterStatus>> {
        self.session.probe_status()
    }
    /// Query status without resetting the printer. Includes device faults.
    pub fn query_status(&mut self) -> Result<&PrinterStatus> {
        self.session.query_status()
    }
    /// Print one standard-quality label with the model's default finishing.
    ///
    /// The PT-P710BT and PT-D610BT request a final cut.
    /// The PT-P300BT has a manual cutter. For this model, only a completion
    /// notification confirms the job.
    ///
    /// A failed job is never automatically resubmitted. After a communication
    /// failure, inspect the printer before submitting another label.
    pub fn print_raster(&mut self, lines: &[Vec<u8>]) -> Result<()> {
        self.print_raster_with_options(lines, false, false, false, false, PrintQuality::Standard)
    }

    /// Print one label with the default finishing on the tape used for a preview.
    ///
    /// Pass the status from [`Self::query_info`]. The final status request
    /// must match its model, tape width in millimeters, media type and colors.
    /// Refresh the preview if any of these values change.
    pub fn print_raster_for_tape(
        &mut self,
        lines: &[Vec<u8>],
        expected: &PrinterStatus,
    ) -> Result<()> {
        self.check_raster(lines, Some(expected))?;
        self.session
            .print_raster(lines, false, false, false, false, PrintQuality::Standard)
    }

    /// Print one label using a full [`crate::protocol::JobOptions`] struct,
    /// optionally validating against the previewed cassette status.
    pub fn print_raster_job(
        &mut self,
        lines: &[Vec<u8>],
        expected: Option<&PrinterStatus>,
        opts: crate::protocol::JobOptions,
    ) -> Result<()> {
        self.check_raster(lines, expected)?;
        self.session.print_raster_with_job_options(lines, opts)
    }

    /// Print one label with explicit cut options on the tape used for a preview.
    ///
    /// Pass the status from [`Self::query_info`] on the first page so a
    /// cassette swap between preview and print is rejected before data leaves
    /// the host.
    #[allow(clippy::too_many_arguments)]
    pub fn print_raster_with_options_for_tape(
        &mut self,
        lines: &[Vec<u8>],
        expected: &PrinterStatus,
        chain_print: bool,
        precut: bool,
        half_cut: bool,
        special_tape: bool,
        quality: PrintQuality,
    ) -> Result<()> {
        self.check_raster(lines, Some(expected))?;
        self.session
            .print_raster(lines, chain_print, precut, half_cut, special_tape, quality)
    }

    /// Print one label. Supply one full-width raster line per column.
    ///
    /// Set `chain_print` to hold the tape for the next label and `precut` to
    /// request a cut before printing. The PT-P300BT uses standard quality
    /// and a manual cutter.
    pub fn print_raster_with_options(
        &mut self,
        lines: &[Vec<u8>],
        chain_print: bool,
        precut: bool,
        half_cut: bool,
        special_tape: bool,
        quality: PrintQuality,
    ) -> Result<()> {
        self.check_raster(lines, None)?;
        self.session
            .print_raster(lines, chain_print, precut, half_cut, special_tape, quality)
    }

    fn check_raster(&mut self, lines: &[Vec<u8>], expected: Option<&PrinterStatus>) -> Result<()> {
        if !self.session.is_initialized() {
            return Err(PtouchError::NotInitialized);
        }
        // Per Brother PT-E560BT Raster Reference §6.4, subsequent pages in a
        // buffered multi-page batch follow `Phase change: Waiting to receive`
        // directly without injecting an intermediate `ESC i S` status query.
        // Validate the fresh post-page status already stored by `wait_until_ready`.
        let status = if self.session.is_mid_chain() {
            self.session
                .status()
                .ok_or(PtouchError::NotInitialized)?
                .clone()
        } else {
            self.session.query_status()?.clone()
        };
        print_status_is_ready(&status)?;
        if status.phase_type != 0 || status.phase_number() != 0 {
            return Err(PtouchError::StatusError("Printer is busy".into()));
        }
        let expected = expected
            .or(self.initialized_tape.as_ref())
            .ok_or(PtouchError::NotInitialized)?;
        if !status.has_usable_media()
            || status.model_code != expected.model_code
            || status.media_width != expected.media_width
            || status.media_type != expected.media_type
            || status.tape_color != expected.tape_color
            || status.text_color != expected.text_color
        {
            return Err(PtouchError::StatusError(
                "Printer or tape changed. Refresh the printer before printing.".into(),
            ));
        }
        let width = status.media_width;
        if self.tape_width_px().is_none() {
            return Err(PtouchError::UnknownTapeWidth(width));
        }
        let line_bytes = usize::from(self.raster_width_px()).div_ceil(8);
        if lines.is_empty() || lines.iter().any(|line| line.len() != line_bytes) {
            return Err(PtouchError::SendFailed(format!(
                "{} requires a nonempty raster with {line_bytes} bytes per line",
                self.model_name()
            )));
        }
        Ok(())
    }
    /// Close the RFCOMM channel.
    ///
    /// On macOS, the session assumes exclusive access to the printer and
    /// synchronously closes its baseband connection.
    ///
    /// Dropping the connection also attempts cleanup. Call this method
    /// explicitly to receive any errors.
    pub fn close(self) -> Result<()> {
        self.session.close()
    }
}
