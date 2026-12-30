pub mod bluetooth;
pub mod inventory;
mod remote;
pub mod vendor;

pub use remote::linux::{
    Reader, discover, discover_at, is_remote, open_remote, raw_node, raw_nodes, test_interfaces,
};
pub use remote::{Decoder, Remote, RemoteDriver, binding, remote_nodes, verified};
pub mod evdev_io;
pub mod keyboard;
pub mod mouse;
use mouse::{Mouse, MouseSession};

use inventory::{Device, Driver, Input, Session};
use keyboard::{Keyboard, KeyboardSession};
use std::{io, os::fd::AsRawFd};

pub fn driver(d: &Device) -> io::Result<&'static str> {
    if d.identity.bus == Some(5) {
        RemoteDriver::managed_interface(d)?;
        return Ok(RemoteDriver::BLUETOOTH_ID);
    }
    if RemoteDriver::reserved(d) {
        RemoteDriver::managed_interface(d)?;
        Ok(RemoteDriver::ID)
    } else if keyboard::interface(d)?.is_some() {
        Ok(Keyboard::ID)
    } else if mouse::interface(d)?.is_some() {
        Ok(Mouse::ID)
    } else {
        Err(io::Error::other("unsupported device"))
    }
}

/// Observe only the verified keyboard interface, without taking a grab.
pub fn observe_presses(device: &Device) -> io::Result<evdev::raw_stream::RawDevice> {
    let interface = if let Some(i) = keyboard::interface(device)? {
        i
    } else {
        let (node, _) = RemoteDriver::managed_interface(device)?;
        device
            .interfaces
            .iter()
            .find(|i| i.node == node)
            .ok_or(io::ErrorKind::NotFound)?
    };
    evdev_io::observe_on_bus(
        interface,
        device.identity.bus.ok_or(io::ErrorKind::InvalidData)?,
    )
}

pub enum Managed {
    Remote(Remote),
    VendorUsb(vendor::UsbVendorSession),
    VendorBluetooth(vendor::BluetoothVendorSession),
    Keyboard(KeyboardSession),
    Mouse(MouseSession),
}
impl Managed {
    pub fn open(d: &Device) -> io::Result<Self> {
        Self::open_selected(d, crate::devices::RemoteMode::StandardHid)
    }
    pub fn open_selected(d: &Device, mode: crate::devices::RemoteMode) -> io::Result<Self> {
        match driver(d)? {
            Mouse::ID => Ok(Self::Mouse(Mouse::open(d)?)),
            Keyboard::ID => Ok(Self::Keyboard(Keyboard::open(d)?)),
            RemoteDriver::ID | RemoteDriver::BLUETOOTH_ID => match mode {
                crate::devices::RemoteMode::StandardHid => Ok(Self::Remote(RemoteDriver::open(d)?)),
                crate::devices::RemoteMode::Vendor if d.identity.bus == Some(3) => {
                    Ok(Self::VendorUsb(vendor::UsbVendorSession::open(d)?))
                }
                crate::devices::RemoteMode::Vendor if d.identity.bus == Some(5) => Ok(
                    Self::VendorBluetooth(vendor::BluetoothVendorSession::open(d)?),
                ),
                crate::devices::RemoteMode::Vendor => Err(io::Error::other(
                    "ACK05 Vendor Mode is verified only for USB and native Bluetooth",
                )),
            },
            _ => Err(io::ErrorKind::Unsupported.into()),
        }
    }
    pub fn fd(&self) -> i32 {
        match self {
            Self::Mouse(m) => m.as_raw_fd(),
            Self::Keyboard(k) => k.as_raw_fd(),
            Self::Remote(r) => r.fd(),
            Self::VendorUsb(r) => r.as_raw_fd(),
            Self::VendorBluetooth(r) => r.as_raw_fd(),
        }
    }
}
impl Session for Managed {
    fn next_input(&mut self) -> io::Result<Vec<Input>> {
        match self {
            Self::Mouse(m) => m.next_input(),
            Self::Keyboard(k) => k.next_input(),
            Self::Remote(r) => r.next_input(),
            Self::VendorUsb(r) => r.next_input(),
            Self::VendorBluetooth(r) => r.next_input(),
        }
    }
}

pub mod receiver;
fn matches_descriptor(hid: &std::path::Path, hex: &str) -> io::Result<bool> {
    let expected = hex
        .split_whitespace()
        .map(|s| u8::from_str_radix(s, 16))
        .collect::<Result<Vec<_>, _>>()
        .map_err(io::Error::other)?;
    Ok(std::fs::read(hid.join("report_descriptor"))? == expected)
}
