// SPDX-License-Identifier: MIT

//! Run the editor and printer worker on a private bus so other tests keep their environment.

use super::*;
use crate::panels::toolbar::{ToolbarAction, apply_layout, execute_action};
use crate::state::PrinterTarget;
use ptouch_core::{device, protocol};
use ptouch_render::{document::LabelDocument, raster};
use std::{
    io::{Read, Write},
    process::Command,
    time::{Duration, Instant},
};

#[path = "../../../tests/support/bluez.rs"]
mod bluez;
use bluez::{ADDRESS, Bluez, expect, init, reply, status};

fn text_label() -> LabelDocument {
    let mut state = AppState::default();
    state.add_text();
    state.document()
}

fn wait_for_worker(app: &mut PtouchApp) {
    let started = Instant::now();
    while app.state.connecting || app.state.operation_in_progress || app.state.bluetooth_discovering
    {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "worker did not respond"
        );
        std::thread::sleep(Duration::from_millis(5));
        app.drain_printer_responses();
    }
}

#[test]
fn bluetooth_preview_keeps_the_printers_geometry_through_layout_edits_and_history() {
    for (name, model, mm, dots) in [
        ("PT-P710BT", 0x76, 24, 128),
        ("PT-P710BT", 0x76, 12, 70),
        ("PT-D610BT", 0x7c, 12, 76),
    ] {
        let target = PrinterTarget::Bluetooth {
            name: name.into(),
            address: ADDRESS.into(),
        };
        let (commands, rx) = mpsc::channel();
        let (events, resp_rx) = mpsc::channel();
        let mut editor = PtouchApp {
            state: AppState {
                printer_target: target.clone(),
                printer_cmd_tx: Some(commands),
                ..Default::default()
            },
            renderer: TextRenderer::new(),
            resp_rx,
            smoke_frames: None,
        };
        let mut frame = status(model, 0);
        frame[10] = mm;
        let expected = ptouch_core::PrinterStatus::from_bytes(&frame);
        events
            .send(PrinterEvent {
                target: Some(target.clone()),
                response: PrinterResponse::Connected {
                    model_name: name.into(),
                    media_width: mm,
                    media_type: "Laminated tape".into(),
                    max_px: 128,
                    dpi: 180,
                    quality_modes: false,
                    tape_width_px: dots,
                    preview_status: expected.clone(),
                },
            })
            .unwrap();
        editor.drain_printer_responses();
        let state = &mut editor.state;
        let mut layout = text_label();
        layout.tape_width_mm = 9;
        layout.dpi = 360;
        apply_layout(state, layout).unwrap();
        let mut previous = state.document();
        previous.tape_width_mm = 18;
        previous.flip_h = !previous.flip_h;
        state.history.observe(previous, None, false, false, 0.);
        state
            .history
            .observe(state.document(), None, false, false, 1.);
        for redo in [false, true] {
            state.history_step(redo);
            assert_eq!(
                (state.tape_width_mm, state.tape_width_px),
                (mm, u32::from(dots))
            );
            assert_eq!((state.target_dpi(), state.document().dpi), (180, 360));
        }
        editor.update_preview(&egui::Context::default());
        let bitmap = editor.state.preview_bitmap.as_ref().unwrap();
        assert_eq!(bitmap.height(), u32::from(dots));
        let expected_lines = raster::bitmap_to_raster_lines(bitmap, 128);
        assert!(expected_lines.iter().flatten().any(|&byte| byte != 0));
        execute_action(&mut editor.state, ToolbarAction::Feed);
        execute_action(&mut editor.state, ToolbarAction::Print);
        let crate::state::PrinterCommand::Print {
            raster_lines,
            options,
            preview_status,
            target: selected,
            ..
        } = rx.try_recv().unwrap()
        else {
            panic!("expected a print command")
        };
        assert_eq!(selected, target);
        assert_eq!(preview_status, expected);
        assert_eq!(options.media_width, mm);
        assert!(!options.chain_print && !options.precut);
        assert_eq!(options.quality, ptouch_core::PrintQuality::Standard);
        assert_eq!(raster_lines, expected_lines);
        assert!(raster_lines.iter().all(|line| line.len() == 16));
        assert!(rx.try_recv().is_err());

        events
            .send(PrinterEvent {
                target: Some(target),
                response: PrinterResponse::PrintDone,
            })
            .unwrap();
        editor.drain_printer_responses();
        drop(rx);
        execute_action(&mut editor.state, ToolbarAction::Print);
        assert!(!editor.state.is_printer_busy());
        assert!(!editor.state.printer_ready_for_output());
        assert!(editor.state.cancellation.is_none());
        assert!(editor.state.status_message.contains("Restart"));
    }
}

#[test]
#[ignore = "subprocess of the private BlueZ test"]
fn gui_on_private_bus() {
    let expected_bus = std::env::var("PTOUCH_TEST_BUS").unwrap();
    assert_eq!(
        std::env::var("DBUS_SYSTEM_BUS_ADDRESS").unwrap(),
        expected_bus
    );
    let ctx = egui::Context::default();
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let (resp_tx, resp_rx) = mpsc::channel();
    let mut editor = PtouchApp {
        state: AppState {
            printer_cmd_tx: Some(cmd_tx),
            ..Default::default()
        },
        renderer: TextRenderer::new(),
        resp_rx,
        smoke_frames: None,
    };
    let worker_ctx = ctx.clone();
    let worker =
        std::thread::spawn(move || printer_worker::printer_worker(cmd_rx, resp_tx, worker_ctx));
    editor.state.request_bluetooth_discovery();
    wait_for_worker(&mut editor);
    assert_eq!(editor.state.bluetooth_targets.len(), 2);
    assert_eq!(
        editor.state.bluetooth_targets[0].label(),
        format!("PT-D610BT1234 ({ADDRESS})")
    );
    assert_eq!(
        editor.state.bluetooth_targets[1].label(),
        "PT-P710BT5678 (AA:BB:CC:DD:EE:03)"
    );
    assert_eq!(editor.state.printer_target, PrinterTarget::Usb);
    editor.state.printer_target = editor.state.bluetooth_targets[0].clone();
    editor.state.request_printer_status();
    wait_for_worker(&mut editor);
    assert_eq!(editor.state.tape_width_px, 76);
    assert_eq!(editor.state.printer_max_px, 128);
    apply_layout(&mut editor.state, text_label()).unwrap();
    editor.update_preview(&ctx);

    for outcome in [
        "changed tape",
        "completed",
        "lost confirmation",
        "printer fault",
    ] {
        assert!(editor.state.printer_ready_for_output());
        execute_action(&mut editor.state, ToolbarAction::Print);
        assert!(editor.state.operation_in_progress);
        execute_action(&mut editor.state, ToolbarAction::Print);
        wait_for_worker(&mut editor);
        match outcome {
            "changed tape" => {
                assert!(!editor.state.printer_needs_check);
                assert!(editor.state.status_message.contains("Refresh"));
            }
            "completed" => {
                assert_eq!(editor.state.status_message, "Print complete");
                continue;
            }
            _ => {
                assert!(editor.state.printer_needs_check);
                assert_eq!(
                    editor.state.printer_status.as_deref(),
                    Some(if outcome == "printer fault" {
                        "Check printer"
                    } else {
                        "Completion unconfirmed"
                    })
                );
                editor.state.request_printer_status();
                assert!(!editor.state.connecting);
            }
        }
        assert!(!editor.state.printer_ready_for_output());
        editor.state.printer_needs_check = false;
        editor.state.request_printer_status();
        wait_for_worker(&mut editor);
    }
    assert!(!editor.state.printer_ready_for_output());
    assert!(editor.state.preview_status.is_none());
    assert!(
        editor
            .state
            .printer_status
            .as_deref()
            .unwrap()
            .contains("BlueZ")
    );
    editor.state.request_bluetooth_discovery();
    wait_for_worker(&mut editor);
    assert!(
        editor
            .state
            .bluetooth_discovery_error
            .as_deref()
            .unwrap()
            .contains("BlueZ")
    );
    assert_eq!(
        editor.state.printer_target,
        editor.state.bluetooth_targets[0]
    );
    assert!(editor.state.preview_bitmap.is_some());
    drop(editor);
    worker.join().unwrap();
}

#[test]
fn bluetooth_worker_prints_the_preview_once_and_requires_recovery_after_failure() {
    let doc = text_label();
    let bitmap = ptouch_render::document::render_document(&doc, 76, 180, &mut TextRenderer::new())
        .unwrap()
        .bitmap
        .unwrap();
    let lines = raster::bitmap_to_raster_lines(&bitmap, 128);
    let printer = device::find_device(device::BROTHER_VENDOR_ID, 0x20e1).unwrap();
    let options = protocol::JobOptions {
        media_width: 12,
        ..Default::default()
    };
    let page = protocol::build_print_job(&lines, printer.flags, &options).concat();
    let bus = Bluez::start();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "app::bluetooth_tests::gui_on_private_bus",
            "--nocapture",
        ])
        .env("DBUS_SYSTEM_BUS_ADDRESS", &bus.address)
        .env("PTOUCH_TEST_BUS", &bus.address)
        .spawn()
        .unwrap();

    let refresh = || {
        let mut peer = bus.peer();
        reply(&mut peer, 0x7c);
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    };
    refresh();
    let mut peer = bus.peer();
    init(&mut peer);
    expect(&mut peer, b"\x1biS");
    let mut changed = status(0x7c, 0);
    changed[10] = 24;
    peer.write_all(&changed).unwrap();
    assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    refresh();
    for kind in [Some(1), None, Some(2)] {
        let mut peer = bus.peer();
        init(&mut peer);
        reply(&mut peer, 0x7c);
        expect(&mut peer, &page);
        if kind == Some(2) {
            // The open serial port can still report a fault after BlueZ leaves the bus.
            assert!(bus.bus.release_name("org.bluez").unwrap());
        }
        if let Some(kind) = kind {
            peer.write_all(&status(0x7c, kind)).unwrap();
        } else {
            peer.shutdown(std::net::Shutdown::Write).unwrap();
        }
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
        if kind.is_none() {
            refresh();
        }
    }
    assert!(child.wait().unwrap().success());
    assert!(bus.peers.try_recv().is_err());
    assert!(bus.registration.lock().unwrap().is_some());
}

#[test]
fn e560bt_high_res_preserves_size_and_tracks_tape_changes() {
    let target = PrinterTarget::Bluetooth {
        name: "PT-E560BT".into(),
        address: ADDRESS.into(),
    };
    let (commands, rx) = mpsc::channel();
    let (events, resp_rx) = mpsc::channel();
    let mut app = PtouchApp {
        state: AppState {
            printer_target: target.clone(),
            printer_cmd_tx: Some(commands),
            ..Default::default()
        },
        renderer: TextRenderer::new(),
        resp_rx,
        smoke_frames: None,
    };
    let refresh = |media| {
        let mut frame = status(0x7f, 0);
        frame[10] = 12;
        frame[11] = media;
        events
            .send(PrinterEvent {
                target: Some(target.clone()),
                response: PrinterResponse::Connected {
                    model_name: "PT-E560BT".into(),
                    media_width: 12,
                    media_type: "Tape".into(),
                    max_px: 128,
                    dpi: 180,
                    quality_modes: true,
                    tape_width_px: 76,
                    preview_status: ptouch_core::PrinterStatus::from_bytes(&frame),
                },
            })
            .unwrap();
    };
    refresh(1);
    app.drain_printer_responses();
    apply_layout(&mut app.state, text_label()).unwrap();
    let ctx = egui::Context::default();
    app.update_preview(&ctx);
    let standard = app.state.preview_bitmap.clone().unwrap();
    let doc = app.state.document();
    assert!(app.state.laminated_tape());
    app.state.print_quality = protocol::PrintQuality::HighRes;
    app.update_preview(&ctx);
    let fine = app.state.high_res_raster.as_ref().unwrap();
    assert_eq!(fine.height(), standard.height());
    assert!(fine.width().abs_diff(2 * standard.width()) <= 1);
    assert_eq!(app.state.preview_bitmap.as_ref().unwrap(), &standard);
    assert_eq!(app.state.document(), doc);
    let lines = raster::bitmap_to_raster_lines(fine, 128);
    assert!(
        lines
            .as_chunks::<2>()
            .0
            .iter()
            .any(|pair| pair[0] != pair[1]),
        "fine detail must not be duplicated 180 dpi columns"
    );
    app.state.output_range.enabled = true;
    app.state.output_range.start_mm = 1.0;
    app.state.output_range.end_mm = 6.0;
    app.state.calibration_enabled = true;
    app.state.calibration.offset_mm = 1.0;
    execute_action(&mut app.state, ToolbarAction::Print);
    let crate::state::PrinterCommand::Print {
        raster_lines,
        options,
        preview_status,
        ..
    } = rx.try_recv().unwrap()
    else {
        panic!()
    };
    assert_eq!(options.quality, protocol::PrintQuality::HighRes);
    assert_eq!(preview_status.unwrap().model_code, 0x7f);
    assert_eq!(raster_lines.len(), 85);
    assert_eq!(&raster_lines[14..], &lines[14..85]);
    assert!(raster_lines[..14].iter().flatten().all(|&b| b == 0));
    assert!(raster_lines.iter().all(|line| line.len() == 16));
    events
        .send(PrinterEvent {
            target: Some(target.clone()),
            response: PrinterResponse::PrintDone,
        })
        .unwrap();
    refresh(3);
    app.drain_printer_responses();
    assert_eq!(app.state.print_quality, protocol::PrintQuality::Standard);
    assert!(!app.state.laminated_tape());
    assert!(app.state.needs_rerender);
    app.update_preview(&ctx);
    assert!(app.state.high_res_raster.is_none());
}
