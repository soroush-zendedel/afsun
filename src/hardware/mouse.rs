//! Isolated USB HID pointer acquisition. Never opens sibling interfaces.
use super::inventory::{
    self, Control, Device, Driver, Identification, Input, Interface, Pointer, Session,
};
use evdev::raw_stream::RawDevice;
use std::{collections::BTreeSet, fs, io, os::fd::AsRawFd, time::UNIX_EPOCH};

pub struct Mouse;
pub struct MouseSession {
    device: RawDevice,
    decoder: Decoder,
}

pub fn interface(d: &Device) -> io::Result<Option<&Interface>> {
    if d.identity.bus != Some(3)
        || super::RemoteDriver::reserved(d)
        || d.parent.starts_with("/sys/devices/virtual")
    {
        return Ok(None);
    }
    let mut pointers = d.interfaces.iter().filter(|i| {
        i.capabilities
            .relative_axes
            .as_ref()
            .is_some_and(|axes| axes.contains(&0) && axes.contains(&1))
            && i.capabilities
                .keys_and_buttons
                .as_ref()
                .is_some_and(|k| k.contains(&Control::Button(272)))
    });
    let Some(i) = pointers.next() else {
        return Ok(None);
    };
    if pointers.next().is_some() {
        return Err(io::Error::other("ambiguous mouse interfaces"));
    }
    if d.function.is_some() {
        super::receiver::verify(d, super::receiver::Function::Mouse)?;
    } else if d.interfaces.iter().any(|i| {
        i.name.as_ref().is_some_and(|name| {
            let name = name.to_lowercase();
            [
                "receiver", "wireless", "2.4g", "tablet", "stylus", "touchpad", "afsun ",
            ]
            .iter()
            .any(|word| name.contains(word))
        })
    }) {
        return Err(io::Error::other(
            "receiver, virtual or tablet device unsupported",
        ));
    }
    let c = &i.capabilities;
    if !c.absolute_axes.as_ref().is_some_and(BTreeSet::is_empty)
        || !c
            .relative_axes
            .as_ref()
            .unwrap()
            .iter()
            .all(|v| matches!(v, 0 | 1 | 6 | 8 | 11 | 12))
        || !c
            .keys_and_buttons
            .as_ref()
            .unwrap()
            .iter()
            .all(|v| matches!(v, Control::Button(272..=279)))
        || !c.event_types.as_ref().is_some_and(|t| {
            t.contains(&1) && t.contains(&2) && t.iter().all(|v| matches!(v, 0 | 1 | 2 | 4))
        })
    {
        return Err(io::Error::other(
            "mixed mouse interface or unsupported pointer controls",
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
            ("bInterfaceProtocol", "02"),
        ]
        .iter()
        .any(|(file, value)| !fs::read_to_string(usb.join(file)).is_ok_and(|s| s.trim() == *value))
    {
        return Err(io::Error::other("unverified USB HID mouse protocol"));
    }
    Ok(Some(i))
}

impl Driver for Mouse {
    const ID: &'static str = "usb-mouse";
    type Session = MouseSession;
    fn supports(d: &Device) -> bool {
        matches!(interface(d), Ok(Some(_))) && matches!(super::keyboard::interface(d), Ok(None))
    }
    fn open(d: &Device) -> io::Result<MouseSession> {
        let snapshot = inventory::scan()?;
        let current = snapshot
            .devices
            .iter()
            .find(|other| {
                other.identification == d.identification
                    && d.identification != Identification::Ambiguous
            })
            .ok_or(io::ErrorKind::NotFound)?;
        if super::driver(current)? != Self::ID {
            return Err(io::Error::other("mouse driver changed"));
        }
        let i = interface(current)?.ok_or(io::ErrorKind::NotFound)?;
        Ok(MouseSession {
            device: super::evdev_io::acquire(i)?,
            decoder: Decoder::for_axes(i.capabilities.relative_axes.as_ref().unwrap()),
        })
    }
}

#[derive(Default)]
pub struct Decoder {
    frame: Vec<Pointer>,
    fine: [bool; 2],
    held: BTreeSet<u16>,
}
impl Decoder {
    pub fn for_axes(axes: &BTreeSet<u16>) -> Self {
        Self {
            fine: [axes.contains(&11), axes.contains(&12)],
            ..Self::default()
        }
    }
    pub fn decode(
        &mut self,
        kind: u16,
        code: u16,
        value: i32,
        us: u64,
    ) -> io::Result<Option<Input>> {
        if self.frame.len() > 1024 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        match (kind, code, value) {
            (0, 0, _) => return Ok(Some(Input::PointerFrame(std::mem::take(&mut self.frame)))),
            (4, 4, _) => (),
            (2, 0 | 1, _) => self.frame.push(Pointer::Motion {
                axis: code,
                delta: value,
            }),
            (2, 6 | 8 | 11 | 12, _) if value != 0 => {
                // Bound the number of discrete actions one malformed event can request.
                if value.unsigned_abs() > if code >= 11 { 120 * 256 } else { 256 } {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                self.frame.push(Pointer::Wheel {
                    code,
                    value,
                    us,
                    fine_axis: self.fine[usize::from(matches!(code, 6 | 12))],
                })
            }
            (2, 6 | 8 | 11 | 12, 0) => (),
            (1, 272..=279, 0 | 1) => {
                let down = value == 1;
                let changed = if down {
                    self.held.insert(code)
                } else {
                    self.held.remove(&code)
                };
                if changed {
                    self.frame.push(Pointer::Button { code, down });
                }
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "lost or unsupported pointer event",
                ));
            }
        }
        Ok(None)
    }
}
impl Session for MouseSession {
    fn next_input(&mut self) -> io::Result<Vec<Input>> {
        let mut batch = vec![];
        let mut received = false;
        for e in self.device.fetch_events()? {
            received = true;
            let us = e
                .timestamp()
                .duration_since(UNIX_EPOCH)
                .map_err(io::Error::other)?
                .as_micros() as u64;
            if let Some(frame) = self
                .decoder
                .decode(e.event_type().0, e.code(), e.value(), us)?
            {
                batch.push(frame);
            }
        }
        if !received {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(batch)
    }
}
impl AsRawFd for MouseSession {
    fn as_raw_fd(&self) -> i32 {
        self.device.as_raw_fd()
    }
}
