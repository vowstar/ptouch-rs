// SPDX-License-Identifier: MIT

use super::*;
use crate::{BluetoothDevice, PrintQuality, session::PrinterSession};
use std::{collections::HashMap, io::Write, os::unix::net::UnixStream, thread};
use zbus::{
    names::OwnedInterfaceName,
    zvariant::{OwnedObjectPath, OwnedValue, Str},
};

const PRINTER: &str = "AA:BB:CC:DD:EE:01";
const OTHER_PRINTER: &str = "AA:BB:CC:DD:EE:02";
const PRIMARY: &str = "10:00:00:00:00:01";
const SECONDARY: &str = "10:00:00:00:00:02";

fn object(
    objects: &mut ManagedObjects,
    path: &str,
    interface: &str,
    properties: &[(&str, OwnedValue)],
) {
    objects
        .entry(OwnedObjectPath::try_from(path).unwrap())
        .or_default()
        .insert(
            OwnedInterfaceName::try_from(interface).unwrap(),
            properties
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect::<HashMap<_, _>>(),
        );
}

fn device(objects: &mut ManagedObjects, adapter: &str, address: &str, name: &str, paired: bool) {
    let path = format!("{adapter}/dev_{}", address.replace(':', "_"));
    object(
        objects,
        &path,
        "org.bluez.Device1",
        &[
            ("Name", Str::from(name).into()),
            ("Alias", Str::from("Desk").into()),
            ("Address", Str::from(address).into()),
            ("Adapter", ObjectPath::try_from(adapter).unwrap().into()),
            ("Paired", paired.into()),
        ],
    );
}

#[test]
fn discovery_follows_the_pairing_across_adapters() {
    let a = "/org/bluez/hci0";
    let b = "/org/bluez/hci1";
    let mut objects = ManagedObjects::new();
    object(
        &mut objects,
        a,
        "org.bluez.Adapter1",
        &[("Address", Str::from(PRIMARY).into())],
    );
    object(
        &mut objects,
        b,
        "org.bluez.Adapter1",
        &[("Address", Str::from(SECONDARY).into())],
    );
    device(&mut objects, a, OTHER_PRINTER, "PT-P710BT2222", true);
    device(&mut objects, b, PRINTER, "PT-P710BT1111", true);
    device(&mut objects, a, PRINTER, "PT-P710BT1111", false);
    device(&mut objects, b, "AA:BB:CC:DD:EE:03", "PT-P300BT", true);
    device(
        &mut objects,
        "/org/bluez/hci9",
        "AA:BB:CC:DD:EE:04",
        "PT-P710BT",
        true,
    );

    let printers = pairings(&objects);
    assert_eq!(
        printers
            .iter()
            .filter(|p| p.link().is_ok())
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>(),
        ["PT-P710BT1111", "PT-P710BT2222"]
    );
    assert_eq!(
        select(&printers, &PRINTER.to_lowercase())
            .unwrap()
            .0
            .adapter,
        SECONDARY
    );
    assert_eq!(select(&printers, OTHER_PRINTER).unwrap().0.adapter, PRIMARY);
    assert!(select(&printers, "AA:BB:CC:DD:EE:03").is_err());

    device(&mut objects, a, PRINTER, "Older cached name", true);
    let printers = pairings(&objects);
    assert!(
        matches!(select(&printers, PRINTER), Err(PtouchError::Bluetooth(s)) if s.contains("multiple adapters"))
    );
}

#[test]
fn rfcomm_addresses_use_kernel_byte_order_and_channel() {
    for invalid in [
        "",
        "aa:bb",
        "AA:BB:CC:DD:EE:FG",
        "+1:22:33:44:55:66",
        "00:11:22:33:44:55:66",
    ] {
        assert!(matches!(
            BluetoothDevice::open(invalid),
            Err(PtouchError::Bluetooth(_))
        ));
    }
    let addr = rfcomm_address(address_bytes("01:23:45:67:89:aB").unwrap(), P710BT_CHANNEL);
    assert_eq!(addr.len(), 10);
    // SAFETY: The address owns aligned storage initialized by `rfcomm_address` as a `SockAddrRc`.
    let rc = unsafe { &*addr.as_ptr().cast::<SockAddrRc>() };
    assert_eq!(i32::from(rc.family), libc::AF_BLUETOOTH);
    assert_eq!(rc.address, [0xab, 0x89, 0x67, 0x45, 0x23, 0x01]);
    assert_eq!(rc.channel, 1);
}

#[test]
fn only_a_busy_open_retries_within_the_original_deadline() {
    let mut attempts = Vec::new();
    connect_when_available(Duration::from_secs(2), |budget| {
        attempts.push(budget);
        if attempts.len() == 1 {
            Err(io::Error::from_raw_os_error(libc::EBUSY))
        } else {
            Ok(())
        }
    })
    .unwrap();
    assert_eq!(attempts.len(), 2);
    assert!(attempts[1] < attempts[0]);
    assert!(matches!(
        connect_when_available::<()>(Duration::from_millis(5), |_| Err(
            io::Error::from_raw_os_error(libc::EBUSY)
        )),
        Err(PtouchError::Timeout)
    ));
    let mut refused = 0;
    assert!(matches!(
        connect_when_available::<()>(Duration::from_secs(1), |_| {
            refused += 1;
            Err(io::Error::from_raw_os_error(libc::ECONNREFUSED))
        }),
        Err(PtouchError::Bluetooth(_))
    ));
    assert_eq!(refused, 1);
}

fn pair() -> (NativeTransport, UnixStream) {
    let (a, b) = UnixStream::pair().unwrap();
    b.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    (
        NativeTransport {
            socket: Arc::new(std::os::fd::OwnedFd::from(a).into()),
            profile_bus: None,
        },
        b,
    )
}

#[test]
fn partial_socket_write_obeys_the_deadline_and_preserves_the_prefix() {
    let (transport, mut peer) = pair();
    transport.socket.set_send_buffer_size(4096).unwrap();
    let bytes: Vec<u8> = (0..=255).cycle().take(512 * 1024).collect();
    assert!(matches!(
        transport.send(&bytes, Duration::from_millis(50)),
        Err(PtouchError::Timeout)
    ));
    transport.close().unwrap();
    let mut received = Vec::new();
    peer.read_to_end(&mut received).unwrap();
    assert!(!received.is_empty() && received.len() < bytes.len());
    assert_eq!(received, &bytes[..received.len()]);
}

#[test]
fn socket_transfers_deliver_all_bytes_and_report_timeout_and_eof() {
    let (transport, mut peer) = pair();
    assert!(matches!(
        transport.receive(&mut [0], Duration::from_nanos(1)),
        Err(PtouchError::Timeout)
    ));
    assert!(matches!(
        transport.receive(&mut [0], Duration::from_millis(10)),
        Err(PtouchError::Timeout)
    ));
    transport.socket.set_send_buffer_size(4096).unwrap();
    let bytes: Vec<u8> = (0..=255).cycle().take(128 * 1024).collect();
    thread::scope(|scope| {
        scope.spawn(|| {
            let mut received = vec![0; bytes.len()];
            peer.read_exact(&mut received).unwrap();
            assert_eq!(received, bytes);
            peer.write_all(b"ok").unwrap();
        });
        transport.send(&bytes, Duration::from_secs(2)).unwrap();
    });
    let mut reply = [0; 2];
    assert_eq!(
        transport
            .receive(&mut reply, Duration::from_secs(1))
            .unwrap(),
        2
    );
    assert_eq!(&reply, b"ok");
    drop(peer);
    assert!(matches!(
        transport.receive(&mut reply, Duration::from_secs(1)),
        Err(PtouchError::Bluetooth(_))
    ));
    assert!(matches!(
        transport.send(b"data", Duration::from_secs(1)),
        Err(PtouchError::Bluetooth(_))
    ));
}

fn status() -> [u8; 32] {
    let mut frame = [0; 32];
    frame[..6].copy_from_slice(&[0x80, 0x20, 0x42, 0x30, 0x76, 0x30]);
    frame[10..12].copy_from_slice(&[24, 1]);
    frame[24..26].copy_from_slice(&[1, 8]);
    frame
}

fn expect(peer: &mut UnixStream, expected: &[u8]) {
    let mut data = vec![0; expected.len()];
    peer.read_exact(&mut data).unwrap();
    assert_eq!(data, expected);
}

fn reply_to_status(peer: &mut UnixStream, reply: &[u8; 32]) {
    expect(peer, &[0x1b, 0x69, 0x53]);
    peer.write_all(&reply[..7]).unwrap();
    peer.write_all(&reply[7..]).unwrap();
}

fn init(peer: &mut UnixStream) {
    expect(peer, &crate::protocol::cmd_init());
    reply_to_status(peer, &status());
    expect(peer, &[0x1b, 0x69, 0x21, 0]);
}

fn printer(transport: NativeTransport) -> BluetoothDevice {
    BluetoothDevice {
        session: PrinterSession::new(transport, ModelProfile::p710bt_bluetooth()),
        initialized_tape: None,
    }
}

#[test]
fn public_api_waits_for_ready_and_never_replays_after_disconnect() {
    for disconnect in [false, true] {
        let (transport, mut peer) = pair();
        let script = thread::spawn(move || {
            init(&mut peer);
            reply_to_status(&mut peer, &status());
            expect(&mut peer, b"\x1bia\x01\x1bi!\x00");
            expect(
                &mut peer,
                &[0x1b, 0x69, 0x7a, 0x84, 0, 24, 0, 69, 0, 0, 0, 0, 0],
            );
            expect(&mut peer, b"\x1biM\x00\x1biK\x08\x1bid\x0e\x00M\x02");
            expect(&mut peer, &[0x5a; 69]);
            expect(&mut peer, &[0x1a]);
            let mut done = status();
            done[18] = 1;
            peer.write_all(&done).unwrap();
            if !disconnect {
                let mut ready = status();
                ready[18] = 6;
                peer.write_all(&ready[..1]).unwrap();
                peer.write_all(&ready[1..]).unwrap();
            }
        });
        let mut printer = printer(transport);
        assert_eq!(printer.model_name(), "PT-P710BT");
        assert_eq!(printer.dpi(), 180);
        assert_eq!(printer.raster_width_px(), 128);
        assert!(printer.supports_chain() && printer.supports_precut());
        let lines = vec![vec![0; 16]; 69];
        assert!(matches!(
            printer.print_raster(&lines),
            Err(PtouchError::NotInitialized)
        ));
        printer.set_job_timeout(Duration::from_secs(2)).unwrap();
        printer.init().unwrap();
        assert_eq!(printer.tape_width_px(), Some(128));
        let result = printer.print_raster(&lines);
        if disconnect {
            assert!(matches!(result, Err(PtouchError::CompletionUnknown)));
            assert!(!printer.is_initialized());
            assert!(matches!(
                printer.print_raster(&lines),
                Err(PtouchError::NotInitialized)
            ));
        } else {
            result.unwrap();
            assert!(printer.status().unwrap().is_waiting_to_receive());
        }
        printer.close().unwrap();
        script.join().unwrap();
    }
}

#[test]
fn preflight_rejects_a_wrong_model_busy_printer_unknown_tape_or_invalid_raster() {
    for (field, value, line_bytes) in [
        (4, 0x72, 16),
        (19, 1, 16),
        (21, 1, 16),
        (10, 19, 16),
        (10, 24, 15),
        (18, 2, 16),
        (18, 4, 16),
        (9, 0x20, 16),
    ] {
        let (transport, mut peer) = pair();
        let script = thread::spawn(move || {
            init(&mut peer);
            let mut reply = status();
            reply[field] = value;
            reply_to_status(&mut peer, &reply);
            // Closing after a rejected status must leave the print queue empty.
            assert_eq!(peer.read(&mut [0; 1]).unwrap(), 0);
        });
        let mut printer = printer(transport);
        printer.init().unwrap();
        let result = printer.print_raster_with_options(
            &[vec![0; line_bytes]],
            true,
            true,
            false,
            false,
            PrintQuality::Standard,
        );
        assert!(matches!(
            result,
            Err(PtouchError::StatusError(_)
                | PtouchError::UnknownTapeWidth(_)
                | PtouchError::SendFailed(_))
        ));
        printer.close().unwrap();
        script.join().unwrap();
    }
}

fn d610bt_status(kind: u8) -> [u8; 32] {
    let mut packet = status();
    packet[4] = 0x7c;
    packet[18] = kind;
    packet
}

fn d610bt(transport: NativeTransport) -> BluetoothDevice {
    BluetoothDevice {
        session: PrinterSession::new(transport, ModelProfile::d610bt_bluetooth()),
        initialized_tape: None,
    }
}

#[test]
fn public_info_and_probe_send_only_status_requests() {
    for model in [0x76, 0x7c] {
        let (transport, mut peer) = pair();
        let mut printer = if model == 0x76 {
            printer(transport)
        } else {
            d610bt(transport)
        };
        let mut reply = status();
        reply[4] = model;
        reply[9] = 0x20;
        let script = thread::spawn(move || {
            reply_to_status(&mut peer, &reply);
            reply_to_status(&mut peer, &reply);
            assert_eq!(peer.read(&mut [0]).unwrap(), 0);
        });
        let info = printer.query_info().unwrap();
        assert_eq!(info.flags, printer.flags());
        assert_eq!(info.status.as_ref(), printer.probe_status().unwrap());
        assert_eq!(info.status.unwrap().to_bytes(), reply);
        assert!(!printer.is_initialized());
        printer.close().unwrap();
        script.join().unwrap();
    }
}

fn d610bt_init(peer: &mut UnixStream) {
    expect(peer, &crate::protocol::cmd_init());
    reply_to_status(peer, &d610bt_status(0));
    expect(peer, b"\x1bi!\x00");
}

#[test]
fn preview_rejects_model_and_cassette_changes_at_the_final_status_request() {
    for model in [0x76, 0x7c] {
        for (field, value) in [(4, 0x72), (10, 12), (11, 0), (11, 3), (24, 0x0b), (25, 2)] {
            let (transport, mut peer) = pair();
            let mut device = if model == 0x76 {
                printer(transport)
            } else {
                d610bt(transport)
            };
            let mut original = status();
            original[4] = model;
            let mut preview = original;
            let mut last = original;
            if field == 4 {
                preview[field] = value;
            } else {
                last[field] = value;
            }
            let script = thread::spawn(move || {
                expect(&mut peer, &crate::protocol::cmd_init());
                reply_to_status(&mut peer, &original);
                expect(&mut peer, b"\x1bi!\x00");
                reply_to_status(&mut peer, &last);
                assert_eq!(peer.read(&mut [0]).unwrap(), 0);
            });
            device.init().unwrap();
            let expected = crate::PrinterStatus::from_bytes(&preview).unwrap();
            assert!(matches!(
                device.print_raster_for_tape(&[vec![0; 16]], &expected),
                Err(PtouchError::StatusError(message)) if message.contains("Refresh")
            ));
            assert!(device.is_initialized());
            device.close().unwrap();
            script.join().unwrap();
        }
    }
}

#[test]
fn preview_uses_one_standard_page_and_the_models_completion_signal() {
    for (mm, p710bt_dots, d610bt_dots) in [
        (4, 24, 24), // 3.5 mm tape
        (6, 32, 32),
        (9, 50, 52),
        (12, 70, 76),
        (18, 112, 120),
        (24, 128, 128),
    ] {
        check_preview_page(0x76, mm, p710bt_dots);
        check_preview_page(0x7c, mm, d610bt_dots);
    }
}

fn check_preview_page(model: u8, width: u8, dots: u16) {
    use crate::protocol::{JobOptions, build_print_job};
    let (transport, mut peer) = pair();
    let mut device = if model == 0x76 {
        printer(transport)
    } else {
        d610bt(transport)
    };
    let mut frame = status();
    frame[4] = model;
    frame[10] = width;
    let mut line = vec![0; 16];
    line[8] = 0xa5;
    let lines = vec![line; 40];
    let page = build_print_job(
        &lines,
        device.flags(),
        &JobOptions {
            media_width: width,
            ..Default::default()
        },
    )
    .concat();
    assert_eq!(page.last(), Some(&0x1a));
    let script = thread::spawn(move || {
        reply_to_status(&mut peer, &frame);
        expect(&mut peer, &crate::protocol::cmd_init());
        reply_to_status(&mut peer, &frame);
        expect(&mut peer, b"\x1bi!\x00");
        reply_to_status(&mut peer, &frame);
        expect(&mut peer, &page);
        frame[18] = if model == 0x76 { 6 } else { 1 };
        peer.write_all(&frame).unwrap();
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    });
    let info = device.query_info().unwrap();
    assert_eq!(info.tape_width_px, Some(dots));
    let expected = info.status.unwrap();
    device.init().unwrap();
    device.print_raster_for_tape(&lines, &expected).unwrap();
    device.close().unwrap();
    script.join().unwrap();
}

#[test]
fn d610bt_sends_usb_page_bytes_and_waits_for_each_completion() {
    let (transport, mut peer) = pair();
    let marked = [0xa5; 16];
    let finishing = [(true, true), (true, false), (false, true), (false, false)];
    let script = thread::spawn(move || {
        d610bt_init(&mut peer);
        for (chain, precut) in finishing {
            reply_to_status(&mut peer, &d610bt_status(0));
            expect(
                &mut peer,
                b"\x1bia\x01\x1biz\x00\x00\x18\x00\x02\x00\x00\x00\x02\x00",
            );
            expect(&mut peer, b"\x1bid\x01\x00M\x00");
            if precut {
                expect(&mut peer, b"\x1biM\x40");
            }
            if chain {
                expect(&mut peer, b"\x1biK\x00\x00");
            }
            expect(&mut peer, b"ZG\x10\x00");
            expect(&mut peer, &marked);
            expect(&mut peer, &[0x1a]);
            let done = d610bt_status(1);
            peer.write_all(&d610bt_status(6)).unwrap();
            peer.write_all(&done[..3]).unwrap();
            peer.write_all(&done[3..]).unwrap();
        }
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    });
    let mut printer = d610bt(transport);
    assert_eq!(
        (
            printer.model_name(),
            printer.raster_width_px(),
            printer.dpi()
        ),
        ("PT-D610BT", 128, 180)
    );
    assert!(printer.supports_chain() && printer.supports_precut());
    printer.init().unwrap();
    for (chain, precut) in finishing {
        printer
            .print_raster_with_options(
                &[vec![0; 16], marked.to_vec()],
                chain,
                precut,
                false,
                false,
                PrintQuality::Standard,
            )
            .unwrap();
        assert_eq!(printer.status().unwrap().status_type, 1);
    }
    printer.close().unwrap();
    script.join().unwrap();
}

#[test]
fn d610bt_lost_or_wrong_completion_stops_later_pages() {
    for wrong_model in [false, true] {
        let (transport, mut peer) = pair();
        let script = thread::spawn(move || {
            d610bt_init(&mut peer);
            reply_to_status(&mut peer, &d610bt_status(0));
            expect(&mut peer, b"\x1bia\x01\x1biz\x00\x00\x18\x00\x01\x00\x00\x00\x02\x00\x1bid\x01\x00M\x00\x1biK\x00\x00Z\x1a");
            if wrong_model {
                let mut other = d610bt_status(1);
                other[4] = 0x76;
                peer.write_all(&other).unwrap();
            } else {
                peer.shutdown(std::net::Shutdown::Write).unwrap();
            }
            assert_eq!(peer.read(&mut [0]).unwrap(), 0);
        });
        let mut printer = d610bt(transport);
        printer.init().unwrap();
        let lines = [vec![0; 16]];
        let error = printer
            .print_raster_with_options(&lines, true, false, false, false, PrintQuality::Standard)
            .unwrap_err();
        if wrong_model {
            assert!(matches!(error, PtouchError::StatusError(_)));
        } else {
            assert!(matches!(error, PtouchError::CompletionUnknown));
        }
        assert!(!printer.is_initialized());
        assert!(matches!(
            printer.print_raster(&lines),
            Err(PtouchError::NotInitialized)
        ));
        printer.close().unwrap();
        script.join().unwrap();
    }
}
