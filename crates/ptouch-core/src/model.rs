// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>
// SPDX-FileCopyrightText: Dominic Radermacher and the ptouch-print contributors
//
// Portions derived from ptouch-print, licensed GPL-3.0-or-later:
// https://git.familie-radermacher.ch/linux/ptouch-print.git

//! Model capabilities independent of connection identifiers.

use crate::{
    device::{DeviceFlags, DeviceInfo},
    tape,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dialect {
    Raster,
    P300Bt,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ModelProfile {
    pub(crate) dialect: Dialect,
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
            status_model: None,
            name: info.name,
            raster_width_px: info.max_px,
            dpi: info.dpi,
            flags: info.flags,
        }
    }
}

impl ModelProfile {
    pub(crate) fn supports_chain(self) -> bool {
        self.dialect != Dialect::P300Bt
    }

    pub(crate) fn supports_precut(self) -> bool {
        self.flags.contains(DeviceFlags::HAS_PRECUT)
    }

    #[cfg(any(test, all(feature = "bluetooth", target_os = "macos")))]
    pub(crate) const P300BT: Self = Self {
        dialect: Dialect::P300Bt,
        status_model: Some(0x72),
        name: "PT-P300BT",
        raster_width_px: 128, // raster transfer width, separate from printable width
        dpi: 180,
        flags: DeviceFlags::NONE,
    };

    #[cfg(any(test, all(feature = "bluetooth", target_os = "linux")))]
    pub(crate) fn p710bt_bluetooth() -> Self {
        let profile = Self::from(&crate::device::PT_P710BT);
        Self {
            status_model: Some(0x76),
            flags: profile.flags
                | DeviceFlags::P700_INIT
                | DeviceFlags::USE_INFO_CMD
                | DeviceFlags::P710BT_RASTER,
            ..profile
        }
    }

    pub(crate) fn tape_width_px(self, width_mm: u8) -> Option<u16> {
        match self.dialect {
            Dialect::Raster if self.flags.uses_tze_page_settings() => {
                tape::tze_raster_pixels(width_mm)
            }
            Dialect::Raster => {
                tape::tape_pixels(width_mm, self.dpi).map(|px| px.min(self.raster_width_px))
            }
            // Only this tape profile has been physically verified so far.
            Dialect::P300Bt if width_mm == 12 => Some(64),
            Dialect::P300Bt => None,
        }
    }
}
