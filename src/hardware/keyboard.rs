//! Strict USB HID boot-keyboard interfaces only.
use super::inventory::{self, Control, Device, Driver, Identification, Input, Interface, Session};
use evdev::raw_stream::RawDevice;
use std::{collections::BTreeSet, fs, io, os::fd::AsRawFd};

pub struct Keyboard;
pub struct KeyboardSession {
    device: RawDevice,
    decoder: Decoder,
}

pub(super) fn layout(i: &Interface) -> bool {
    let Some(keys) = &i.capabilities.keys_and_buttons else {
        return false;
    };
    // Number row, all three letter rows, space, enter, backspace and modifiers.
    (2..=11)
        .chain(16..=25)
        .chain(30..=38)
        .chain(44..=50)
        .chain([14, 15, 28, 29, 42, 56, 57])
        .all(|k| keys.contains(&Control::Key(k)))
}

pub fn interface(d: &Device) -> io::Result<Option<&Interface>> {
    if d.identity.bus != Some(3) || super::RemoteDriver::reserved(d) {
        return Ok(None);
    }
    let mut candidates = d.interfaces.iter().filter(|i| layout(i));
    let Some(i) = candidates.next() else {
        return Ok(None);
    };
    if candidates.next().is_some() {
        return Err(io::Error::other("ambiguous keyboard interfaces"));
    }
    if d.function.is_some() {
        super::receiver::verify(d, super::receiver::Function::Keyboard)?;
    } else if d.interfaces.iter().any(|i| {
        i.name.as_ref().is_some_and(|s| {
            let s = s.to_lowercase();
            ["receiver", "wireless", "2.4g"]
                .iter()
                .any(|w| s.contains(w))
        })
    }) {
        return Err(io::Error::other(
            "receiver or wireless keyboard unsupported",
        ));
    }
    let c = &i.capabilities;
    if !c.relative_axes.as_ref().is_some_and(BTreeSet::is_empty)
        || !c.absolute_axes.as_ref().is_some_and(BTreeSet::is_empty)
        || !c
            .event_types
            .as_ref()
            .is_some_and(|t| t.contains(&1) && t.iter().all(|v| matches!(v, 0 | 1 | 4 | 17 | 20)))
        || !c
            .keys_and_buttons
            .as_ref()
            .unwrap()
            .iter()
            .all(|k| matches!(k, Control::Key(1..=255)))
    {
        return Err(io::Error::other(
            "mixed interface or controls outside virtual keyboard range",
        ));
    }
    let usb = i
        .sysfs
        .ancestors()
        .nth(3)
        .ok_or(io::ErrorKind::InvalidData)?;
    if usb.parent() != Some(&d.parent)
        || i.identity.bus != Some(3)
        || [
            ("bInterfaceClass", "03"),
            ("bInterfaceSubClass", "01"),
            ("bInterfaceProtocol", "01"),
        ]
        .iter()
        .any(|(file, value)| !fs::read_to_string(usb.join(file)).is_ok_and(|s| s.trim() == *value))
    {
        return Err(io::Error::other("unverified USB HID boot keyboard"));
    }
    Ok(Some(i))
}

impl Driver for Keyboard {
    const ID: &'static str = "usb-keyboard";
    type Session = KeyboardSession;
    fn supports(d: &Device) -> bool {
        matches!(interface(d), Ok(Some(_)))
    }
    fn open(d: &Device) -> io::Result<KeyboardSession> {
        let snapshot = inventory::scan()?;
        let current = snapshot
            .devices
            .iter()
            .find(|other| {
                other.identification == d.identification
                    && d.identification != Identification::Ambiguous
            })
            .ok_or(io::ErrorKind::NotFound)?;
        let i = interface(current)?.ok_or(io::ErrorKind::NotFound)?;
        let device = super::evdev_io::acquire(i)?;
        Ok(KeyboardSession {
            device,
            decoder: Decoder::default(),
        })
    }
}

#[derive(Default)]
pub struct Decoder(BTreeSet<u16>);
impl Decoder {
    pub fn decode(&mut self, kind: u16, code: u16, value: i32) -> io::Result<Option<Input>> {
        let key = Control::Key(code);
        Ok(match (kind, code, value) {
            (0, 0, _) | (4 | 17 | 20, _, _) => None,
            (1, 1..=255, 1) => self.0.insert(code).then_some(Input::Press(key)),
            (1, 1..=255, 0) => self.0.remove(&code).then_some(Input::Release(key)),
            (1, 1..=255, 2) => self.0.contains(&code).then_some(Input::Repeat(key)),
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "lost or unsupported keyboard event",
                ));
            }
        })
    }
}
impl Session for KeyboardSession {
    fn next_input(&mut self) -> io::Result<Vec<Input>> {
        let mut batch = vec![];
        let mut received = false;
        for e in self.device.fetch_events()? {
            received = true;
            if let Some(input) = self.decoder.decode(e.event_type().0, e.code(), e.value())? {
                batch.push(input);
            }
        }
        if !received {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(batch)
    }
}
impl AsRawFd for KeyboardSession {
    fn as_raw_fd(&self) -> i32 {
        self.device.as_raw_fd()
    }
}
