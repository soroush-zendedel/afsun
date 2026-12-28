//! Observed USB topology, not a radio protocol or paired peripheral ID.
use super::inventory::{Control, Device, Identity, Interface};
use std::{collections::BTreeMap, fs, io};
pub const MODEL: &str = "0003-062a-4101";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Function {
    Keyboard,
    Mouse,
    Other,
}
impl Function {
    pub fn suffix(self) -> &'static str {
        match self {
            Self::Keyboard => "-00-keyboard",
            Self::Mouse => "-01-mouse",
            Self::Other => "-unmanaged",
        }
    }
}
pub fn mosart(id: &Identity) -> bool {
    (id.bus, id.vendor, id.product) == (Some(3), Some(0x062a), Some(0x4101))
}

pub fn functions(
    id: &Identity,
    interfaces: Vec<Interface>,
) -> BTreeMap<Option<Function>, Vec<Interface>> {
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for i in interfaces {
        let role = mosart(id).then(|| {
            let c = &i.capabilities;
            if c.keys_and_buttons
                .as_ref()
                .is_some_and(|k| k.contains(&Control::Button(272)))
            {
                Function::Mouse
            } else if super::keyboard::layout(&i) {
                Function::Keyboard
            } else {
                Function::Other
            }
        });
        groups.entry(role).or_default().push(i);
    }
    groups
}

pub fn verify(d: &Device, role: Function) -> io::Result<()> {
    if d.function != Some(role) || d.interfaces.len() != 1 || !mosart(&d.identity) {
        return Err(io::Error::other("ambiguous receiver function"));
    }
    let i = &d.interfaces[0];
    let (number, hex) = match role {
        Function::Keyboard => (
            "00",
            include_str!("../../docs/hardware/descriptors/mosart-00.hex"),
        ),
        Function::Mouse => (
            "01",
            include_str!("../../docs/hardware/descriptors/mosart-01.hex"),
        ),
        _ => return Err(io::ErrorKind::Unsupported.into()),
    };
    let hid = i
        .sysfs
        .ancestors()
        .nth(2)
        .ok_or(io::ErrorKind::InvalidData)?;
    let usb = hid.parent().ok_or(io::ErrorKind::InvalidData)?;
    if usb.parent() != Some(&d.parent)
        || !mosart(&i.identity)
        || fs::read_to_string(usb.join("bInterfaceNumber"))?.trim() != number
        || !fs::read_to_string(hid.join("uevent"))?
            .lines()
            .any(|l| l.eq_ignore_ascii_case("HID_ID=0003:0000062A:00004101"))
        || !super::matches_descriptor(hid, hex)?
    {
        return Err(io::Error::other("unverified MOSART HID interface"));
    }
    Ok(())
}
