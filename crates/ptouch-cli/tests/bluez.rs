// SPDX-License-Identifier: MIT
#![cfg(target_os = "linux")]

use ptouch_core::{device, protocol};
use ptouch_render::{
    document::{self, LabelDocument},
    raster,
    text::{TextAlign, TextRenderer},
};
use std::{
    collections::{BTreeMap, HashMap},
    io::{Read, Write},
    os::fd::AsFd,
    process::{Child, Command, Output, Stdio},
};
use zbus::{
    blocking::{Connection, Proxy, connection::Builder},
    zvariant::{Fd, ObjectPath, OwnedValue},
};

#[path = "../../../tests/support/bluez.rs"]
mod bluez;
use bluez::{ADDRESS, Bluez, DEVICE, PROFILE, expect, init, reply, status};

const LAYOUT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../examples/patch-panel.ptl"
);

impl Bluez {
    fn cli(&self, args: &[&str]) -> Child {
        Command::new(env!("CARGO_BIN_EXE_ptouch"))
            .args(args)
            .env("DBUS_SYSTEM_BUS_ADDRESS", &self.address)
            .env("RUST_LOG", "warn")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }

    fn profile(&self, bus: Connection) -> Proxy<'static> {
        let (owner, path) = self.registration.lock().unwrap().clone().unwrap();
        Proxy::new_owned(bus, owner, path, PROFILE).unwrap()
    }
}

fn result(child: Child, success: bool) -> (String, String) {
    let Output {
        status,
        stdout,
        stderr,
    } = child.wait_with_output().unwrap();
    let stderr = String::from_utf8(stderr).unwrap();
    assert_eq!(status.success(), success, "{stderr}");
    (String::from_utf8(stdout).unwrap(), stderr)
}

#[test]
fn info_displays_faults_and_reserves_protocol_details_for_debug() {
    let bluez = Bluez::start();
    for (kind, description) in [
        (0, "Reply to status request"),
        (2, "Error occurred"),
        (4, "Power off"),
    ] {
        for debug in [false, true] {
            let mut args = vec!["info", "--bluetooth", ADDRESS];
            if debug {
                args.push("--debug");
            }
            let child = bluez.cli(&args);
            let mut peer = bluez.peer();
            expect(&mut peer, b"\x1biS");
            let mut frame = status(0x7c, kind);
            frame[9] = if kind == 2 { 0x10 } else { 0 };
            frame[15] = 0xc0;
            frame[20..23].copy_from_slice(&[1, 0x14, 0xee]);
            frame[24..26].copy_from_slice(&[0x0b, 8]);
            peer.write_all(&[status(0x7c, 5), frame].concat()).unwrap();
            let (out, log) = result(child, true);
            assert!(out.contains(description), "{out}");
            assert_eq!(out.contains("Errors:         Cover open"), kind == 2);
            for label in [
                "Tape width:     76 px",
                "Raster width:   128 px",
                "Tape size:      12 mm",
                "Margin:         2.0 mm",
                "Unknown tape color",
            ] {
                assert!(out.contains(label), "{out}");
            }
            for detail in [
                "0x7c",
                "tape 0x0b",
                "Unknown phase (0x00, 0x0114)",
                "Unknown notification (0xee)",
                "Mode:           0xc0",
                "AUTO_STATUS_NOTIFICATION",
            ] {
                assert_eq!(out.contains(detail), debug, "{out}");
            }
            assert!(!out.contains("mirror bit"));
            assert_eq!(log.contains(&format!("{frame:02x?}")), debug);
            assert_eq!(peer.read(&mut [0]).unwrap(), 0);
        }
    }
}

#[test]
fn cli_discovers_serial_ports_and_checks_status_identity() {
    let bluez = Bluez::start();
    let (list, _) = result(bluez.cli(&["bluetooth-list"]), true);
    assert_eq!(
        list.lines().skip(1).collect::<Vec<_>>(),
        [
            format!("  {ADDRESS}  PT-D610BT1234"),
            "  AA:BB:CC:DD:EE:03  PT-P710BT5678".into()
        ]
    );
    let (_, error) = result(
        bluez.cli(&["info", "--bluetooth", "AA:BB:CC:DD:EE:02"]),
        false,
    );
    assert!(
        error.contains("does not advertise the Serial Port Profile"),
        "{error}"
    );

    for (model, success) in [(0x7c, true), (0xfe, false), (0x76, false), (0x72, false)] {
        let child = bluez.cli(&["info", "--bluetooth", ADDRESS, "--debug"]);
        let mut peer = bluez.peer();
        reply(&mut peer, model);
        let (out, log) = result(child, success);
        assert!(log.contains(&format!("{:02x?}", status(model, 0))), "{log}");
        if success {
            assert!(out.contains("PT-D610BT") && out.contains("0x7c"));
            assert!(out.contains("76 px") && out.contains("128 px"));
        } else {
            assert!(log.contains("Unexpected status identity"), "{log}");
        }
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    }

    let child = bluez.cli(&["print", "--bluetooth", ADDRESS, "--copies", "2", "Label"]);
    let mut peer = bluez.peer();
    init(&mut peer);
    reply(&mut peer, 0x76);
    let (_, error) = result(child, false);
    assert!(error.contains("Unexpected status identity"), "{error}");
    assert_eq!(peer.read(&mut [0]).unwrap(), 0);
}

fn usb_page(port: &str, options: protocol::JobOptions) -> Vec<u8> {
    let printer = device::find_device(device::BROTHER_VENDOR_ID, 0x20e1).unwrap();
    let mut layout =
        LabelDocument::from_toml_str(&std::fs::read_to_string(LAYOUT).unwrap()).unwrap();
    layout.apply_values(&BTreeMap::from([
        ("port1".into(), port.into()),
        ("port2".into(), "2".into()),
        ("port3".into(), "3".into()),
    ]));
    let bitmap = document::render_document(&layout, 76, printer.dpi, &mut TextRenderer::new())
        .unwrap()
        .bitmap
        .unwrap();
    let lines = raster::bitmap_to_raster_lines(&bitmap, printer.max_px);
    protocol::build_print_job(&lines, printer.flags, &options).concat()
}

#[test]
fn d610bt_layout_prints_once_with_a_final_cut() {
    let options = protocol::JobOptions {
        media_width: 12,
        ..Default::default()
    };
    let page = usb_page("A", options);
    assert_eq!(page.last(), Some(&0x1a));
    let bluez = Bluez::start();
    let child = bluez.cli(&[
        "print",
        "--bluetooth",
        ADDRESS,
        "--layout",
        LAYOUT,
        "--set",
        "port1=A",
        "--set",
        "port2=2",
        "--set",
        "port3=3",
        "--job-timeout",
        "3",
    ]);
    let mut peer = bluez.peer();
    init(&mut peer);
    reply(&mut peer, 0x7c);
    expect(&mut peer, &page);
    peer.write_all(&status(0x7c, 1)).unwrap();
    let (out, _) = result(child, true);
    assert!(out.contains("Printed 1 copy"));
    assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    assert!(bluez.peers.try_recv().is_err());
}

#[test]
fn cli_stops_before_sending_a_page_when_the_tape_changes() {
    let bluez = Bluez::start();
    let first = usb_page(
        "A",
        protocol::JobOptions {
            media_width: 12,
            chain_print: true,
            ..Default::default()
        },
    );
    for (field, value, after_first) in [
        (10, 6, false),
        (11, 0, false),
        (10, 6, true),
        (11, 3, true),
        (24, 1, true),
        (25, 8, true),
    ] {
        let child = bluez.cli(&[
            "print",
            "--bluetooth",
            ADDRESS,
            "--layout",
            LAYOUT,
            "--set",
            "port1=A",
            "--set",
            "port2=2",
            "--set",
            "port3=3",
            "--copies",
            "2",
            "--job-timeout",
            "2",
        ]);
        let mut peer = bluez.peer();
        init(&mut peer);
        if after_first {
            reply(&mut peer, 0x7c);
            expect(&mut peer, &first);
            peer.write_all(&status(0x7c, 1)).unwrap();
        }
        expect(&mut peer, b"\x1biS");
        let mut changed = status(0x7c, 0);
        changed[field] = value;
        peer.write_all(&changed).unwrap();
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
        let (out, error) = result(child, false);
        assert!(error.contains("Printer or tape changed"), "{error}");
        assert!(!out.contains("Printed"));
        assert!(bluez.peers.try_recv().is_err());
    }
}

#[test]
fn padded_label_with_no_completion_times_out_without_replay() {
    let bluez = Bluez::start();
    let child = bluez.cli(&[
        "print",
        "--bluetooth",
        ADDRESS,
        "--size",
        "24",
        "--pad",
        "14",
        "--job-timeout",
        "1",
        "BT OK",
    ]);
    let mut peer = bluez.peer();
    init(&mut peer);
    reply(&mut peer, 0x7c);
    let mut received = Vec::new();
    peer.read_to_end(&mut received).unwrap();
    let (out, error) = result(child, false);
    assert!(error.contains("completion is unconfirmed"), "{error}");
    assert!(!out.contains("Printed"));
    assert!(bluez.peers.try_recv().is_err());

    let printer = device::find_device(device::BROTHER_VENDOR_ID, 0x20e1).unwrap();
    let bitmap = TextRenderer::new()
        .render_text(&["BT OK"], 76, "DejaVuSans", Some(24.0), 0, TextAlign::Left)
        .unwrap();
    let mut lines = raster::bitmap_to_raster_lines(&bitmap, printer.max_px);
    lines.extend(vec![vec![0; 16]; 14]);
    let options = protocol::JobOptions {
        media_width: 12,
        ..Default::default()
    };
    let page = protocol::build_print_job(&lines, printer.flags, &options).concat();
    assert_eq!(received, page);
}

#[test]
fn cli_prints_d610bt_csv_copies_and_stops_on_lost_confirmation() {
    let bluez = Bluez::start();
    let chained = protocol::JobOptions {
        media_width: 12,
        chain_print: true,
        precut: true,
        ..Default::default()
    };
    let first = usb_page("A", chained);
    let second = usb_page("B", chained);
    let last = usb_page(
        "B",
        protocol::JobOptions {
            chain_print: false,
            ..chained
        },
    );
    assert_ne!(first, second);
    assert_ne!(second, last);
    for (chain, disconnect) in [(false, false), (true, false), (false, true)] {
        let mut args = vec![
            "print",
            "--bluetooth",
            ADDRESS,
            "--layout",
            LAYOUT,
            "--csv",
            "-",
            "--copies",
            "2",
            "--precut",
            "--job-timeout",
            "3",
        ];
        if chain {
            args.push("--chain");
        }
        let mut child = bluez.cli(&args);
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"port1,port2,port3\nA,2,3\nB,2,3\n")
            .unwrap();
        let mut peer = bluez.peer();
        init(&mut peer);
        let final_page = if chain { &second } else { &last };
        for page in [&first, &first, &second, final_page] {
            reply(&mut peer, 0x7c);
            expect(&mut peer, page);
            peer.write_all(&status(0x7c, 6)).unwrap();
            if disconnect {
                peer.shutdown(std::net::Shutdown::Write).unwrap();
                break;
            }
            peer.write_all(&status(0x7c, 1)).unwrap();
        }
        let (out, error) = result(child, !disconnect);
        if disconnect {
            assert!(error.contains("completion is unconfirmed"), "{error}");
        } else {
            assert!(out.contains("Processed 2 row(s)"), "{out}");
        }
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
        assert!(bluez.peers.try_recv().is_err());
    }
}

#[test]
fn only_bluez_can_handoff_or_disconnect_the_selected_device() {
    let bluez = Bluez::start();
    for revoke in ["RequestDisconnection", "Release"] {
        let child = bluez.cli(&["info", "--bluetooth", ADDRESS]);
        let mut peer = bluez.peer();
        expect(&mut peer, b"\x1biS");
        let profile = bluez.profile(bluez.bus.clone());
        let other = bluez.profile(
            Builder::address(bluez.address.as_str())
                .unwrap()
                .build()
                .unwrap(),
        );
        let device = ObjectPath::try_from(DEVICE).unwrap();
        let wrong = ObjectPath::try_from("/org/bluez/hci0/dev_AA_BB_CC_DD_EE_01").unwrap();
        assert!(other.call::<_, _, ()>("Release", &()).is_err());
        assert!(
            profile
                .call::<_, _, ()>("RequestDisconnection", &wrong)
                .is_err()
        );
        for path in [&wrong, &device] {
            assert!(
                profile
                    .call::<_, _, ()>(
                        "NewConnection",
                        &(
                            path,
                            Fd::from(peer.as_fd()),
                            HashMap::<String, OwnedValue>::new()
                        )
                    )
                    .is_err()
            );
        }
        if revoke == "Release" {
            profile.call_noreply(revoke, &()).unwrap();
        } else {
            profile.call::<_, _, ()>(revoke, &device).unwrap();
        }
        let (_, error) = result(child, false);
        assert!(error.contains("disconnected"), "{error}");
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    }
}
