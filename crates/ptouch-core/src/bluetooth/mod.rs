// SPDX-License-Identifier: GPL-3.0-or-later
//! Native macOS Bluetooth support for the PT-P300BT.
//!
//! Enable the `bluetooth` Cargo feature. Pair the printer in macOS settings,
//! grant Bluetooth access to the calling application, and open it by address.
//! Native objects must stay on the main thread; methods service its run loop.
//! Do not call blocking session methods from an egui frame callback. GUI service
//! integration is a separate step. This connection assumes exclusive ownership
//! of the printer: close also disconnects its Bluetooth baseband connection.
mod macos;

use crate::{
    error::{PtouchError, Result},
    protocol::PrintQuality,
    session::PrinterSession,
    status::PrinterStatus,
};
use macos::NativeTransport;

/// A main-thread native Bluetooth connection to a PT-P300BT.
///
/// Supports the physically verified 12mm tape profile. It is neither `Send`
/// nor `Sync`. Raster buffers are 16 bytes wide; only the middle 64 dots may
/// be marked. The existing renderer's bottom-to-top dot order is required.
/// USB constructors and discovery are unaffected by Bluetooth support.
///
/// Native handles cannot be moved across threads:
/// ```compile_fail
/// fn requires_send<T: Send>() {}
/// requires_send::<ptouch_core::BluetoothDevice>();
/// ```
/// Nor can they be shared across threads:
/// ```compile_fail
/// fn requires_sync<T: Sync>() {}
/// requires_sync::<ptouch_core::BluetoothDevice>();
/// ```
pub struct BluetoothDevice {
    session: PrinterSession<NativeTransport>,
}

/// A device already paired in macOS Bluetooth settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedBluetoothDevice {
    /// Display name reported by the device.
    pub name: String,
    /// Stable colon-separated Bluetooth address accepted by
    /// [`BluetoothDevice::open`].
    pub address: String,
}

impl BluetoothDevice {
    /// List devices already paired in macOS Bluetooth settings.
    ///
    /// This identifies explicit addresses for [`Self::open`]; it does not
    /// connect to the devices or claim that every listed model is supported.
    /// Must be called on the main thread.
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
    /// Must be called on the main thread. Call [`Self::init`] before printing.
    pub fn open(address: &str) -> Result<Self> {
        let (transport, profile) = NativeTransport::open(address)?;
        Ok(Self {
            session: PrinterSession::new(transport, profile),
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
    /// Printable dot count for the current tape, or None for an unverified width.
    pub fn tape_width_px(&self) -> Option<u16> {
        self.session.tape_width_px()
    }
    /// Most recently received status.
    pub fn status(&self) -> Option<&PrinterStatus> {
        self.session.status()
    }
    /// Whether initialization succeeded.
    pub fn is_initialized(&self) -> bool {
        self.session.is_initialized()
    }
    /// Initialize raster mode and query status, without inventing USB IDs.
    pub fn init(&mut self) -> Result<()> {
        self.session.init()
    }
    /// Query status without resetting the printer.
    pub fn query_status(&mut self) -> Result<&PrinterStatus> {
        self.session.query_status()
    }
    /// Print one label and wait for the printer's completion notification.
    ///
    /// Rejects unverified tape widths and marks outside the printable area.
    /// Phase changes do not indicate completion; errors and timeouts fail the
    /// operation. A failed job is never automatically resubmitted.
    /// The PT-P300BT has a manual cutter.
    pub fn print_raster(&mut self, lines: &[Vec<u8>]) -> Result<()> {
        self.print_raster_with_options(lines, false, false, PrintQuality::Standard)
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
        quality: PrintQuality,
    ) -> Result<()> {
        if !self.session.is_initialized() {
            return Err(PtouchError::NotInitialized);
        }
        // Refresh readiness and media before constructing a new job.
        self.session.query_status()?;
        self.session
            .print_raster(lines, chain_print, precut, quality)
    }
    /// Close the RFCOMM channel and its exclusively owned baseband connection.
    ///
    /// Apple's baseband close API is synchronous. Drop also attempts cleanup;
    /// explicit close allows errors to be observed.
    pub fn close(self) -> Result<()> {
        self.session.close()
    }
}
