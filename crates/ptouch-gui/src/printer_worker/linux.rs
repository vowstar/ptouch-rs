// SPDX-License-Identifier: MIT

//! Linux Bluetooth operations run on the printer worker. Each operation owns its connection.

use super::{PrintFailure, PrinterResponse, PrinterTarget};
use ptouch_core::{
    BluetoothDevice, CancellationToken, PrintOutcome, PrinterInfo, PrinterStatus, PtouchError,
    protocol::JobOptions,
};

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
        quality_modes: info.flags.contains(ptouch_core::DeviceFlags::HOST_CUT_MODE)
            || info.flags.contains(ptouch_core::DeviceFlags::LEGACY_HIRES),
        tape_width_px,
        preview_status: Some(status),
    })
}

/// When a print preflight detects a swapped tape cartridge, reuse the fresh
/// status already fetched on this RFCOMM session so the GUI refreshes
/// immediately without needing a second BlueZ reconnect.
fn refreshed_tape_response(printer: &BluetoothDevice) -> Option<PrinterResponse> {
    let status = printer.status()?.clone();
    if status.status_type == 4
        || status.has_error()
        || status.status_type == 2
        || status.phase_type != 0
        || status.phase_number() != 0
        || status.media_width == 0
        || matches!(status.media_type, 0 | 0xff)
    {
        return None;
    }
    let tape_width_px = printer.tape_width_px()?;
    Some(PrinterResponse::TapeChanged {
        model_name: printer.model_name().into(),
        media_width: status.media_width,
        media_type: status.media_type_name().into(),
        max_px: printer.raster_width_px(),
        dpi: printer.dpi(),
        quality_modes: printer
            .flags()
            .contains(ptouch_core::DeviceFlags::HOST_CUT_MODE)
            || printer
                .flags()
                .contains(ptouch_core::DeviceFlags::LEGACY_HIRES),
        tape_width_px,
        preview_status: Some(status),
    })
}

pub(super) fn print(
    address: &str,
    lines: &[Vec<u8>],
    expected: Option<&PrinterStatus>,
    opts: JobOptions,
    cancellation: &CancellationToken,
) -> Result<PrintOutcome, PrintFailure> {
    let expected =
        expected.ok_or_else(|| PrintFailure::before_print("Refresh before printing."))?;
    log::info!(
        "BT print start: addr={}, lines={}, quality={:?}, cut={:?}, margin_dots={:?}",
        address,
        lines.len(),
        opts.quality,
        opts.cut_mode,
        opts.trailing_margin_dots
    );
    let mut printer = open(address).map_err(PrintFailure::before_print)?;
    printer.set_cancellation_token(cancellation.clone());
    printer.init().map_err(PrintFailure::before_print)?;
    let job_opts = JobOptions {
        chain_print: false,
        ..opts
    };
    let result = match printer.print_raster_job(lines, Some(expected), job_opts) {
        Ok(()) => Ok(PrintOutcome::Completed),
        Err(PtouchError::CompletionUnknown) => Ok(PrintOutcome::SubmittedUnconfirmed),
        Err(PtouchError::StatusError(msg)) if msg.contains("Printer or tape changed") => {
            if let Some(refreshed) = refreshed_tape_response(&printer) {
                Err(PrintFailure::tape_changed(msg, refreshed))
            } else {
                Err(PrintFailure {
                    message: msg,
                    needs_check: !printer.is_initialized(),
                    tape_changed: None,
                })
            }
        }
        Err(error) => Err(PrintFailure {
            message: error.to_string(),
            needs_check: !printer.is_initialized(),
            tape_changed: None,
        }),
    };
    match &result {
        Ok(outcome) => log::info!("BT print finished: {:?}", outcome),
        Err(failure) => log::warn!("BT print failed: {}", failure.message),
    }
    let _ = printer.close();
    result
}

/// Print multiple labels over one Bluetooth RFCOMM session, honoring the
/// user-chosen `CutMode` and `trailing_margin_dots` per Brother E560BT §6.4.
pub(super) fn print_batch(
    address: &str,
    rows: &[crate::state::PrintPage],
    expected: Option<&PrinterStatus>,
    opts: JobOptions,
    cancellation: &CancellationToken,
) -> Result<PrintOutcome, PrintFailure> {
    if rows.is_empty() {
        return Err(PrintFailure::before_print("Nothing to print."));
    }
    let expected =
        expected.ok_or_else(|| PrintFailure::before_print("Refresh before printing."))?;
    log::info!(
        "BT print_batch start: addr={}, pages={}, quality={:?}, cut={:?}, margin_dots={:?}",
        address,
        rows.len(),
        opts.quality,
        opts.cut_mode,
        opts.trailing_margin_dots
    );
    let mut printer = open(address).map_err(PrintFailure::before_print)?;
    printer.set_cancellation_token(cancellation.clone());
    printer.init().map_err(PrintFailure::before_print)?;
    let last = rows.len() - 1;
    let mut result: Result<(), PtouchError> = Ok(());
    for (idx, page) in rows.iter().enumerate() {
        let lines = page.lines();
        let row_opts = JobOptions {
            chain_print: idx < last,
            ..opts
        };
        log::info!(
            "BT print_batch page {}/{}: lines={}, chain={}",
            idx + 1,
            rows.len(),
            lines.len(),
            row_opts.chain_print
        );
        result = printer.print_raster_job(&lines, (idx == 0).then_some(expected), row_opts);
        if result.is_err() {
            break;
        }
    }
    let outcome = match result {
        Ok(()) => Ok(PrintOutcome::Completed),
        Err(PtouchError::CompletionUnknown) => Ok(PrintOutcome::SubmittedUnconfirmed),
        Err(PtouchError::StatusError(msg)) if msg.contains("Printer or tape changed") => {
            if let Some(refreshed) = refreshed_tape_response(&printer) {
                Err(PrintFailure::tape_changed(msg, refreshed))
            } else {
                Err(PrintFailure {
                    message: msg,
                    needs_check: !printer.is_initialized(),
                    tape_changed: None,
                })
            }
        }
        Err(error) => Err(PrintFailure {
            message: error.to_string(),
            needs_check: !printer.is_initialized(),
            tape_changed: None,
        }),
    };
    match &outcome {
        Ok(res) => log::info!("BT print_batch finished: {:?}", res),
        Err(failure) => log::warn!("BT print_batch failed: {}", failure.message),
    }
    let _ = printer.close();
    outcome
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
        let cancel = CancellationToken::default();
        let failure = print("bad address", &[], None, JobOptions::default(), &cancel).unwrap_err();
        assert!(!failure.needs_check && failure.message.contains("Refresh"));
    }
}
