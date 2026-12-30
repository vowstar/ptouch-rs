// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>
// SPDX-FileCopyrightText: Dominic Radermacher and the ptouch-print contributors
//
// Portions derived from ptouch-print, licensed GPL-3.0-or-later:
// https://git.familie-radermacher.ch/linux/ptouch-print.git

//! Model capabilities independent of connection identifiers.

use crate::{
    device::{DeviceFlags, DeviceInfo, PT_D610BT, PT_P710BT},
    error::{PtouchError, Result},
    status::PrinterStatus,
    tape::{self, TapeInfo},
};

use crate::device::PT_E560BT;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dialect {
    Raster,
    P300Bt,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ModelProfile {
    pub(crate) dialect: Dialect,
    pub(crate) bluetooth: bool,
    pub(crate) status_model: Option<u8>,
    pub(crate) name: &'static str,
    pub(crate) raster_width_px: u16,
    pub(crate) dpi: u16,
    pub(crate) flags: DeviceFlags,
}

impl From<&DeviceInfo> for ModelProfile {
    fn from(info: &DeviceInfo) -> Self {
        Self {
            dialect: Dialect::Raster,
            bluetooth: false,
            status_model: if info.pid == PT_P710BT.pid {
                Some(0x76)
            } else if info.pid == PT_D610BT.pid {
                Some(0x7c)
            } else if info.pid == PT_E560BT.pid {
                // Confirmed on PT-E560BT hardware (2026-12-20) and Brother
                // PT-E310BT/E510/E560BT Raster Command Reference §3.1.
                Some(0x7f)
            } else {
                None
            },
            name: info.name,
            raster_width_px: info.max_px,
            dpi: info.dpi,
            flags: info.flags,
        }
    }
}

impl ModelProfile {
    pub(crate) fn check_status_identity(self, status: &PrinterStatus) -> Result<()> {
        let Some(expected) = self.status_model else {
            return Ok(());
        };
        if status.brother_code != 0x42
            || status.series_code != 0x30
            || status.model_code != expected
        {
            return Err(PtouchError::StatusError(format!(
                "Unexpected status identity for {} (header {:02x?})",
                self.name,
                &status.to_bytes()[..5]
            )));
        }
        Ok(())
    }

    pub(crate) fn supports_chain(self) -> bool {
        self.dialect != Dialect::P300Bt
    }

    pub(crate) fn supports_precut(self) -> bool {
        self.flags.contains(DeviceFlags::HAS_PRECUT)
    }

    #[cfg(any(test, all(feature = "bluetooth", target_os = "macos")))]
    pub(crate) const P300BT: Self = Self {
        dialect: Dialect::P300Bt,
        bluetooth: true,
        status_model: Some(0x72),
        name: "PT-P300BT",
        raster_width_px: 128, // raster transfer width, separate from printable width
        dpi: 180,
        flags: DeviceFlags::NONE,
    };

    #[cfg(any(test, all(feature = "bluetooth", target_os = "linux")))]
    pub(crate) fn p710bt_bluetooth() -> Self {
        let profile = Self::from(&PT_P710BT);
        Self {
            bluetooth: true,
            flags: profile.flags
                | DeviceFlags::P700_INIT
                | DeviceFlags::USE_INFO_CMD
                | DeviceFlags::P710BT_RASTER,
            ..profile
        }
    }

    #[cfg(any(test, all(feature = "bluetooth", target_os = "linux")))]
    pub(crate) fn d610bt_bluetooth() -> Self {
        let profile = Self::from(&PT_D610BT);
        Self {
            bluetooth: true,
            // Tested over USB only: Bluetooth keeps its existing behavior.
            flags: profile
                .flags
                .difference(DeviceFlags::WAIT_FOR_RECEIVE_READY | DeviceFlags::RESET_BETWEEN_PAGES),
            ..profile
        }
    }

    #[cfg(any(test, all(feature = "bluetooth", target_os = "linux")))]
    pub(crate) fn e560bt_bluetooth() -> Self {
        // The PT-E560BT USB profile is hardware-verified and already carries
        // AUTO_STATUS_NOTIFICATION + WAIT_FOR_RECEIVE_READY; the generic SPP
        // transport reuses them unchanged, with status model byte 0x7F
        // verified on hardware and in Brother's E560BT reference (§3.1).
        let profile = Self::from(&PT_E560BT);
        Self {
            bluetooth: true,
            ..profile
        }
    }

    pub(crate) fn tape_info(self, width_mm: u8) -> Option<TapeInfo> {
        if self.dialect == Dialect::P300Bt {
            return None;
        }
        tape::supported_tapes_for_profile(self.flags, self.dpi)
            .iter()
            .find(|tape| tape.width_mm == width_mm)
            .map(|tape| TapeInfo {
                pixels: tape.pixels.min(self.raster_width_px),
                ..*tape
            })
    }

    pub(crate) fn tape_width_px(self, width_mm: u8) -> Option<u16> {
        match self.dialect {
            Dialect::Raster => self.tape_info(width_mm).map(|tape| tape.pixels),
            // Only this tape profile has been physically verified so far.
            Dialect::P300Bt if width_mm == 12 => Some(64),
            Dialect::P300Bt => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn e560bt_bluetooth_profile_matches_verified_usb_capabilities() {
        let profile = ModelProfile::e560bt_bluetooth();
        assert!(profile.bluetooth);
        assert_eq!(profile.name, "PT-E560BT");
        // The hardware-verified USB flag set carries over unchanged.
        assert!(
            profile
                .flags
                .contains(DeviceFlags::AUTO_STATUS_NOTIFICATION)
        );
        assert!(profile.flags.contains(DeviceFlags::WAIT_FOR_RECEIVE_READY));
        assert!(profile.flags.contains(DeviceFlags::D460BT_MAGIC));
        assert!(profile.flags.contains(DeviceFlags::USE_INFO_CMD));
        // Hardware-verified PT-E560BT model byte (Brother manual §3.1).
        assert_eq!(profile.status_model, Some(0x7f));
    }

    #[test]
    fn d610bt_bluetooth_profile_adds_auto_status_notification() {
        let profile = ModelProfile::d610bt_bluetooth();
        assert!(profile.bluetooth);
        assert!(
            profile
                .flags
                .contains(DeviceFlags::AUTO_STATUS_NOTIFICATION)
        );
    }
}
