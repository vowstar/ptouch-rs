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
    blocking::{Connection, connection::Builder, fdo::DBusProxy},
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
) -> zbus::Result<(Connection, mpsc::Receiver<Arc<Socket>>)> {
    let owner = DBusProxy::new(bus)?.get_name_owner("org.bluez".try_into()?)?;
    let (handoff, receiver) = mpsc::channel();
    let path = ObjectPath::from_static_str(PROFILE)?;
    // BlueZ can call NewConnection as soon as it receives ConnectProfile.
    // serve_at waits for the dispatcher before the profile is registered.
    let bus = Builder::system()?
        .method_timeout(CONNECT_TIMEOUT)
        .serve_at(
            &path,
            SerialPort {
                owner: owner.clone(),
                device: device.clone(),
                handoff: Some(handoff),
                socket: Weak::new(),
            },
        )?
        .build()?;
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
    Ok((bus, receiver))
}

fn is_transient_bluez_busy(err: &zbus::Error) -> bool {
    let msg = err.to_string().to_ascii_lowercase();
    msg.contains("inprogress")
        || msg.contains("alreadyexists")
        || msg.contains("br-connection-busy")
        || msg.contains("br-connection-canceled")
        || msg.contains("resource temporarily unavailable")
        || msg.contains("device or resource busy")
        || msg.contains("software caused connection abort")
}

pub(super) fn connect(
    bus: &Connection,
    device: &OwnedObjectPath,
) -> Result<(Connection, Arc<Socket>)> {
    let started = Instant::now();
    let (profile_bus, receiver) = loop {
        match request(bus, device) {
            Ok(pair) => break pair,
            Err(e) if is_transient_bluez_busy(&e) => {
                let Some(rem) = CONNECT_TIMEOUT.checked_sub(started.elapsed()) else {
                    return Err(PtouchError::Bluetooth(format!(
                        "BlueZ Serial Port connection failed: {e}"
                    )));
                };
                if rem <= std::time::Duration::from_millis(150) {
                    return Err(PtouchError::Bluetooth(format!(
                        "BlueZ Serial Port connection failed: {e}"
                    )));
                }
                std::thread::sleep(rem.min(std::time::Duration::from_millis(350)));
            }
            Err(e) => {
                return Err(PtouchError::Bluetooth(format!(
                    "BlueZ Serial Port connection failed: {e}"
                )));
            }
        }
    };
    let socket = receiver
        .recv_timeout(CONNECT_TIMEOUT.saturating_sub(started.elapsed()))
        .map_err(|e| match e {
            mpsc::RecvTimeoutError::Timeout => PtouchError::Timeout,
            mpsc::RecvTimeoutError::Disconnected => {
                PtouchError::Bluetooth("BlueZ released the serial port before connecting".into())
            }
        })?;
    Ok((profile_bus, socket))
}
