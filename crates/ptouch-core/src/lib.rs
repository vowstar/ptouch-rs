// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Brother P-Touch printer protocol library.
//!
//! This crate handles printer discovery, command construction, status parsing,
//! and raster data transmission over USB, Bluetooth or a local network.
//!
//! USB support is built in. The optional `bluetooth` feature exposes the
//! Bluetooth API on Linux and macOS. The CLI and GUI enable it automatically.

mod model;
mod p300bt;
mod session;

#[cfg(all(feature = "bluetooth", any(target_os = "linux", target_os = "macos")))]
pub mod bluetooth;

pub mod control;
pub mod device;
pub mod diagnostics;
pub mod error;
pub mod network;
pub mod protocol;
pub mod status;
pub mod tape;
pub mod transport;

// Re-export commonly used types at the crate root.
#[cfg(all(feature = "bluetooth", any(target_os = "linux", target_os = "macos")))]
pub use bluetooth::BluetoothDevice;
pub use control::CancellationToken;
pub use device::{DeviceFlags, DeviceInfo, PrinterInfo};
pub use error::{PtouchError, Result};
pub use protocol::{CutMode, PrintQuality};
pub use session::PrintOutcome;
pub use status::PrinterStatus;
pub use tape::TapeInfo;
pub use transport::PtouchDevice;

/// Windows USBPRINT transport for PT-P710BT.
#[cfg(windows)]
pub mod usbprint;
