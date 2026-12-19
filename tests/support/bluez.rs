// SPDX-License-Identifier: MIT

//! Simulates BlueZ on a private D-Bus session using Unix socket pairs.

use ptouch_core::protocol;
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    os::{fd::AsFd, unix::net::UnixStream},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};
use zbus::{
    blocking::{Connection, connection::Builder},
    fdo,
    message::Header,
    names::OwnedUniqueName,
    zvariant::{Fd, ObjectPath, OwnedObjectPath, OwnedValue},
};

pub const ADDRESS: &str = "AA:BB:CC:DD:EE:01";
const PRIMARY: &str = "/org/bluez/hci0";
const SECONDARY: &str = "/org/bluez/hci1";
pub const DEVICE: &str = "/org/bluez/hci1/dev_AA_BB_CC_DD_EE_01";
const SPP: &str = "00001101-0000-1000-8000-00805f9b34fb";
pub const PROFILE: &str = "org.bluez.Profile1";
const BUDGET: Duration = Duration::from_secs(5);
type Registration = Arc<Mutex<Option<(OwnedUniqueName, OwnedObjectPath)>>>;

struct Manager(Registration);

#[zbus::interface(name = "org.bluez.ProfileManager1")]
impl Manager {
    fn register_profile(
        &self,
        path: OwnedObjectPath,
        uuid: &str,
        options: HashMap<String, OwnedValue>,
        #[zbus(header)] header: Header<'_>,
    ) {
        assert_eq!(uuid, SPP);
        assert_eq!(<&str>::try_from(&options["Role"]).unwrap(), "client");
        assert!(bool::try_from(&options["RequireAuthentication"]).unwrap());
        assert!(!bool::try_from(&options["AutoConnect"]).unwrap());
        assert!(!options.contains_key("Channel"));
        *self.0.lock().unwrap() = Some((header.sender().unwrap().to_owned().into(), path));
    }
}

struct Adapter(&'static str);

#[zbus::interface(name = "org.bluez.Adapter1")]
impl Adapter {
    #[zbus(property)]
    fn address(&self) -> &str {
        self.0
    }
}

struct Device {
    name: &'static str,
    adapter: &'static str,
    address: &'static str,
    paired: bool,
    serial_port: bool,
    registration: Registration,
    peers: mpsc::Sender<UnixStream>,
}

#[zbus::interface(name = "org.bluez.Device1")]
impl Device {
    #[zbus(property)]
    fn name(&self) -> &str {
        self.name
    }
    #[zbus(property)]
    fn address(&self) -> &str {
        self.address
    }
    #[zbus(property)]
    fn adapter(&self) -> ObjectPath<'_> {
        ObjectPath::try_from(self.adapter).unwrap()
    }
    #[zbus(property)]
    fn paired(&self) -> bool {
        self.paired
    }
    #[zbus(property, name = "UUIDs")]
    fn uuids(&self) -> Vec<&'static str> {
        if self.serial_port { vec![SPP] } else { vec![] }
    }

    async fn connect_profile(
        &self,
        uuid: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> fdo::Result<()> {
        assert_eq!(uuid, SPP);
        assert_eq!(header.path().unwrap().as_str(), DEVICE);
        let (owner, profile) = self.registration.lock().unwrap().clone().unwrap();
        assert_eq!(owner.as_str(), header.sender().unwrap().as_str());
        let (printer, port) = UnixStream::pair().unwrap();
        port.set_nonblocking(true).unwrap();
        bus.call_method(
            Some(&owner),
            &profile,
            Some(PROFILE),
            "NewConnection",
            &(
                header.path().unwrap(),
                Fd::from(port.as_fd()),
                HashMap::<String, OwnedValue>::new(),
            ),
        )
        .await?;
        self.peers.send(printer).unwrap();
        Ok(())
    }
}

struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub struct Bluez {
    pub bus: Connection,
    pub address: String,
    pub peers: mpsc::Receiver<UnixStream>,
    pub registration: Registration,
    _daemon: Daemon,
}

impl Bluez {
    pub fn start() -> Self {
        let mut command = Command::new("dbus-daemon");
        if let Some(config) = std::env::var_os("PTOUCH_TEST_DBUS_CONFIG") {
            command.arg("--config-file").arg(config);
        } else {
            command.arg("--session");
        }
        let mut daemon = Daemon(
            command
                .args(["--nofork", "--print-address=1"])
                .stdout(Stdio::piped())
                .spawn()
                .expect("Linux Bluetooth integration tests require dbus-daemon on PATH"),
        );
        let address = BufReader::new(daemon.0.stdout.take().unwrap())
            .lines()
            .next()
            .expect("dbus-daemon exited without printing its private bus address")
            .expect("failed to read the private bus address from dbus-daemon");
        let registration = Registration::default();
        let bus = Builder::address(address.as_str())
            .unwrap()
            .method_timeout(BUDGET)
            .name("org.bluez")
            .unwrap()
            .serve_at("/", fdo::ObjectManager)
            .unwrap()
            .serve_at("/org/bluez", Manager(registration.clone()))
            .unwrap()
            .serve_at(PRIMARY, Adapter("10:00:00:00:00:01"))
            .unwrap()
            .serve_at(SECONDARY, Adapter("10:00:00:00:00:02"))
            .unwrap()
            .build()
            .unwrap();
        let (tx, peers) = mpsc::channel();
        for (adapter, address, name, paired, serial_port) in [
            (PRIMARY, ADDRESS, "PT-D610BT1234", false, true),
            (SECONDARY, ADDRESS, "PT-D610BT1234", true, true),
            (PRIMARY, "AA:BB:CC:DD:EE:02", "PT-D610BT1234", true, false),
            (PRIMARY, "AA:BB:CC:DD:EE:03", "PT-P710BT5678", true, false),
        ] {
            let path = format!("{adapter}/dev_{}", address.replace(':', "_"));
            bus.object_server()
                .at(
                    path.as_str(),
                    Device {
                        name,
                        adapter,
                        address,
                        paired,
                        serial_port,
                        registration: registration.clone(),
                        peers: tx.clone(),
                    },
                )
                .unwrap();
        }
        Self {
            bus,
            address,
            peers,
            registration,
            _daemon: daemon,
        }
    }

    pub fn peer(&self) -> UnixStream {
        // The client may load system fonts before opening the connection.
        let socket = self
            .peers
            .recv_timeout(Duration::from_secs(30))
            .expect("test client did not connect to the simulated printer");
        socket.set_read_timeout(Some(BUDGET)).unwrap();
        socket
    }
}

pub fn expect(peer: &mut UnixStream, expected: &[u8]) {
    let mut received = vec![0; expected.len()];
    peer.read_exact(&mut received).unwrap();
    assert_eq!(received, expected);
}

pub fn status(model: u8, kind: u8) -> [u8; 32] {
    let mut frame = [0; 32];
    frame[..6].copy_from_slice(&[0x80, 0x20, 0x42, 0x30, model, 0x30]);
    frame[10..12].copy_from_slice(&[12, 1]);
    frame[18] = kind;
    frame[19] = u8::from(matches!(kind, 1 | 6));
    frame[31] = 0xa5;
    frame
}

pub fn reply(peer: &mut UnixStream, model: u8) {
    expect(peer, b"\x1biS");
    let frame = status(model, 0);
    peer.write_all(&frame[..5]).unwrap();
    std::thread::sleep(Duration::from_millis(2));
    peer.write_all(&frame[5..]).unwrap();
}

pub fn init(peer: &mut UnixStream) {
    expect(peer, &protocol::cmd_init());
    reply(peer, 0x7c);
    expect(peer, b"\x1bi!\x00");
}
