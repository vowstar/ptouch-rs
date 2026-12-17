// SPDX-License-Identifier: MIT

use super::{CONNECT_TIMEOUT, PtouchError, Result};
use socket2::Socket;
use std::{
    collections::HashMap,
    net::Shutdown,
    os::fd::OwnedFd,
    sync::{Arc, Weak, mpsc},
    time::Instant,
};
use zbus::{
    blocking::{Connection, fdo::DBusProxy},
    fdo,
    message::Header,
    names::OwnedUniqueName,
    zvariant::{self, ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

pub(super) const UUID: &str = "00001101-0000-1000-8000-00805f9b34fb";
const PROFILE: &str = "/org/ptouch/SerialPort";

struct SerialPort {
    owner: OwnedUniqueName,
    device: OwnedObjectPath,
    handoff: Option<mpsc::Sender<Arc<Socket>>>,
    socket: Weak<Socket>,
}

impl SerialPort {
    fn check_sender(&self, header: &Header<'_>) -> fdo::Result<()> {
        if header.sender().map(|name| name.as_str()) != Some(self.owner.as_str()) {
            return Err(fdo::Error::AccessDenied(
                "Expected the BlueZ service".into(),
            ));
        }
        Ok(())
    }

    fn check_device(&self, device: &ObjectPath<'_>) -> fdo::Result<()> {
        if device.as_str() != self.device.as_str() {
            return Err(fdo::Error::InvalidArgs(
                "Unexpected BlueZ device path".into(),
            ));
        }
        Ok(())
    }

    fn disconnect(&mut self) {
        self.handoff.take();
        if let Some(socket) = self.socket.upgrade() {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
}

#[zbus::interface(name = "org.bluez.Profile1")]
impl SerialPort {
    fn new_connection(
        &mut self,
        device: ObjectPath<'_>,
        fd: zvariant::OwnedFd,
        _properties: HashMap<String, OwnedValue>,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        self.check_sender(&header)?;
        self.check_device(&device)?;
        let handoff = self
            .handoff
            .take()
            .ok_or_else(|| fdo::Error::Failed("Serial port already claimed".into()))?;
        let socket = Arc::new(Socket::from(OwnedFd::from(fd)));
        // The transport uses blocking reads and writes with per-call socket timeouts.
        socket
            .set_nonblocking(false)
            .map_err(|e| fdo::Error::Failed(e.to_string()))?;
        self.socket = Arc::downgrade(&socket);
        handoff
            .send(socket)
            .map_err(|_| fdo::Error::Failed("Serial port open expired".into()))
    }

    fn request_disconnection(
        &mut self,
        device: ObjectPath<'_>,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        self.check_sender(&header)?;
        self.check_device(&device)?;
        self.disconnect();
        Ok(())
    }

    fn release(&mut self, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        self.check_sender(&header)?;
        self.disconnect();
        Ok(())
    }
}

fn request(
    bus: &Connection,
    device: &OwnedObjectPath,
) -> zbus::Result<mpsc::Receiver<Arc<Socket>>> {
    let owner = DBusProxy::new(bus)?.get_name_owner("org.bluez".try_into()?)?;
    let (handoff, receiver) = mpsc::channel();
    let path = ObjectPath::from_static_str(PROFILE)?;
    bus.object_server().at(
        &path,
        SerialPort {
            owner: owner.clone(),
            device: device.clone(),
            handoff: Some(handoff),
            socket: Weak::new(),
        },
    )?;
    let options = HashMap::from([
        ("Role", Value::from("client")),
        ("RequireAuthentication", Value::from(true)),
        ("AutoConnect", Value::from(false)),
    ]);
    bus.call_method(
        Some(&owner),
        "/org/bluez",
        Some("org.bluez.ProfileManager1"),
        "RegisterProfile",
        &(path, UUID, options),
    )?;
    bus.call_method(
        Some(&owner),
        device,
        Some("org.bluez.Device1"),
        "ConnectProfile",
        &UUID,
    )?;
    Ok(receiver)
}

pub(super) fn connect(bus: &Connection, device: &OwnedObjectPath) -> Result<Arc<Socket>> {
    let started = Instant::now();
    let receiver = request(bus, device)
        .map_err(|e| PtouchError::Bluetooth(format!("BlueZ Serial Port connection failed: {e}")))?;
    receiver
        .recv_timeout(CONNECT_TIMEOUT.saturating_sub(started.elapsed()))
        .map_err(|e| match e {
            mpsc::RecvTimeoutError::Timeout => PtouchError::Timeout,
            mpsc::RecvTimeoutError::Disconnected => {
                PtouchError::Bluetooth("BlueZ released the serial port before connecting".into())
            }
        })
}
