//! Metadata-only discovery. No device nodes are opened here.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::{fs, io, time::Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub bus: Option<u16>,
    pub vendor: Option<u16>,
    pub product: Option<u16>,
    pub serial: Option<String>,
    pub physical_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Evidence {
    /// A current Linux HID observation. Enrollment also requires driver verification.
    BluetoothObservation(String),
    Serial(String),
    Location(String),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct DeviceId {
    pub function: Option<super::receiver::Function>,
    pub bus: u16,
    pub vendor: u16,
    pub product: u16,
    pub evidence: Evidence,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Identification {
    Candidate(DeviceId),
    Ambiguous,
}

#[derive(Debug)]
pub struct Device {
    pub function: Option<super::receiver::Function>,
    pub parent: PathBuf,
    pub identity: Identity,
    pub identification: Identification,
    pub interfaces: Vec<Interface>,
}

#[derive(Debug)]
pub struct Interface {
    /// Snapshot only. Drivers may inspect ancestors for protocol metadata.
    pub sysfs: PathBuf,
    pub node: PathBuf,
    pub name: Option<String>,
    pub identity: Identity,
    pub capabilities: Capabilities,
}

/// Linux input codes. None means unavailable, an empty set means absent.
#[derive(Debug)]
pub struct Capabilities {
    pub event_types: Option<BTreeSet<u16>>,
    pub keys_and_buttons: Option<BTreeSet<Control>>,
    pub relative_axes: Option<BTreeSet<u16>>,
    pub absolute_axes: Option<BTreeSet<u16>>,
}

impl Capabilities {
    pub fn wheels(&self) -> Option<BTreeSet<Control>> {
        Some(
            self.relative_axes
                .as_ref()?
                .iter()
                .filter_map(|axis| match axis {
                    6 | 12 => Some(Control::HorizontalWheel),
                    7 => Some(Control::Dial),
                    8 | 11 => Some(Control::Wheel),
                    _ => None,
                })
                .collect(),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Control {
    Key(u16),
    Button(u16),
    Wheel,
    HorizontalWheel,
    Dial,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Pointer {
    Motion {
        axis: u16,
        delta: i32,
    },
    Button {
        code: u16,
        down: bool,
    },
    Wheel {
        code: u16,
        value: i32,
        us: u64,
        fine_axis: bool,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Input {
    PointerFrame(Vec<Pointer>),
    Repeat(Control),
    Press(Control),
    Release(Control),
    Turn(Control, i32),
    /// Dial turn timestamped when a queued transport report was received.
    TurnAt(Control, i32, Instant),
}

/// Verification must be metadata-only. Open must revalidate the selected
/// interfaces. Dropping the session must release any acquired hardware.
pub trait Driver {
    const ID: &'static str;
    type Session: Session;
    fn supports(device: &Device) -> bool;
    fn open(device: &Device) -> io::Result<Self::Session>;
}

pub trait Session {
    /// Return an error on disconnect or lost state so callers release output.
    /// One acquisition batch in source order, possibly empty.
    fn next_input(&mut self) -> io::Result<Vec<Input>>;
}

#[derive(Debug, Default)]
pub struct Inventory {
    pub devices: Vec<Device>,
    pub issues: Vec<(PathBuf, io::ErrorKind)>,
}

pub fn scan() -> io::Result<Inventory> {
    scan_sysfs(Path::new("/sys"))
}

fn event_name(name: &str) -> bool {
    name.strip_prefix("event")
        .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}

/// Read a Linux sysfs mount or an offline equivalent.
pub fn scan_sysfs(root: &Path) -> io::Result<Inventory> {
    let root = root.canonicalize()?;
    let class = &root.join("class/input");
    let mut inventory = Inventory::default();
    let mut groups = BTreeMap::<(PathBuf, bool), Vec<Interface>>::new();
    for entry in fs::read_dir(class)? {
        let Some(entry) = inventory.record(class, entry) else {
            continue;
        };
        let name = entry.file_name();
        if !event_name(&name.to_string_lossy()) {
            continue;
        }
        let link = entry.path().join("device");
        let Some(dir) = inventory.record(&link, link.canonicalize()) else {
            continue;
        };
        if !dir.starts_with(&root) || !dir.is_dir() {
            inventory.issues.push((link, io::ErrorKind::InvalidData));
            continue;
        }
        let identity = Identity {
            bus: inventory.hex(&dir, "id/bustype"),
            vendor: inventory.hex(&dir, "id/vendor"),
            product: inventory.hex(&dir, "id/product"),
            serial: inventory.attribute(&dir, "uniq"),
            physical_path: inventory.attribute(&dir, "phys"),
        };
        let parent = inventory.parent(&root, &dir, identity.bus);
        let interface = Interface {
            sysfs: dir.clone(),
            node: Path::new("/dev/input").join(name),
            name: inventory.attribute(&dir, "name"),
            identity,
            capabilities: inventory.capabilities(&dir),
        };
        if inventory.record(&link, link.canonicalize()).as_ref() == Some(&dir) {
            groups.entry(parent).or_default().push(interface);
        }
    }
    for ((parent, usb), mut interfaces) in groups {
        interfaces.sort_by(|a, b| a.node.cmp(&b.node));
        let mut identity = shared_identity(&interfaces);
        if usb {
            identity.vendor = inventory.hex(&parent, "idVendor");
            identity.product = inventory.hex(&parent, "idProduct");
            if let Some(serial) = inventory.optional(&parent.join("serial")) {
                identity.serial = Some(serial);
            }
        }
        if identity.bus == Some(5) {
            // The input physical path may be the local adapter address.
            identity.physical_path = None;
            let info = inventory
                .optional(&parent.join("uevent"))
                .unwrap_or_default();
            let uniq = info.lines().find_map(|s| s.strip_prefix("HID_UNIQ="));
            identity.serial = identity
                .serial
                .filter(|s| {
                    uniq.is_some_and(|u| u.eq_ignore_ascii_case(s))
                        && (!s.contains(':')
                            || (s.len() == 17
                                && s.split(':').count() == 6
                                && s.split(':').all(|v| {
                                    v.len() == 2 && v.bytes().all(|b| b.is_ascii_hexdigit())
                                })))
                        && reliable_serial(s)
                        && !s.eq_ignore_ascii_case("ff:ff:ff:ff:ff:ff")
                })
                .map(|s| {
                    if s.contains(':') {
                        s.to_ascii_lowercase()
                    } else {
                        s
                    }
                });
        }
        for (function, interfaces) in super::receiver::functions(&identity, interfaces) {
            let identification =
                identity
                    .candidate()
                    .map_or(Identification::Ambiguous, |mut id| {
                        id.function = function;
                        Identification::Candidate(id)
                    });
            inventory.devices.push(Device {
                function,
                parent: parent.clone(),
                identity: identity.clone(),
                identification,
                interfaces,
            });
        }
    }
    // A duplicate physical identity invalidates every function, even when
    // one receiver is only partly enumerated.
    let mut parents = BTreeMap::<_, BTreeSet<_>>::new();
    for device in &inventory.devices {
        if let Some(id) = device.identity.candidate() {
            parents.entry(id).or_default().insert(device.parent.clone());
        }
    }
    for device in &mut inventory.devices {
        if let Some(id) = device.identity.candidate()
            && parents[&id].len() > 1
        {
            device.identification = Identification::Ambiguous;
        }
    }
    Ok(inventory)
}

pub fn reliable_serial(serial: &str) -> bool {
    !serial.trim().is_empty()
        && serial.len() <= 512
        && !serial.chars().any(char::is_control)
        && serial.chars().any(|c| !matches!(c, '0' | ':' | '-' | ' '))
        && !matches!(
            serial.to_ascii_lowercase().as_str(),
            "unknown" | "none" | "default" | "n/a"
        )
}

pub fn usable_location(path: &str) -> bool {
    reliable_serial(path)
        && !path.starts_with("/dev/")
        && !path.split('/').any(|part| {
            ["event", "hidraw"].iter().any(|prefix| {
                part.strip_prefix(prefix)
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })
        })
}

impl Identity {
    pub fn candidate(&self) -> Option<DeviceId> {
        let evidence = self
            .serial
            .clone()
            .filter(|s| reliable_serial(s))
            .map(|s| {
                if self.bus == Some(5) {
                    Evidence::BluetoothObservation(s)
                } else {
                    Evidence::Serial(s)
                }
            })
            .or_else(|| {
                self.physical_path
                    .clone()
                    .filter(|_| self.bus != Some(5))
                    .filter(|s| usable_location(s))
                    .map(Evidence::Location)
            })?;
        Some(DeviceId {
            function: None,
            bus: self.bus?,
            vendor: self.vendor?,
            product: self.product?,
            evidence,
        })
    }
}

// USB HID phys strings often end with an interface-specific /inputN.
fn location(id: &Identity) -> Option<String> {
    let path = id.physical_path.as_deref()?;
    if id.bus == Some(3)
        && let Some((base, suffix)) = path.rsplit_once("/input")
        && !base.is_empty()
        && suffix.parse::<u32>().is_ok()
    {
        return Some(base.to_owned());
    }
    Some(path.to_owned())
}

fn shared_identity(interfaces: &[Interface]) -> Identity {
    let mut common = interfaces[0].identity.clone();
    common.physical_path = location(&common);
    for interface in interfaces {
        let id = &interface.identity;
        if common.bus != id.bus {
            common.bus = None;
        }
        if common.vendor != id.vendor {
            common.vendor = None;
        }
        if common.product != id.product {
            common.product = None;
        }
        if common.serial != id.serial {
            common.serial = None;
        }
        if common.physical_path != location(id) {
            common.physical_path = None;
        }
    }
    common
}

impl Inventory {
    fn record<T>(&mut self, path: &Path, result: io::Result<T>) -> Option<T> {
        result
            .map_err(|err| self.issues.push((path.to_owned(), err.kind())))
            .ok()
    }

    fn optional(&mut self, path: &Path) -> Option<String> {
        match fs::read_to_string(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            result => self
                .record(path, result)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty()),
        }
    }

    fn attribute(&mut self, dir: &Path, name: &str) -> Option<String> {
        let path = dir.join(name);
        self.record(&path, fs::read_to_string(&path))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    }

    fn hex(&mut self, dir: &Path, name: &str) -> Option<u16> {
        let value = self.attribute(dir, name)?;
        self.record(
            &dir.join(name),
            u16::from_str_radix(&value, 16).map_err(|_| io::ErrorKind::InvalidData.into()),
        )
    }

    fn parent(&mut self, root: &Path, dir: &Path, bus: Option<u16>) -> (PathBuf, bool) {
        let mut hid = None;
        for ancestor in dir
            .ancestors()
            .skip(1)
            .take_while(|p| p.starts_with(root) && *p != root)
        {
            let Some(info) = self.optional(&ancestor.join("uevent")) else {
                continue;
            };
            if info.lines().any(|line| line == "DEVTYPE=usb_device") {
                if bus == Some(3) {
                    return (ancestor.to_owned(), true);
                }
                break;
            }
            // The USB interface belongs to its immediate parent. Never
            // walk past a missing device record to an upstream hub.
            if info.lines().any(|line| line == "DEVTYPE=usb_interface") {
                if bus == Some(3)
                    && let Some(device) = ancestor.parent()
                {
                    return (device.to_owned(), true);
                }
                break;
            }
            if info.lines().any(|line| line.starts_with("HID_ID=")) {
                hid.get_or_insert(ancestor);
            }
        }
        (hid.unwrap_or(dir).to_owned(), false)
    }

    fn bitmap(&mut self, dir: &Path, name: &str) -> Option<BTreeSet<u16>> {
        let value = self.attribute(dir, name)?;
        self.record(
            &dir.join(name),
            parse_bitmap(&value).ok_or(io::ErrorKind::InvalidData.into()),
        )
    }

    fn capabilities(&mut self, dir: &Path) -> Capabilities {
        let event_types = self.bitmap(dir, "capabilities/ev");
        let relative_axes = self.bitmap(dir, "capabilities/rel");
        let absolute_axes = self.bitmap(dir, "capabilities/abs");
        let keys_and_buttons = self.bitmap(dir, "capabilities/key").map(|keys| {
            keys.into_iter()
                .map(|code| match code {
                    0x100..=0x15f | 0x220..=0x223 | 0x2c0..=0x2ff => Control::Button(code),
                    _ => Control::Key(code),
                })
                .collect()
        });
        Capabilities {
            event_types,
            keys_and_buttons,
            relative_axes,
            absolute_axes,
        }
    }
}

fn parse_bitmap(value: &str) -> Option<BTreeSet<u16>> {
    let mut codes = BTreeSet::new();
    for (index, word) in value.split_ascii_whitespace().rev().enumerate() {
        let mut bits = usize::from_str_radix(word, 16).ok()?;
        while bits != 0 {
            codes.insert(
                u16::try_from(index * usize::BITS as usize + bits.trailing_zeros() as usize)
                    .ok()?,
            );
            bits &= bits - 1;
        }
    }
    Some(codes)
}
