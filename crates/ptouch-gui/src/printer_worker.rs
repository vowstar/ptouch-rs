// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Background worker for non-blocking USB, Wi-Fi and Bluetooth printer operations.

#[cfg(target_os = "macos")]
use std::io::Write;
#[cfg(target_os = "macos")]
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use log::{error, info};
use ptouch_core::device::DeviceFlags;
use ptouch_core::protocol::JobOptions;
use ptouch_core::transport::PtouchDevice;
use ptouch_core::{PrintOutcome, PtouchError};

use crate::state::{PrinterCommand, PrinterEvent, PrinterResponse, PrinterTarget};

#[cfg(target_os = "linux")]
mod linux;

mod network;

const POLL_INTERVAL: Duration = Duration::from_secs(3);
#[cfg(target_os = "macos")]
const HELPER_ARG: &str = "--ptouch-bluetooth-helper";

pub fn printer_worker(
    cmd_rx: mpsc::Receiver<PrinterCommand>,
    resp_tx: mpsc::Sender<PrinterEvent>,
    ctx: egui::Context,
) {
    info!("Printer worker started");
    let mut current_target = PrinterTarget::Usb;
    // An interrupted job can still be printing. Resume status requests only
    // after an explicit user operation, not the background polling timer.
    let mut poll_enabled = true;
    let mut needs_check = false;
    discover_usb(&resp_tx, &ctx);
    #[cfg(any(target_os = "linux", target_os = "macos", test))]
    discover_bluetooth(&resp_tx, &ctx);

    loop {
        match cmd_rx.recv_timeout(POLL_INTERVAL) {
            #[cfg(any(target_os = "linux", target_os = "macos", test))]
            Ok(PrinterCommand::DiscoverBluetooth) => discover_bluetooth(&resp_tx, &ctx),
            #[cfg(target_os = "linux")]
            Ok(PrinterCommand::DiscoverNetwork) => {
                let _ = resp_tx.send(PrinterEvent {
                    target: None,
                    response: PrinterResponse::NetworkDevices(network::discover()),
                });
                ctx.request_repaint();
            }
            Ok(PrinterCommand::PausePolling) => poll_enabled = false,
            Ok(PrinterCommand::Poll(target)) => {
                if target.is_usb() {
                    discover_usb(&resp_tx, &ctx);
                }
                current_target = target;
                poll_enabled = true;
                needs_check = false;
                do_poll(&current_target, &resp_tx, &ctx);
            }
            Ok(PrinterCommand::Print {
                raster_lines,
                options,
                network_job,
                preview_status,
                target,
                cancellation,
            }) => {
                current_target = target;
                if needs_check {
                    send_needs_check(&current_target, &resp_tx, &ctx);
                    continue;
                }
                (poll_enabled, needs_check) = do_print(
                    &current_target,
                    (&resp_tx, &ctx),
                    &raster_lines,
                    options,
                    network_job,
                    preview_status.as_ref(),
                    &cancellation,
                );
            }
            Ok(PrinterCommand::PrintBatch {
                raster_rows,
                options,
                preview_status,
                target,
                cancellation,
            }) => {
                current_target = target;
                if needs_check {
                    send_needs_check(&current_target, &resp_tx, &ctx);
                    continue;
                }
                (poll_enabled, needs_check) = do_print_batch(
                    &current_target,
                    (&resp_tx, &ctx),
                    &raster_rows,
                    options,
                    preview_status.as_ref(),
                    &cancellation,
                );
            }
            Ok(PrinterCommand::FeedAndCut {
                media_width,
                target,
                cancellation,
            }) => {
                current_target = target;
                if needs_check {
                    send_needs_check(&current_target, &resp_tx, &ctx);
                    continue;
                }
                (poll_enabled, needs_check) =
                    do_feed_and_cut(&current_target, &resp_tx, &ctx, cancellation, media_width);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if poll_enabled && current_target.is_usb() {
                    do_poll(&current_target, &resp_tx, &ctx);
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn discover_usb(tx: &mpsc::Sender<PrinterEvent>, ctx: &egui::Context) {
    let report = ptouch_core::diagnostics::doctor(false);
    let devices: Vec<_> = report
        .devices
        .into_iter()
        .filter(|device| device.model.is_some())
        .map(|device| PrinterTarget::UsbAt(device.location))
        .collect();
    #[cfg(windows)]
    let devices = {
        let mut devices = devices;
        for error in report.errors {
            error!("USB discovery: {error}");
        }
        devices.extend(
            report
                .usbprint_devices
                .into_iter()
                .map(|p| PrinterTarget::UsbPrint {
                    instance_id: p.instance_id,
                    model: p.model,
                    verified: p.verified,
                }),
        );
        devices
    };
    let _ = tx.send(PrinterEvent {
        target: None,
        response: PrinterResponse::UsbDevices(devices),
    });
    ctx.request_repaint();
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn discover_bluetooth(resp_tx: &mpsc::Sender<PrinterEvent>, ctx: &egui::Context) {
    #[cfg(target_os = "linux")]
    let devices = linux::paired_printers();
    #[cfg(target_os = "macos")]
    let devices = run_query_helper(&["list"]).map(|output| parse_bluetooth_devices(&output));
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let devices = Err("Bluetooth requires Linux or macOS.".to_string());
    let response = match devices {
        Ok(devices) => PrinterResponse::BluetoothDevices(devices),
        Err(message) => {
            error!("Bluetooth discovery failed: {message}");
            PrinterResponse::BluetoothDiscoveryError(message)
        }
    };
    let _ = resp_tx.send(PrinterEvent {
        target: None,
        response,
    });
    ctx.request_repaint();
}

fn do_poll(target: &PrinterTarget, tx: &mpsc::Sender<PrinterEvent>, ctx: &egui::Context) {
    let response = match target {
        PrinterTarget::Network(address) => network::poll(address),
        PrinterTarget::Usb | PrinterTarget::UsbAt(_) => poll_usb(target),
        #[cfg(windows)]
        PrinterTarget::UsbPrint { .. } => poll_usb(target),
        #[cfg(any(target_os = "linux", target_os = "macos", test))]
        PrinterTarget::Bluetooth { address, .. } => poll_bluetooth(address),
    }
    .unwrap_or_else(|message| {
        error!("Poll failed: {message}");
        PrinterResponse::ConnectionError(message)
    });
    let _ = tx.send(PrinterEvent {
        target: Some(target.clone()),
        response,
    });
    ctx.request_repaint();
}

fn open_usb(target: &PrinterTarget) -> ptouch_core::Result<PtouchDevice> {
    #[cfg(windows)]
    if let PrinterTarget::UsbPrint { instance_id, .. } = target {
        return PtouchDevice::open_usbprint(instance_id);
    }
    target
        .usb_location()
        .map_or_else(PtouchDevice::open_first, PtouchDevice::open_at)
}

fn poll_usb(target: &PrinterTarget) -> Result<PrinterResponse, String> {
    let mut dev = open_usb(target).map_err(|e| e.to_string())?;
    let max_px = dev.max_px();
    let dpi = dev.device_info().dpi;
    let quality_modes = dev.flags().contains(DeviceFlags::LEGACY_HIRES)
        || dev.flags().contains(DeviceFlags::HOST_CUT_MODE);
    let model_name = dev.device_info().name.to_string();
    if dev.flags().contains(DeviceFlags::E550W_RASTER) {
        let info = dev.device_info().clone();
        let observation = dev.probe_status().map(|status| status.cloned());
        let _ = dev.close();
        return usb_observation(info, observation);
    }
    let status = dev.query_status().map_err(|e| e.to_string())?;
    let media_width = status.media_width;
    let media_type = status.media_type_name().to_string();
    let tape_width_px = dev.tape_width_px().unwrap_or(max_px);
    let response = PrinterResponse::Connected {
        model_name,
        media_width,
        media_type,
        max_px,
        dpi,
        quality_modes,
        tape_width_px,
        preview_status: None,
    };
    let _ = dev.close();
    Ok(response)
}

fn usb_observation(
    info: ptouch_core::DeviceInfo,
    observation: ptouch_core::Result<Option<ptouch_core::PrinterStatus>>,
) -> Result<PrinterResponse, String> {
    let (status, error) = match observation {
        Ok(status) => (status, None),
        Err(error @ PtouchError::StatusError(_)) => (None, Some(error.to_string())),
        Err(error) => return Err(error.to_string()),
    };
    Ok(PrinterResponse::UsbConnected {
        info,
        status,
        error,
    })
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn poll_bluetooth(address: &str) -> Result<PrinterResponse, String> {
    #[cfg(target_os = "linux")]
    {
        linux::poll(address)
    }
    #[cfg(target_os = "macos")]
    {
        let output = run_query_helper(&["status", address])?;
        parse_bluetooth_status(&output)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = address;
        Err("Bluetooth requires Linux or macOS.".to_string())
    }
}

#[cfg(any(target_os = "macos", test))]
fn parse_bluetooth_devices(output: &str) -> Vec<PrinterTarget> {
    output
        .lines()
        .filter_map(|line| {
            let (address, name) = line.split_once('\t')?;
            Some(PrinterTarget::Bluetooth {
                name: name.to_string(),
                address: address.to_string(),
            })
        })
        .collect()
}

#[cfg(any(target_os = "macos", test))]
fn parse_bluetooth_status(output: &str) -> Result<PrinterResponse, String> {
    let fields: Vec<_> = output.trim_end().split('\t').collect();
    if fields.len() != 6 {
        return Err("Bluetooth helper returned invalid status".to_string());
    }
    Ok(PrinterResponse::Connected {
        model_name: fields[0].to_string(),
        media_width: fields[1].parse().map_err(|_| "Invalid media width")?,
        media_type: fields[2].to_string(),
        max_px: fields[3].parse().map_err(|_| "Invalid raster width")?,
        dpi: fields[4].parse().map_err(|_| "Invalid resolution")?,
        quality_modes: false,
        tape_width_px: fields[5].parse().map_err(|_| "Invalid tape width")?,
        preview_status: None,
    })
}

struct PrintFailure {
    message: String,
    needs_check: bool,
    tape_changed: Option<Box<PrinterResponse>>,
}

impl PrintFailure {
    fn before_print(message: impl ToString) -> Self {
        Self {
            message: message.to_string(),
            needs_check: false,
            tape_changed: None,
        }
    }

    #[cfg(target_os = "linux")]
    fn tape_changed(message: impl ToString, refreshed: PrinterResponse) -> Self {
        Self {
            message: message.to_string(),
            needs_check: false,
            tape_changed: Some(Box::new(refreshed)),
        }
    }
}

fn job_response(
    result: Result<PrintOutcome, PrintFailure>,
    feed: bool,
) -> (PrinterResponse, bool, bool) {
    match result {
        Ok(PrintOutcome::Completed) => (
            if feed {
                PrinterResponse::FeedAndCutDone
            } else {
                PrinterResponse::PrintDone
            },
            true,
            false,
        ),
        Ok(PrintOutcome::SubmittedUnconfirmed) => {
            (PrinterResponse::SubmissionUnconfirmed, false, true)
        }
        Err(PrintFailure {
            tape_changed: Some(refreshed),
            ..
        }) => (*refreshed, true, false),
        Err(PrintFailure {
            message,
            needs_check: true,
            ..
        }) => (PrinterResponse::PrintNeedsCheck(message), false, true),
        Err(PrintFailure {
            message,
            needs_check: false,
            ..
        }) => (PrinterResponse::Error(message), false, false),
    }
}

fn send_needs_check(target: &PrinterTarget, tx: &mpsc::Sender<PrinterEvent>, ctx: &egui::Context) {
    let _ = tx.send(PrinterEvent {
        target: Some(target.clone()),
        response: PrinterResponse::PrintNeedsCheck(
            "Check that the printer has stopped before continuing.".into(),
        ),
    });
    ctx.request_repaint();
}

fn do_print(
    target: &PrinterTarget,
    response: (&mpsc::Sender<PrinterEvent>, &egui::Context),
    raster_lines: &[Vec<u8>],
    opts: JobOptions,
    network_job: ptouch_core::network::NetworkJob,
    preview_status: Option<&ptouch_core::PrinterStatus>,
    cancellation: &ptouch_core::CancellationToken,
) -> (bool, bool) {
    let (tx, ctx) = response;
    let result = match target {
        PrinterTarget::Network(address) => {
            network::print(address, raster_lines, preview_status, network_job)
        }
        PrinterTarget::Usb | PrinterTarget::UsbAt(_) => {
            print_usb(raster_lines, opts, target, cancellation.clone())
        }
        #[cfg(windows)]
        PrinterTarget::UsbPrint { .. } => {
            print_usb(raster_lines, opts, target, cancellation.clone())
        }
        #[cfg(target_os = "linux")]
        PrinterTarget::Bluetooth { address, .. } => {
            linux::print(address, raster_lines, preview_status, opts, cancellation)
        }
        #[cfg(target_os = "macos")]
        PrinterTarget::Bluetooth { address, .. } => print_bluetooth(address, raster_lines)
            .map(|()| PrintOutcome::Completed)
            .map_err(PrintFailure::before_print),
        #[cfg(all(test, not(any(target_os = "linux", target_os = "macos"))))]
        PrinterTarget::Bluetooth { .. } => Err(PrintFailure::before_print(
            "Bluetooth requires Linux or macOS.",
        )),
    };
    let (response, poll, check) = job_response(result, false);
    let network_sent = matches!(response, PrinterResponse::SubmissionUnconfirmed);
    let _ = tx.send(PrinterEvent {
        target: Some(target.clone()),
        response,
    });
    ctx.request_repaint();
    if network_sent && let PrinterTarget::Network(address) = target {
        // Never enter this path on an interrupted transfer. Only the
        // successful TCP write gets an automatic status refresh.
        let response =
            network::after_send(address).unwrap_or_else(PrinterResponse::ConnectionError);
        let _ = tx.send(PrinterEvent {
            target: Some(target.clone()),
            response,
        });
        ctx.request_repaint();
        return (false, false);
    }
    (poll, check)
}

fn do_print_batch(
    target: &PrinterTarget,
    response: (&mpsc::Sender<PrinterEvent>, &egui::Context),
    raster_rows: &[crate::state::PrintPage],
    opts: JobOptions,
    preview_status: Option<&ptouch_core::PrinterStatus>,
    cancellation: &ptouch_core::CancellationToken,
) -> (bool, bool) {
    let (tx, ctx) = response;
    let result = match target {
        #[cfg(target_os = "linux")]
        PrinterTarget::Bluetooth { address, .. } => {
            linux::print_batch(address, raster_rows, preview_status, opts, cancellation)
        }
        PrinterTarget::Network(address) => {
            let mut last = Ok(PrintOutcome::Completed);
            let total = raster_rows.len();
            for (idx, page) in raster_rows.iter().enumerate() {
                if cancellation.is_cancelled() {
                    last = Err(PrintFailure::before_print(format!(
                        "Stopped after {idx} submissions. Check the output."
                    )));
                    break;
                }
                let lines = page.lines();
                let is_last = idx + 1 == total;
                let net_job = ptouch_core::network::NetworkJob {
                    copies: 1,
                    half_cut: opts.cut_mode == ptouch_core::protocol::CutMode::HalfCutCoil,
                    chain: opts.chain_print
                        || (!is_last
                            && opts.cut_mode != ptouch_core::protocol::CutMode::FullCutEach),
                };
                match network::print(address, &lines, preview_status, net_job) {
                    Ok(out) => {
                        last = Ok(out);
                        if !is_last && let Err(e) = network::after_send(address) {
                            last = Err(PrintFailure {
                                message: format!(
                                    "Submitted {} of {total}. Check output before retrying. {e}",
                                    idx + 1
                                ),
                                needs_check: true,
                                tape_changed: None,
                            });
                            break;
                        }
                    }
                    Err(e) => {
                        last = Err(e);
                        break;
                    }
                }
            }
            last
        }
        other if other.is_usb() => {
            run_usb_job(target, cancellation.clone(), opts.media_width, |dev| {
                let total = raster_rows.len();
                let mut last_outcome = PrintOutcome::Completed;
                for (idx, lines) in raster_rows.iter().enumerate() {
                    let lines = lines.lines();
                    let is_last = idx + 1 == total;
                    let page_opts = JobOptions {
                        chain_print: opts.chain_print
                            || (!is_last
                                && opts.cut_mode != ptouch_core::protocol::CutMode::FullCutEach),
                        ..opts
                    };
                    last_outcome = dev.print_raster_job_outcome(&lines, page_opts)?;
                    if matches!(last_outcome, PrintOutcome::SubmittedUnconfirmed) {
                        break;
                    }
                }
                Ok(last_outcome)
            })
        }
        _ => Err(PrintFailure::before_print(
            "Multi-page Bluetooth batch printing is currently supported on Linux.",
        )),
    };
    let (response, poll, check) = job_response(result, false);
    let network_sent = matches!(response, PrinterResponse::SubmissionUnconfirmed);
    let _ = tx.send(PrinterEvent {
        target: Some(target.clone()),
        response,
    });
    ctx.request_repaint();
    if network_sent && let PrinterTarget::Network(address) = target {
        // Never enter this path on an interrupted transfer. Only the
        // successful TCP write gets an automatic status refresh.
        let response =
            network::after_send(address).unwrap_or_else(PrinterResponse::ConnectionError);
        let _ = tx.send(PrinterEvent {
            target: Some(target.clone()),
            response,
        });
        ctx.request_repaint();
        return (false, false);
    }
    (poll, check)
}

fn run_usb_job(
    target: &PrinterTarget,
    cancellation: ptouch_core::CancellationToken,
    media_width: u8,
    submit: impl FnOnce(&mut PtouchDevice) -> ptouch_core::Result<PrintOutcome>,
) -> Result<PrintOutcome, PrintFailure> {
    let mut dev = open_usb(target).map_err(PrintFailure::before_print)?;
    let e550w = dev.flags().contains(DeviceFlags::E550W_RASTER);
    dev.set_cancellation_token(cancellation);
    dev.prepare_print(Some(media_width))
        .map_err(PrintFailure::before_print)?;
    if e550w
        && dev
            .status()
            .is_some_and(|status| status.media_width != media_width)
    {
        return Err(PrintFailure::before_print(
            "Tape width changed. Refresh the printer before printing.",
        ));
    }
    let result = match submit(&mut dev) {
        Err(PtouchError::CompletionUnknown) if e550w => Ok(PrintOutcome::SubmittedUnconfirmed),
        result => result,
    }
    .map_err(|error| PrintFailure {
        message: error.to_string(),
        needs_check: e550w,
        tape_changed: None,
    });
    let _ = dev.close();
    result
}

fn print_usb(
    raster_lines: &[Vec<u8>],
    opts: JobOptions,
    target: &PrinterTarget,
    cancellation: ptouch_core::CancellationToken,
) -> Result<PrintOutcome, PrintFailure> {
    run_usb_job(target, cancellation, opts.media_width, |dev| {
        dev.print_raster_job_outcome(raster_lines, opts)
    })
}

#[cfg(target_os = "macos")]
fn print_bluetooth(address: &str, raster_lines: &[Vec<u8>]) -> Result<(), String> {
    let bytes: Vec<u8> = raster_lines.iter().flatten().copied().collect();
    run_helper(&["print", address], Some(&bytes)).map(|_| ())
}

fn do_feed_and_cut(
    target: &PrinterTarget,
    tx: &mpsc::Sender<PrinterEvent>,
    ctx: &egui::Context,
    cancellation: ptouch_core::CancellationToken,
    media_width: u8,
) -> (bool, bool) {
    let result = if !target.is_usb() {
        Err(PrintFailure::before_print(
            "Feed & Cut requires a USB connection.",
        ))
    } else {
        run_usb_job(target, cancellation, media_width, |dev| {
            dev.feed_and_cut().map(|()| PrintOutcome::Completed)
        })
    };
    let (response, poll, check) = job_response(result, true);
    let _ = tx.send(PrinterEvent {
        target: Some(target.clone()),
        response,
    });
    ctx.request_repaint();
    (poll, check)
}

#[cfg(target_os = "macos")]
fn run_query_helper(args: &[&str]) -> Result<String, String> {
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut command = Command::new(executable);
    command.arg(HELPER_ARG).args(args);
    crate::query_process::run(command, Duration::from_secs(30))
}

#[cfg(target_os = "macos")]
fn run_helper(args: &[&str], stdin: Option<&[u8]>) -> Result<String, String> {
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut child = Command::new(executable)
        .arg(HELPER_ARG)
        .args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Some(bytes) = stdin {
        child
            .stdin
            .take()
            .ok_or("Cannot open Bluetooth helper input")?
            .write_all(bytes)
            .map_err(|e| e.to_string())?;
    }
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if output.status.success() {
        String::from_utf8(output.stdout).map_err(|e| e.to_string())
    } else {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if message.is_empty() {
            "Bluetooth helper failed".to_string()
        } else {
            message
        })
    }
}

/// Run a Bluetooth operation before eframe claims the process's main thread.
#[cfg(target_os = "macos")]
pub fn run_bluetooth_helper_from_args() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) != Some(HELPER_ARG) {
        return None;
    }
    let result = run_native_helper(&args[2..]);
    match result {
        Ok(()) => Some(0),
        Err(message) => {
            eprintln!("{message}");
            Some(1)
        }
    }
}

#[cfg(target_os = "macos")]
fn run_native_helper(args: &[String]) -> Result<(), String> {
    use ptouch_core::BluetoothDevice;
    use std::io::Read;

    match args.first().map(String::as_str) {
        Some("list") => {
            for device in BluetoothDevice::paired_devices().map_err(|e| e.to_string())? {
                if device.name.to_ascii_uppercase().starts_with("PT-P300BT") {
                    println!(
                        "{}\t{}",
                        device.address,
                        device.name.replace(['\t', '\n'], " ")
                    );
                }
            }
            Ok(())
        }
        Some("status") => {
            let address = args.get(1).ok_or("Missing Bluetooth address")?;
            let mut device = BluetoothDevice::open(address).map_err(|e| e.to_string())?;
            device.init().map_err(|e| e.to_string())?;
            let status = device.status().ok_or("Printer returned no status")?;
            let tape_width_px = device.tape_width_px().ok_or("Unsupported tape width")?;
            println!(
                "{}\t{}\t{}\t{}\t{}\t{}",
                device.model_name(),
                status.media_width,
                status.media_type_name(),
                device.raster_width_px(),
                device.dpi(),
                tape_width_px
            );
            device.close().map_err(|e| e.to_string())
        }
        Some("print") => {
            let address = args.get(1).ok_or("Missing Bluetooth address")?;
            let mut bytes = Vec::new();
            std::io::stdin()
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            const LINE_BYTES: usize = 16;
            if bytes.is_empty() || bytes.len() % LINE_BYTES != 0 {
                return Err("Invalid PT-P300BT raster data".to_string());
            }
            let lines: Vec<Vec<u8>> = bytes.chunks_exact(LINE_BYTES).map(<[u8]>::to_vec).collect();
            let mut device = BluetoothDevice::open(address).map_err(|e| e.to_string())?;
            device.init().map_err(|e| e.to_string())?;
            device.print_raster(&lines).map_err(|e| e.to_string())?;
            device.close().map_err(|e| e.to_string())
        }
        _ => Err("Unknown Bluetooth helper operation".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usb_disconnect_and_status_error_are_different_connection_states() {
        let info = ptouch_core::device::find_device(0x04f9, 0x2060).unwrap();
        assert!(matches!(
            usb_observation(info.clone(), Ok(None)).unwrap(),
            PrinterResponse::UsbConnected {
                status: None,
                error: None,
                ..
            }
        ));
        assert!(matches!(
            usb_observation(
                info.clone(),
                Err(PtouchError::StatusError("Bad packet".into()))
            )
            .unwrap(),
            PrinterResponse::UsbConnected { error: Some(_), .. }
        ));
        for error in [
            PtouchError::DeviceNotFound,
            PtouchError::Timeout,
            PtouchError::UsbPrint("Device disconnected".into()),
        ] {
            assert!(usb_observation(info.clone(), Err(error)).is_err());
        }
    }

    #[test]
    fn unconfirmed_or_interrupted_jobs_never_restart_status_polling() {
        let (response, poll, check) = job_response(Ok(PrintOutcome::SubmittedUnconfirmed), false);
        assert!(matches!(response, PrinterResponse::SubmissionUnconfirmed));
        assert!(!poll && check);
        let (response, poll, check) = job_response(
            Err(PrintFailure {
                message: "Transfer cancelled".into(),
                needs_check: true,
                tape_changed: None,
            }),
            false,
        );
        assert!(matches!(response, PrinterResponse::PrintNeedsCheck(_)));
        assert!(!poll && check);
        let (response, poll, check) = job_response(Ok(PrintOutcome::Completed), true);
        assert!(matches!(response, PrinterResponse::FeedAndCutDone));
        assert!(poll && !check);
        let (response, poll, check) =
            job_response(Err(PrintFailure::before_print("Permission denied")), false);
        assert!(matches!(response, PrinterResponse::Error(_)));
        assert!(!poll && !check);
    }

    #[test]
    fn parses_bluetooth_device_list() {
        let devices = parse_bluetooth_devices("EC:79:49:61:CC:F8\tPT-P300BT6427\n");
        assert_eq!(
            devices,
            [PrinterTarget::Bluetooth {
                name: "PT-P300BT6427".to_string(),
                address: "EC:79:49:61:CC:F8".to_string(),
            }]
        );
    }

    #[test]
    fn parses_bluetooth_status_geometry() {
        let response = parse_bluetooth_status("PT-P300BT\t12\tLaminated tape\t128\t180\t64\n")
            .expect("valid status");
        assert!(matches!(
            response,
            PrinterResponse::Connected {
                media_width: 12,
                max_px: 128,
                dpi: 180,
                tape_width_px: 64,
                ..
            }
        ));
    }

    #[test]
    fn rejects_malformed_bluetooth_status() {
        assert!(parse_bluetooth_status("PT-P300BT\t12").is_err());
    }
}
