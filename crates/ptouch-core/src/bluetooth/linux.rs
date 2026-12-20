// SPDX-License-Identifier: MIT

use crate::{
    device::{PT_D610BT, PT_E560BT, PT_P710BT},
    error::{PtouchError, Result},
    model::ModelProfile,
    session::Transport,
};
use socket2::{Domain, Protocol, SockAddr, SockAddrStorage, Socket, Type};
use std::{
    io::{self, Read},
    sync::Arc,
    time::{Duration, Instant},
};
use zbus::{
    blocking::{Connection, connection::Builder},
    fdo::ManagedObjects,
    zvariant::{ObjectPath, OwnedObjectPath},
};

mod spp;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const BTPROTO_RFCOMM: i32 = 3;
const P710BT_CHANNEL: u8 = 1;

struct Pairing {
    name: String,
    address: String,
    adapter: String,
    path: OwnedObjectPath,
    serial_port: bool,
}

enum Link {
    P710Bt,
    SerialPort,
}

impl Pairing {
    fn link(&self) -> Result<Link> {
        let name = self.name.to_ascii_uppercase();
        if name.starts_with(PT_P710BT.name) {
            return Ok(Link::P710Bt);
        }
        if name.starts_with(PT_D610BT.name) {
            return if self.serial_port {
                Ok(Link::SerialPort)
            } else {
                Err(PtouchError::Bluetooth(format!(
                    "PT-D610BT at {} does not advertise the Serial Port Profile",
                    self.address
                )))
            };
        }
        if name.starts_with(PT_E560BT.name) {
            return if self.serial_port {
                Ok(Link::SerialPort)
            } else {
                Err(PtouchError::Bluetooth(format!(
                    "PT-E560BT at {} does not advertise the Serial Port Profile",
                    self.address
                )))
            };
        }
        Err(PtouchError::Bluetooth(format!(
            "Unsupported paired printer at {} ({})",
            self.address, self.name
        )))
    }
}

fn system_bus() -> Result<Connection> {
    Builder::system()
        .and_then(|builder| builder.method_timeout(CONNECT_TIMEOUT).build())
        .map_err(|e| PtouchError::Bluetooth(format!("BlueZ pairing lookup failed: {e}")))
}

fn managed_objects(bus: &Connection) -> zbus::Result<ManagedObjects> {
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
        .iter()
        .filter_map(|(path, interfaces)| {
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
                path: path.clone(),
                serial_port: device
                    .get("UUIDs")
                    .and_then(|v| <&zbus::zvariant::Array>::try_from(v).ok())
                    .is_some_and(|uuids| {
                        uuids
                            .iter()
                            .filter_map(|v| <&str>::try_from(v).ok())
                            .any(|uuid| uuid.eq_ignore_ascii_case(spp::UUID))
                    }),
            })
        })
        .collect();
    paired
        .sort_by(|a, b| (&a.name, &a.address, &a.adapter).cmp(&(&b.name, &b.address, &b.adapter)));
    paired
}

fn inventory(bus: &Connection) -> Result<Vec<Pairing>> {
    let objects = managed_objects(bus)
        .map_err(|e| PtouchError::Bluetooth(format!("BlueZ pairing lookup failed: {e}")))?;
    Ok(pairings(&objects))
}

fn select<'a>(printers: &'a [Pairing], address: &str) -> Result<(&'a Pairing, Link)> {
    let mut matches = printers
        .iter()
        .filter(|p| p.address.eq_ignore_ascii_case(address));
    let printer = matches
        .next()
        .ok_or_else(|| PtouchError::Bluetooth(format!("No paired printer at {address}")))?;
    if let Some(other) = matches.next() {
        return Err(PtouchError::Bluetooth(format!(
            "{address} is paired on multiple adapters ({} and {}). Keep the pairing on one adapter to select this printer",
            printer.adapter, other.adapter
        )));
    }
    Ok((printer, printer.link()?))
}

// Linux sockaddr_rc from net/bluetooth/rfcomm.h. bdaddr_t stores its octets
// least significant first. The C layout includes one trailing padding byte.
#[repr(C)]
struct SockAddrRc {
    family: libc::sa_family_t,
    address: [u8; 6],
    channel: u8,
}

fn address_bytes(address: &str) -> Result<[u8; 6]> {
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
    Ok(octets)
}

fn rfcomm_address(octets: [u8; 6], channel: u8) -> SockAddr {
    let mut storage = SockAddrStorage::zeroed();
    // SAFETY: SockAddrRc matches Linux's sockaddr_rc ABI. The storage is
    // zeroed and aligned for socket addresses, including the trailing padding.
    unsafe {
        let rc = storage.view_as::<SockAddrRc>();
        rc.family = libc::AF_BLUETOOTH as _;
        rc.address = octets;
        rc.channel = channel;
        SockAddr::new(storage, size_of::<SockAddrRc>() as _)
    }
}

pub(super) struct NativeTransport {
    socket: Arc<Socket>,
    profile_bus: Option<Connection>,
}

impl Drop for NativeTransport {
    fn drop(&mut self) {
        // Close the RFCOMM channel before shutting down the profile bus so
        // BlueZ tears down the SPP link immediately instead of leaving the
        // channel busy for the next Refresh/Print.
        let _ = self.socket.shutdown(std::net::Shutdown::Both);
        if let Some(bus) = self.profile_bus.take() {
            // RequestDisconnection wakes the socket reader. Let BlueZ receive
            // the reply before the CLI exits and drops the profile registration.
            bus.graceful_shutdown();
        }
    }
}

impl NativeTransport {
    pub(super) fn paired_devices() -> Result<Vec<(String, String)>> {
        Ok(inventory(&system_bus()?)?
            .into_iter()
            .filter(|p| p.link().is_ok())
            .map(|p| (p.name, p.address))
            .collect())
    }

    pub(super) fn open(address: &str) -> Result<(Self, ModelProfile)> {
        let octets = address_bytes(address)?;
        let bus = system_bus()?;
        let printers = inventory(&bus)?;
        let (printer, link) = select(&printers, address)?;
        if matches!(link, Link::SerialPort) {
            let (profile_bus, socket) = spp::connect(&bus, &printer.path)?;
            let profile = if printer
                .name
                .to_ascii_uppercase()
                .starts_with(PT_E560BT.name)
            {
                ModelProfile::e560bt_bluetooth()
            } else {
                ModelProfile::d610bt_bluetooth()
            };
            return Ok((
                Self {
                    socket,
                    profile_bus: Some(profile_bus),
                },
                profile,
            ));
        }

        let remote = rfcomm_address(octets, P710BT_CHANNEL);
        let local = rfcomm_address(address_bytes(&printer.adapter)?, 0);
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
        Ok((
            Self {
                socket: Arc::new(socket),
                profile_bus: None,
            },
            ModelProfile::p710bt_bluetooth(),
        ))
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
            self.socket
                .set_write_timeout(Some(remaining(started, timeout)?))
                .map_err(|e| io_error("set write timeout", e))?;
            match self.socket.send_with_flags(bytes, libc::MSG_NOSIGNAL) {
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
            self.socket
                .set_read_timeout(Some(remaining(started, timeout)?))
                .map_err(|e| io_error("set read timeout", e))?;
            match (&*self.socket).read(buf) {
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
