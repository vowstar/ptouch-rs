// SPDX-License-Identifier: MIT

//! Linux Bluetooth operations run on the printer worker. Each operation owns its connection.

use super::{PrintFailure, PrinterResponse, PrinterTarget};
use ptouch_core::{BluetoothDevice, PrintOutcome, PrinterInfo, PrinterStatus, PtouchError};

pub(super) fn paired_printers() -> Result<Vec<PrinterTarget>, String> {
    let printers = BluetoothDevice::paired_devices().map_err(|e| e.to_string())?;
    Ok(printers
        .into_iter()
        .map(|printer| PrinterTarget::Bluetooth {
            name: printer.name,
            address: printer.address,
        })
        .collect())
}

fn open(address: &str) -> Result<BluetoothDevice, String> {
    BluetoothDevice::open(address)
        .map_err(|error| format!("{error}. Check pairing, wake the printer and click Refresh."))
}

pub(super) fn poll(address: &str) -> Result<PrinterResponse, String> {
    let mut printer = open(address)?;
    let info = printer.query_info();
    let _ = printer.close();
    connection(info.map_err(|error| error.to_string())?)
}

fn connection(info: PrinterInfo) -> Result<PrinterResponse, String> {
    let status = info.status.ok_or("No printer status. Click Refresh.")?;
    if status.status_type == 4 {
        return Err("Printer turned off. Wake it and click Refresh.".into());
    }
    if status.has_error() || status.status_type == 2 {
        return Err(format!(
            "{}. Check the printer and click Refresh.",
            status.error_description()
        ));
    }
    if status.phase_type != 0 || status.phase_number() != 0 {
        return Err("Printer is busy. Click Refresh when it stops.".into());
    }
    let tape_width_px = info.tape_width_px.ok_or_else(|| {
        if status.media_width == 0 || matches!(status.media_type, 0 | 0xff) {
            "Insert a tape cassette and click Refresh.".into()
        } else {
            format!(
                "Unsupported {} mm tape. Change the cassette and click Refresh.",
                status.media_width
            )
        }
    })?;
    Ok(PrinterResponse::Connected {
        model_name: info.model_name.into(),
        media_width: status.media_width,
        media_type: status.media_type_name().into(),
        max_px: info.raster_width_px,
        dpi: info.dpi,
        quality_modes: info.model_name == "PT-E560BT",
        tape_width_px,
        preview_status: Some(status),
    })
}

pub(super) fn print(
    address: &str,
    lines: &[Vec<u8>],
    expected: Option<&PrinterStatus>,
    options: ptouch_core::protocol::JobOptions,
) -> Result<PrintOutcome, PrintFailure> {
    let expected =
        expected.ok_or_else(|| PrintFailure::before_print("Refresh before printing."))?;
    let mut printer = open(address).map_err(PrintFailure::before_print)?;
    printer.init().map_err(PrintFailure::before_print)?;
    let result = match printer.print_raster_job(lines, Some(expected), options) {
        Ok(()) => Ok(PrintOutcome::Completed),
        Err(PtouchError::CompletionUnknown) => Ok(PrintOutcome::SubmittedUnconfirmed),
        Err(error) => Err(PrintFailure {
            message: error.to_string(),
            needs_check: !printer.is_initialized(),
        }),
    };
    let _ = printer.close();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bluetooth_faults_and_missing_geometry_block_printing() {
        for (field, value, expected) in [
            (9, 0x20, "Overheating"),
            (18, 2, "unspecified error"),
            (18, 4, "turned off"),
            (19, 1, "busy"),
            (20, 1, "busy"),
            (10, 0, "Insert"),
            (11, 0xff, "Insert"),
            (10, 19, "Unsupported 19 mm"),
        ] {
            let mut frame = [0; 32];
            frame[..5].copy_from_slice(&[0x80, 0x20, 0x42, 0x30, 0x76]);
            frame[10..12].copy_from_slice(&[24, 1]);
            frame[field] = value;
            let info = PrinterInfo {
                model_name: "PT-P710BT",
                raster_width_px: 128,
                dpi: 180,
                flags: ptouch_core::DeviceFlags::NONE,
                supports_chain: true,
                supports_precut: true,
                status: PrinterStatus::from_bytes(&frame),
                tape_width_px: None,
                tape: None,
            };
            let Err(message) = connection(info) else {
                panic!("accepted {expected}")
            };
            assert!(
                message.contains(expected) && message.contains("Refresh"),
                "{message}"
            );
        }
        assert!(poll("bad address").is_err());
        let failure = print("bad address", &[], None, Default::default()).unwrap_err();
        assert!(!failure.needs_check && failure.message.contains("Refresh"));
    }
}
