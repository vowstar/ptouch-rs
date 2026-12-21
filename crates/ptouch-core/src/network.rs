// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Experimental PT-P900W network printing. Status comes from Brother's SNMP
//! object. The raw print port receives jobs without a USB completion handshake.
//! See the [raster reference](https://download.brother.com/welcome/docp100407/cv_ptp900_eng_raster_102.pdf),
//! sections 2.3, 4 and 5.6, and Brother's [network status FAQ](https://atyourside.brother.pl/developer-centre/developer-resources).

use std::io::Write;
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use snmp2::{Oid, SyncSession, Value};

use crate::{
    DeviceFlags, PrintQuality, PrinterInfo, PrinterStatus, PtouchError, Result,
    model::{Dialect, ModelProfile},
    protocol,
    status::STATUS_PACKET_SIZE,
};

const P900W: ModelProfile = ModelProfile {
    dialect: Dialect::Raster,
    bluetooth: false,
    // Brother's status table identifies the P900W as ASCII 'o' (0x6f).
    status_model: Some(b'o'),
    name: "PT-P900W",
    raster_width_px: 560,
    dpi: 360,
    flags: DeviceFlags::RASTER_PACKBITS
        .union(DeviceFlags::P700_INIT)
        .union(DeviceFlags::USE_INFO_CMD),
};
const STATUS_OID: &str = "1.3.6.1.4.1.2435.3.3.9.1.6.1.0";
const LINE_BYTES: usize = P900W.raster_width_px as usize / 8;
const MIN_LINES: usize = 57;
const MAX_LINES: usize = 14173;

// Section 2.3.2 gives the unprintable edge on each side of the tape.
// This differs from the feed before and after the label.
fn tze_tape(width: u8) -> Option<crate::TapeInfo> {
    let margin_mm = match width {
        4 => 0.0,
        6 => 0.74,
        9 => 0.76,
        12 | 24 => 0.71,
        18 => 0.75,
        36 => 2.03,
        _ => return None,
    };
    Some(crate::TapeInfo {
        margin_mm,
        ..P900W.tape_info(width)?
    })
}

/// One PT-P900W job. All copies use the same raster and cassette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetworkJob {
    /// Number of identical labels (1 through 100).
    pub copies: u32,
    /// Cut the label layer while leaving the backing intact between copies.
    pub half_cut: bool,
    /// Keep the strip together and defer the final feed and cut.
    /// With half_cut disabled the strip has no cuts between labels.
    pub chain: bool,
}

impl Default for NetworkJob {
    fn default() -> Self {
        Self {
            copies: 1,
            half_cut: false,
            chain: false,
        }
    }
}

impl NetworkJob {
    /// Application limit on a single unacknowledged transfer.
    pub const MAX_COPIES: u32 = 100;

    /// Reject invalid batches before contacting the printer.
    pub fn validate(self) -> Result<()> {
        if !(1..=Self::MAX_COPIES).contains(&self.copies) {
            return Err(PtouchError::UnsupportedOperation(
                "PT-P900W Wi-Fi jobs require 1 to 100 copies",
            ));
        }
        Ok(())
    }
}

/// One printer and the cassette detected before rendering a label.
pub struct NetworkPrinter {
    destination: SocketAddr,
    info: PrinterInfo,
}

impl NetworkPrinter {
    /// Read the printer's current status without opening a print connection.
    /// Use only on a trusted LAN. SNMPv2c and raw printing are unencrypted.
    pub fn probe(ip: IpAddr, timeout: Duration) -> Result<Self> {
        if ip.is_unspecified()
            || ip.is_multicast()
            || matches!(ip, IpAddr::V4(v4) if v4.is_broadcast())
        {
            return Err(PtouchError::Network(
                "Use the IP address of a single PT-P900W".into(),
            ));
        }
        Self::query(SocketAddr::new(ip, 161), 9100, timeout)
    }

    fn query(address: SocketAddr, print_port: u16, timeout: Duration) -> Result<Self> {
        let ip = address.ip();
        let oid: Oid<'_> = STATUS_OID.parse().expect("valid Brother status OID");
        let mut client =
            SyncSession::new_v2c(address, b"public", Some(timeout), 1).map_err(|e| {
                PtouchError::Network(format!(
                    "Cannot contact {ip} ({e}). Check the printer address and network connection."
                ))
            })?;
        let mut reply = client.get(&oid).map_err(|e| PtouchError::Network(format!(
            "Could not read status from {ip} ({e}). Check the IP address and that the printer allows SNMP read access (UDP 161, public)."
        )))?;
        let invalid = || {
            PtouchError::Network(format!(
                "Unexpected status from {ip}. Check that this is a PT-P900W with SNMP enabled."
            ))
        };
        let Some((key, Value::OctetString(data))) = reply.varbinds.next() else {
            return Err(invalid());
        };
        if reply.error_status != 0
            || key != oid
            || data.len() != STATUS_PACKET_SIZE
            || !data.starts_with(&[0x80, 0x20])
        {
            return Err(invalid());
        }
        let status = PrinterStatus::from_bytes(data).ok_or_else(invalid)?;
        P900W.check_status_identity(&status).map_err(|_| PtouchError::Network(format!(
            "{ip} did not identify as a PT-P900W (model code 0x{:02x}). Check the printer address.", status.model_code
        )))?;
        let tape = if matches!(status.media_type, 1 | 3) {
            tze_tape(status.media_width)
        } else {
            None
        };
        Ok(Self {
            destination: SocketAddr::new(ip, print_port),
            info: PrinterInfo {
                model_name: P900W.name,
                dpi: P900W.dpi,
                raster_width_px: P900W.raster_width_px,
                flags: P900W.flags,
                supports_chain: true,
                supports_precut: false,
                status: Some(status),
                tape_width_px: tape.map(|t| t.pixels),
                tape,
            },
        })
    }

    /// The status snapshot returned by the probe, including printer errors.
    pub fn info(&self) -> &PrinterInfo {
        &self.info
    }

    /// Check readiness before rendering. Only ordinary TZe tape is supported.
    pub fn check_ready(&self) -> Result<()> {
        let status = self
            .info
            .status
            .as_ref()
            .ok_or(PtouchError::NotInitialized)?;
        if status.status_type == 4 {
            return Err(PtouchError::Network(
                "Turn the printer on and check its status again.".into(),
            ));
        }
        if status.error_info_1 & 0x03 != 0 {
            return Err(PtouchError::Network(
                "The cassette is missing or empty. Load standard TZe tape.".into(),
            ));
        }
        if status.has_error() || status.status_type == 2 {
            return Err(PtouchError::StatusError(status.error_description()));
        }
        if status.phase_type != 0 || status.phase_number() != 0 || status.status_type != 0 {
            return Err(PtouchError::Network(
                "The printer is busy. Wait for it to finish, then check its status again.".into(),
            ));
        }
        if status.media_width == 0 || status.media_type == 0 {
            return Err(PtouchError::Network(
                "Load a standard TZe cassette in the PT-P900W.".into(),
            ));
        }
        if self.info.tape.is_none() {
            return Err(PtouchError::UnsupportedOperation(
                "PT-P900W network printing requires standard TZe tape (3.5, 6, 9, 12, 18, 24 or 36 mm)",
            ));
        }
        Ok(())
    }

    /// Submit one label in centered, 560-dot raster lines. A successful
    /// write cannot confirm physical printing. Never retry a partial job.
    pub fn send_label(&self, lines: &[Vec<u8>], timeout: Duration) -> Result<()> {
        self.send_job(lines, NetworkJob::default(), timeout)
    }

    /// Submit identical copies in one connection, under one deadline. A write
    /// failure can leave some copies printed. Check the printer before retrying.
    pub fn send_job(
        &self,
        lines: &[Vec<u8>],
        options: NetworkJob,
        timeout: Duration,
    ) -> Result<()> {
        options.validate()?;
        self.check_ready()?;
        let tape = self.info.tape.ok_or(PtouchError::NotInitialized)?;
        let mut page = encode_page(lines, tape.width_mm, options)?;
        let start = Instant::now();
        let connect_limit = timeout.min(Duration::from_secs(5));
        let mut stream = TcpStream::connect_timeout(&self.destination, connect_limit)
            .map_err(|e| PtouchError::Network(format!(
                "Status received, but could not open {} ({e}). Check that raw printing (TCP 9100) is enabled.", self.destination
            )))?;
        // Section 2.1: initialize once, then repeat all control codes and
        // data per page. Reuse one compressed raster even for 100 copies.
        let mut init = [0; 202];
        init[200..].copy_from_slice(b"\x1b@");
        write_until(&mut stream, &init, start, timeout)?;
        for index in 0..options.copies {
            let last = index + 1 == options.copies;
            // ESC i a (4 bytes), ESC i z (3 bytes), then n1..n8 precede n9.
            page[4 + 3 + 8] = if last { 2 } else { u8::from(index != 0) };
            *page.last_mut().unwrap() = if last { 0x1a } else { 0x0c };
            write_until(&mut stream, &page, start, timeout)?;
        }
        Ok(())
    }
}

fn write_until(
    stream: &mut TcpStream,
    mut pending: &[u8],
    start: Instant,
    timeout: Duration,
) -> Result<()> {
    while !pending.is_empty() {
        let Some(remaining) = timeout
            .checked_sub(start.elapsed())
            .filter(|t| !t.is_zero())
        else {
            return Err(PtouchError::NetworkTransferInterrupted);
        };
        let sent = stream
            .set_write_timeout(Some(remaining))
            .and_then(|()| stream.write(pending));
        match sent {
            Ok(0) | Err(_) => return Err(PtouchError::NetworkTransferInterrupted),
            Ok(n) => pending = &pending[n..],
        }
    }
    Ok(())
}

fn encode_page(lines: &[Vec<u8>], width: u8, options: NetworkJob) -> Result<Vec<u8>> {
    if lines.is_empty() || lines.len() > MAX_LINES || lines.iter().any(|l| l.len() != LINE_BYTES) {
        return Err(PtouchError::UnsupportedOperation(
            "PT-P900W needs 1 to 14173 raster lines (up to 1 m), each 560 dots wide",
        ));
    }
    let count = lines.len().max(MIN_LINES);
    let mut job = protocol::cmd_raster_start(P900W.flags);
    // Validate TZe type, width and length. Omit PI_RECOVER because the
    // raw network port has no USB-style status handshake.
    // Page 2 denotes the last page, including a one-page job.
    job.extend_from_slice(&[0x1b, b'i', b'z', 0x0e, 0, width, 0]);
    job.extend_from_slice(&(count as u32).to_le_bytes());
    job.extend_from_slice(&[2, 0]);
    // ESC i M and ESC i A control full cuts between copies. Asking for a
    // full cut every page overrides half cuts on the PT-P900W (#91).
    // ESC i K independently controls half cuts and the final feed/cut.
    let cut_each = !options.half_cut && !options.chain;
    job.extend(protocol::cmd_precut(cut_each));
    if cut_each {
        job.extend_from_slice(b"\x1biA\x01");
    }
    job.extend(protocol::cmd_advanced_mode(
        PrintQuality::Standard,
        false,
        !options.chain,
        options.half_cut,
    ));
    job.extend_from_slice(b"\x1bid\x0e\x00"); // 1 mm at 360 dpi
    job.extend(protocol::cmd_enable_packbits());
    for line in lines {
        if protocol::rasterline_is_blank(line) {
            job.push(b'Z');
        } else {
            // Section 2.3.5: pin 0 is in the last byte. The TZe printable
            // area starts eight pins below center on every supported width.
            let mut aligned = [0; LINE_BYTES];
            aligned[1..].copy_from_slice(&line[..LINE_BYTES - 1]);
            job.extend(protocol::cmd_send_raster_packbits(&aligned));
        }
    }
    job.extend(std::iter::repeat_n(b'Z', count - lines.len()));
    job.push(0x1a);
    Ok(job)
}

#[cfg(test)]
mod tests;
