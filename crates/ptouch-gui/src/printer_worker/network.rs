// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! PT-P900W jobs run on the existing printer worker. No discovery or timer polls.

use super::{PrintFailure, PrinterResponse};
use ptouch_core::{PrintOutcome, PrinterStatus, PtouchError, network::NetworkPrinter};
use std::time::Duration;

fn check(address: &str) -> Result<NetworkPrinter, String> {
    let ip = address
        .trim()
        .parse()
        .map_err(|_| "Enter the printer's IP address.")?;
    let printer = NetworkPrinter::probe(ip, Duration::from_secs(3)).map_err(|e| e.to_string())?;
    printer.check_ready().map_err(|e| e.to_string())?;
    Ok(printer)
}

pub(super) fn poll(address: &str) -> Result<PrinterResponse, String> {
    let printer = check(address)?;
    let info = printer.info();
    let status = info.status.as_ref().ok_or("Check the printer again.")?;
    Ok(PrinterResponse::Connected {
        model_name: info.model_name.into(),
        media_width: status.media_width,
        media_type: status.media_type_name().into(),
        max_px: info.raster_width_px,
        dpi: info.dpi,
        quality_modes: false,
        tape_width_px: info.tape_width_px.ok_or("Check the installed tape.")?,
        preview_status: Some(status.clone()),
    })
}

fn same_cassette(a: &PrinterStatus, b: &PrinterStatus) -> bool {
    a.media_width == b.media_width
        && a.media_type == b.media_type
        && a.tape_color == b.tape_color
        && a.text_color == b.text_color
}

pub(super) fn print(
    address: &str,
    lines: &[Vec<u8>],
    expected: Option<&PrinterStatus>,
) -> Result<PrintOutcome, PrintFailure> {
    let expected =
        expected.ok_or_else(|| PrintFailure::before_print("Select Check printer first."))?;
    let printer = check(address).map_err(PrintFailure::before_print)?;
    if !printer
        .info()
        .status
        .as_ref()
        .is_some_and(|current| same_cassette(current, expected))
    {
        return Err(PrintFailure::before_print(
            "Tape changed. Select Check printer and review the preview. No label sent.",
        ));
    }
    printer
        .send_label(lines, Duration::from_secs(20))
        .map(|()| PrintOutcome::SubmittedUnconfirmed)
        .map_err(|error| PrintFailure {
            needs_check: matches!(error, PtouchError::NetworkTransferInterrupted),
            message: error.to_string(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_after_network_preview_require_review() {
        let mut bytes = [0; 32];
        bytes[10..12].copy_from_slice(&[12, 1]);
        let preview = PrinterStatus::from_bytes(&bytes).unwrap();
        assert!(same_cassette(&preview, &preview));
        for index in [10, 11, 24, 25] {
            let mut changed = bytes;
            changed[index] += 1;
            assert!(!same_cassette(
                &preview,
                &PrinterStatus::from_bytes(&changed).unwrap()
            ));
        }
    }
}
