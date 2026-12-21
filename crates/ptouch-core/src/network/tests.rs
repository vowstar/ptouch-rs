// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

use super::*;
use std::io::{ErrorKind, Read};
use std::net::{TcpListener, UdpSocket};

const TIMEOUT: Duration = Duration::from_secs(3);

fn status() -> [u8; 32] {
    let mut data = [0; 32];
    data[..6].copy_from_slice(b"\x80\x20B0o0");
    data[10..12].copy_from_slice(&[12, 1]);
    data
}

// One SNMPv2c GetResponse on an ephemeral port. The expected request uses
// the BER encoding of Brother's published OID, independent of the client.
fn probe(listener: &TcpListener, data: &[u8]) -> Result<NetworkPrinter> {
    let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
    udp.set_read_timeout(Some(TIMEOUT)).unwrap();
    let address = udp.local_addr().unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::scope(|s| {
        s.spawn(|| {
            let mut buf = [0;256];
            let (n, peer) = udp.recv_from(&mut buf).unwrap();
            let request = b"\x30\x2c\x02\x01\x01\x04\x06public\xa0\x1f\x02\x01\x01\x02\x01\x00\x02\x01\x00\x30\x14\x30\x12\x06\x0e\x2b\x06\x01\x04\x01\x93\x03\x03\x03\x09\x01\x06\x01\x00\x05\x00";
            assert_eq!(&buf[..n], request);
            let mut reply = request.to_vec();
            reply[13] = 0xa2;
            reply[n-2] = 4;
            for i in [1,14,25,27,n-1] {
                reply[i] += data.len() as u8;
            }
            reply.extend_from_slice(data);
            udp.send_to(&reply, peer).unwrap();
        });
        NetworkPrinter::query(address, port, TIMEOUT)
    })
}

fn listener() -> TcpListener {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    listener
}

fn read_job(listener: &TcpListener) -> Vec<u8> {
    let start = Instant::now();
    let mut stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(e) if e.kind() == ErrorKind::WouldBlock && start.elapsed() < TIMEOUT => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => panic!("expected one print connection: {e}"),
        }
    };
    stream.set_nonblocking(false).unwrap();
    stream.set_read_timeout(Some(TIMEOUT)).unwrap();
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).unwrap();
    bytes
}

#[test]
fn status_only_then_one_complete_print_job() {
    let listener = listener();
    let printer = probe(&listener, &status()).unwrap();
    assert_eq!(printer.info().tape_width_px, Some(150));
    assert_eq!(printer.info().tape.unwrap().margin_mm, 0.71);
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    let mut lines = vec![vec![0; 70]; 2];
    lines[0][34] = 0x80;
    printer.send_label(&lines, TIMEOUT).unwrap();
    let bytes = read_job(&listener);
    let mut expected = vec![0; 200];
    expected.extend_from_slice(b"\x1b@\x1bia\x01\x1biz\x0e\x00\x0c\x00\x39\x00\x00\x00\x02\x00");
    expected.extend_from_slice(b"\x1biM\x40\x1biA\x01\x1biK\x08\x1bid\x0e\x00M\x02G\x47\x00\x45");
    let mut line = [0; 70];
    line[35] = 0x80;
    expected.extend_from_slice(&line);
    expected.extend_from_slice(&[b'Z'; 56]);
    expected.push(0x1a);
    assert_eq!(bytes, expected);
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[test]
fn malformed_status_and_other_models_never_open_the_print_port() {
    let listener = listener();
    for (idx, value) in [(0, 0), (1, 31), (2, b'A'), (3, b'1'), (4, b'p'), (4, 0x69)] {
        let mut bad = status();
        bad[idx] = value;
        assert!(probe(&listener, &bad).is_err());
    }
    assert!(probe(&listener, &status()[..31]).is_err());
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[test]
fn faults_busy_and_unsupported_tapes_remain_visible_but_block_printing() {
    let listener = listener();
    for (idx, value) in [
        (8, 4),
        (9, 16),
        (10, 0),
        (10, 21),
        (11, 4),
        (11, 0x11),
        (18, 2),
        (19, 1),
        (21, 1),
    ] {
        let mut bad = status();
        bad[idx] = value;
        let printer = probe(&listener, &bad).unwrap();
        assert_eq!(printer.info().status.as_ref().unwrap().to_bytes(), bad);
        assert!(printer.send_label(&[vec![0; 70]], TIMEOUT).is_err());
    }
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[test]
fn tze_print_areas_match_the_pin_table_for_all_widths() {
    for (width, pixels, left, right) in [
        (4, 48, 248, 264),
        (6, 64, 240, 256),
        (9, 106, 219, 235),
        (12, 150, 197, 213),
        (18, 234, 155, 171),
        (24, 320, 112, 128),
        (36, 454, 45, 61),
    ] {
        assert_eq!(tze_tape(width).unwrap().pixels, pixels);
        let mut centered = vec![0; 70];
        let pad = (560 - usize::from(pixels)) / 2;
        for pin in pad..560 - pad {
            centered[69 - pin / 8] |= 1 << (pin % 8);
        }
        let job = encode_page(&[centered], width, NetworkJob::default()).unwrap();
        let data = &job[job.len() - 57 - 70..job.len() - 57];
        for pin in 0..560 {
            assert_eq!(
                data[69 - pin / 8] & (1 << (pin % 8)) != 0,
                (left..560 - right).contains(&pin),
                "width {width}, pin {pin}"
            );
        }
    }
}

#[test]
fn network_length_and_line_width_are_bounded() {
    assert!(encode_page(&[], 12, NetworkJob::default()).is_err());
    assert!(encode_page(&[vec![0; 16]], 12, NetworkJob::default()).is_err());
    let lines = vec![vec![0; 70]; 14174];
    assert!(encode_page(&lines, 12, NetworkJob::default()).is_err());
    let job = encode_page(&lines[..14173], 12, NetworkJob::default()).unwrap();
    assert_eq!(&job[11..15], &14173u32.to_le_bytes());
    assert_eq!(job.last(), Some(&0x1a));
}

#[test]
fn p900w_reports_overheating_and_missing_tape() {
    let mut data = status();
    data[9] = 0x20;
    let listener = listener();
    let hot = probe(&listener, &data).unwrap();
    assert!(
        hot.check_ready()
            .unwrap_err()
            .to_string()
            .contains("Overheating")
    );
    data[9] = 0;
    data[8] = 1;
    let empty = probe(&listener, &data).unwrap();
    assert!(
        empty
            .check_ready()
            .unwrap_err()
            .to_string()
            .contains("Load standard TZe tape")
    );
}

#[test]
fn network_copies_share_one_connection_and_use_the_documented_page_sequence() {
    let listener = listener();
    let printer = probe(&listener, &status()).unwrap();
    assert!(printer.info().supports_chain);
    let lines = [vec![0; 70]];
    for copies in [0, 101, u32::MAX] {
        assert!(
            printer
                .send_job(
                    &lines,
                    NetworkJob {
                        copies,
                        ..Default::default()
                    },
                    TIMEOUT
                )
                .is_err()
        );
        assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    }
    for copies in [1, 2, 3, 100] {
        for (half_cut, chain, cuts) in [
            (false, false, b"\x1biM\x40\x1biA\x01\x1biK\x08".as_slice()),
            (true, false, b"\x1biM\x00\x1biK\x0c"),
            (false, true, b"\x1biM\x00\x1biK\x00"),
            (true, true, b"\x1biM\x00\x1biK\x04"),
        ] {
            printer
                .send_job(
                    &lines,
                    NetworkJob {
                        copies,
                        half_cut,
                        chain,
                    },
                    TIMEOUT,
                )
                .unwrap();
            let bytes = read_job(&listener);
            assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
            let mut expected = vec![0; 200];
            expected.extend_from_slice(b"\x1b@");
            for page in 1..=copies {
                expected.extend_from_slice(b"\x1bia\x01\x1biz\x0e\x00\x0c\x00\x39\x00\x00\x00");
                expected.push(match page {
                    n if n == copies => 2,
                    1 => 0,
                    _ => 1,
                });
                expected.push(0);
                expected.extend_from_slice(cuts);
                expected.extend_from_slice(b"\x1bid\x0e\x00M\x02");
                expected.extend_from_slice(&[b'Z'; 57]);
                expected.push(if page == copies { 0x1a } else { 0x0c });
            }
            assert_eq!(
                bytes, expected,
                "copies={copies} half_cut={half_cut} chain={chain}"
            );
        }
    }
}
