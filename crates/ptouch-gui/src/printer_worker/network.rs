// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! PT-P900W jobs run on the existing printer worker. No continuous polling.

use super::{PrintFailure, PrinterResponse};
use ptouch_core::{PrintOutcome, PrinterStatus, PtouchError, network::NetworkPrinter};
use std::time::Duration;

fn probe(address: &str) -> Result<NetworkPrinter, String> {
    let ip = address
        .trim()
        .parse()
        .map_err(|_| "Enter the printer's IP address.")?;
    NetworkPrinter::probe(ip, Duration::from_secs(3)).map_err(|e| e.to_string())
}

fn check(address: &str) -> Result<NetworkPrinter, String> {
    let printer = probe(address)?;
    printer.check_ready().map_err(|e| e.to_string())?;
    Ok(printer)
}

pub(super) fn poll(address: &str) -> Result<PrinterResponse, String> {
    connected(&check(address)?)
}

// A PT-P900W can report a communication error on the first status read
// after a job (#91). Recheck this bit alone once, only after submission.
// A failed read, a persistent error or another fault needs user attention.
fn retry_status(status: &PrinterStatus, retried_communication: &mut bool) -> bool {
    if status.status_type == 4 {
        return false;
    }
    if status.has_error() {
        if status.error_info_1 == 0 && status.error_info_2 == 0x04 && !*retried_communication {
            *retried_communication = true;
            return true;
        }
        return false;
    }
    status.status_type != 2 && (status.phase_type == 1 || matches!(status.status_type, 1 | 6))
}

pub(super) fn after_send(address: &str) -> Result<PrinterResponse, String> {
    let mut retried_communication = false;
    let mut delays = [1, 2, 3, 4, 5].into_iter();
    std::thread::sleep(Duration::from_secs(1));
    loop {
        let printer = probe(address)?;
        let Err(error) = printer.check_ready() else {
            return connected(&printer);
        };
        let status = printer
            .info()
            .status
            .as_ref()
            .ok_or("Check the printer again.")?;
        if let Some(seconds) = delays.next()
            && retry_status(status, &mut retried_communication)
        {
            log::info!("Rechecking printer status after submission: {error}");
            std::thread::sleep(Duration::from_secs(seconds));
        } else {
            return Err(format!(
                "{error}\nCheck the output, then select “Check printer”."
            ));
        }
    }
}

fn connected(printer: &NetworkPrinter) -> Result<PrinterResponse, String> {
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
    job: ptouch_core::network::NetworkJob,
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
        .send_job(
            lines,
            job,
            Duration::from_secs((20 * u64::from(job.copies)).min(600)),
        )
        .map(|()| PrintOutcome::SubmittedUnconfirmed)
        .map_err(|error| PrintFailure {
            needs_check: matches!(error, PtouchError::NetworkTransferInterrupted),
            message: error.to_string(),
            tape_changed: None,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_job_retry_is_limited_to_busy_and_one_isolated_communication_error() {
        let mut status = PrinterStatus::from_bytes(&[0; 32]).unwrap();
        let mut retried = false;
        assert!(!retry_status(&status, &mut retried));
        status.phase_type = 1;
        assert!(retry_status(&status, &mut retried));
        status.status_type = 2;
        for (first, second) in [
            (0, 0),
            (1, 0),
            (4, 0),
            (0, 0x10),
            (0, 0x20),
            (1, 4),
            (0, 0x14),
        ] {
            status.error_info_1 = first;
            status.error_info_2 = second;
            assert!(!retry_status(&status, &mut retried));
        }
        status.error_info_1 = 0;
        status.error_info_2 = 4;
        assert!(retry_status(&status, &mut retried));
        assert!(!retry_status(&status, &mut retried));
        status.status_type = 4;
        assert!(!retry_status(&status, &mut false));
    }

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

/// Only offer resolved IPv4 addresses on the supported raw print service.
/// Choosing a result fills the field. It never authorizes a status or print job.
#[cfg(target_os = "linux")]
pub(super) fn discover() -> Result<Vec<std::net::Ipv4Addr>, String> {
    let mut command = std::process::Command::new("avahi-browse");
    command
        .args(["-krtp", "_pdl-datastream._tcp"])
        .env("LC_ALL", "C");
    let output = crate::query_process::run(command, Duration::from_secs(6)).map_err(|_| {
        "Avahi unavailable. Check avahi-browse and avahi-daemon or enter the IP address."
            .to_string()
    })?;
    let addresses = parse_services(&output);
    if addresses.is_empty() {
        return Err("No IPv4 printers found. Enter the printer IP address.".into());
    }
    Ok(addresses)
}

#[cfg(target_os = "linux")]
fn parse_services(output: &str) -> Vec<std::net::Ipv4Addr> {
    use std::net::Ipv4Addr;
    let mut addresses = std::collections::BTreeSet::new();
    for line in output.lines() {
        // Avahi escapes service names. Ignore names and TXT records entirely.
        let fields: Vec<_> = line.splitn(10, ';').collect();
        if let [
            "=",
            _,
            "IPv4",
            _,
            "_pdl-datastream._tcp",
            "local",
            _,
            address,
            "9100",
            ..,
        ] = fields.as_slice()
            && let Ok(ip) = address.parse::<Ipv4Addr>()
            && !ip.is_unspecified()
            && !ip.is_multicast()
            && !ip.is_broadcast()
        {
            addresses.insert(ip);
        }
    }
    addresses.into_iter().collect()
}

#[cfg(target_os = "linux")]
#[test]
fn discovery_only_offers_distinct_resolved_raw_printers() {
    let record = r"=;eth0;IPv4;Brother\032label;_pdl-datastream._tcp;local;printer.local;192.0.2.10;9100;txt";
    let mut entries = vec![record.to_owned(), record.replace("eth0", "wlan0")];
    for (field, value) in [
        ("=;", "+;"),
        ("9100", "631"),
        ("IPv4", "IPv6"),
        ("192.0.2.10", "bad"),
        ("192.0.2.10", "224.0.0.2"),
        ("_pdl-datastream", "_http"),
    ] {
        let invalid = record.replace(field, value);
        assert!(parse_services(&invalid).is_empty());
        entries.push(invalid);
    }
    assert_eq!(
        parse_services(&entries.join("\n")),
        vec![std::net::Ipv4Addr::new(192, 0, 2, 10)]
    );
}
