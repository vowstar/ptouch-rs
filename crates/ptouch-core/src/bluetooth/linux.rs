// SPDX-License-Identifier: MIT

use crate::{
    device::PT_P710BT,
    error::{PtouchError, Result},
    model::ModelProfile,
    session::Transport,
};
use socket2::{Domain, Protocol, SockAddr, SockAddrStorage, Socket, Type};
use std::{
    io::{self, Read},
    time::{Duration, Instant},
};
use zbus::{blocking::connection::Builder, fdo::ManagedObjects, zvariant::ObjectPath};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const BTPROTO_RFCOMM: i32 = 3;
const P710BT_CHANNEL: u8 = 1;

struct Pairing {
    name: String,
    address: String,
    adapter: String,
}

impl Pairing {
    fn supported(&self) -> bool {
        self.name.to_ascii_uppercase().starts_with(PT_P710BT.name)
    }
}

fn managed_objects() -> zbus::Result<ManagedObjects> {
    let bus = Builder::system()?.method_timeout(CONNECT_TIMEOUT).build()?;
    bus.call_method(
        Some("org.bluez"),
        "/",
        Some("org.freedesktop.DBus.ObjectManager"),
        "GetManagedObjects",
        &(),
    )?
    .body()
    .deserialize()
}

fn pairings(objects: &ManagedObjects) -> Vec<Pairing> {
    let mut paired: Vec<_> = objects
        .values()
        .filter_map(|interfaces| {
            let device = interfaces.get("org.bluez.Device1")?;
            if !bool::try_from(device.get("Paired")?).ok()? {
                return None;
            }
            // The remote Name identifies the printer model. The user controls Alias.
            let name = device
                .get("Name")
                .and_then(|v| <&str>::try_from(v).ok())
                .unwrap_or_default();
            let address = <&str>::try_from(device.get("Address")?).ok()?;
            let owner = <&ObjectPath>::try_from(device.get("Adapter")?).ok()?;
            let adapter = objects.get(owner)?.get("org.bluez.Adapter1")?;
            let local = <&str>::try_from(adapter.get("Address")?).ok()?;
            Some(Pairing {
                name: name.to_owned(),
                address: address.to_ascii_uppercase(),
                adapter: local.to_owned(),
            })
        })
        .collect();
    paired
        .sort_by(|a, b| (&a.name, &a.address, &a.adapter).cmp(&(&b.name, &b.address, &b.adapter)));
    paired
}

fn inventory() -> Result<Vec<Pairing>> {
    let objects = managed_objects()
        .map_err(|e| PtouchError::Bluetooth(format!("BlueZ pairing lookup failed: {e}")))?;
    Ok(pairings(&objects))
}

fn select<'a>(printers: &'a [Pairing], address: &str) -> Result<&'a Pairing> {
    let mut matches = printers
        .iter()
        .filter(|p| p.address.eq_ignore_ascii_case(address));
    let printer = matches
        .next()
        .ok_or_else(|| PtouchError::Bluetooth(format!("No paired PT-P710BT at {address}")))?;
    if let Some(other) = matches.next() {
        return Err(PtouchError::Bluetooth(format!(
            "{address} is paired on multiple adapters ({} and {}). Keep the pairing on one adapter to select this printer",
            printer.adapter, other.adapter
        )));
    }
    if !printer.supported() {
        return Err(PtouchError::Bluetooth(format!(
            "The device at {address} does not advertise the PT-P710BT model name"
        )));
    }
    Ok(printer)
}

// Linux sockaddr_rc from net/bluetooth/rfcomm.h. bdaddr_t stores its octets
// least significant first. The C layout includes one trailing padding byte.
#[repr(C)]
struct SockAddrRc {
    family: libc::sa_family_t,
    address: [u8; 6],
    channel: u8,
}

fn rfcomm_address(address: &str, channel: u8) -> Result<SockAddr> {
    let invalid =
        || PtouchError::Bluetooth("Expected a Bluetooth address such as AA:BB:CC:DD:EE:FF".into());
    let mut octets = [0; 6];
    let mut parts = address.split(':');
    for byte in octets.iter_mut().rev() {
        let part = parts
            .next()
            .filter(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(invalid)?;
        *byte = u8::from_str_radix(part, 16).map_err(|_| invalid())?;
    }
    if parts.next().is_some() {
        return Err(invalid());
    }
    let mut storage = SockAddrStorage::zeroed();
    // SAFETY: SockAddrRc matches Linux's sockaddr_rc ABI. The storage is
    // zeroed and aligned for socket addresses, including the trailing padding.
    unsafe {
        let rc = storage.view_as::<SockAddrRc>();
        rc.family = libc::AF_BLUETOOTH as _;
        rc.address = octets;
        rc.channel = channel;
        Ok(SockAddr::new(storage, size_of::<SockAddrRc>() as _))
    }
}

pub(super) struct NativeTransport(Socket);

impl NativeTransport {
    pub(super) fn paired_devices() -> Result<Vec<(String, String)>> {
        Ok(inventory()?
            .into_iter()
            .filter(Pairing::supported)
            .map(|p| (p.name, p.address))
            .collect())
    }

    pub(super) fn open(address: &str) -> Result<(Self, ModelProfile)> {
        let remote = rfcomm_address(address, P710BT_CHANNEL)?;
        let printers = inventory()?;
        let printer = select(&printers, address)?;
        let local = rfcomm_address(&printer.adapter, 0)?;
        let socket = connect_when_available(CONNECT_TIMEOUT, |budget| {
            let socket = Socket::new(
                Domain::from(libc::AF_BLUETOOTH),
                Type::STREAM,
                Some(Protocol::from(BTPROTO_RFCOMM)),
            )?;
            socket.bind(&local)?;
            socket.connect_timeout(&remote, budget)?;
            Ok(socket)
        })?;
        Ok((Self(socket), ModelProfile::p710bt_bluetooth()))
    }
}

fn connect_when_available<T>(
    timeout: Duration,
    mut connect: impl FnMut(Duration) -> io::Result<T>,
) -> Result<T> {
    let started = Instant::now();
    loop {
        match connect(remaining(started, timeout)?) {
            // A closing RFCOMM channel can return EBUSY. Retry on a fresh socket.
            Err(e) if e.raw_os_error() == Some(libc::EBUSY) => {
                std::thread::sleep(remaining(started, timeout)?.min(Duration::from_millis(100)));
            }
            result => return result.map_err(|e| io_error("connect", e)),
        }
    }
}

fn io_error(operation: &str, error: io::Error) -> PtouchError {
    match error.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => PtouchError::Timeout,
        _ => PtouchError::Bluetooth(format!("RFCOMM {operation}: {error}")),
    }
}

fn remaining(started: Instant, timeout: Duration) -> Result<Duration> {
    timeout
        .checked_sub(started.elapsed())
        // Linux socket timeouts use microseconds. A zero timeval disables the limit.
        .filter(|d| *d >= Duration::from_micros(1))
        .ok_or(PtouchError::Timeout)
}

impl Transport for NativeTransport {
    fn send(&self, mut bytes: &[u8], timeout: Duration) -> Result<()> {
        let started = Instant::now();
        while !bytes.is_empty() {
            self.0
                .set_write_timeout(Some(remaining(started, timeout)?))
                .map_err(|e| io_error("set write timeout", e))?;
            match self.0.send_with_flags(bytes, libc::MSG_NOSIGNAL) {
                Ok(0) => return Err(PtouchError::Bluetooth("RFCOMM closed during write".into())),
                Ok(n) => bytes = &bytes[n..],
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(io_error("write", e)),
            }
        }
        Ok(())
    }

    fn receive(&self, buf: &mut [u8], timeout: Duration) -> Result<usize> {
        let started = Instant::now();
        loop {
            self.0
                .set_read_timeout(Some(remaining(started, timeout)?))
                .map_err(|e| io_error("set read timeout", e))?;
            match (&self.0).read(buf) {
                Ok(0) => return Err(PtouchError::Bluetooth("RFCOMM peer disconnected".into())),
                Ok(n) => return Ok(n),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(io_error("read", e)),
            }
        }
    }

    fn close(self) -> Result<()> {
        drop(self);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
