use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use evdev::raw_stream::RawDevice;

// Discovery and descriptor checks never open unrelated input devices.
pub fn is_remote(path: &Path) -> bool {
    let Ok(path) = path.canonicalize() else {
        return false;
    };
    path.ancestors().any(|ancestor| {
        fs::read_to_string(ancestor.join("uevent"))
            .map(|s| {
                s.lines()
                    .any(|line| line.eq_ignore_ascii_case("HID_ID=0003:000028BD:00000202"))
            })
            .unwrap_or(false)
    })
}

pub fn discover() -> io::Result<Vec<PathBuf>> {
    let mut nodes = Vec::new();
    for (class, prefix, directory) in [
        ("/sys/class/input", "event", "/dev/input"),
        ("/sys/class/hidraw", "hidraw", "/dev"),
    ] {
        for entry in fs::read_dir(class)? {
            let entry = entry?;
            let name = entry.file_name();
            if name.to_string_lossy().starts_with(prefix) && is_remote(&entry.path()) {
                nodes.push(Path::new(directory).join(name));
            }
        }
    }
    nodes.sort();
    Ok(nodes)
}

pub enum Reader {
    Events(RawDevice),
    Reports(File),
}

impl Reader {
    pub fn fd(&self) -> i32 {
        match self {
            Self::Events(device) => device.as_raw_fd(),
            Self::Reports(file) => file.as_raw_fd(),
        }
    }

    pub fn print_ready(&mut self, path: &Path, elapsed: Duration) -> io::Result<()> {
        match self {
            Self::Events(device) => {
                for event in device.fetch_events()? {
                    println!("{:.3} {} {event:?}", elapsed.as_secs_f64(), path.display());
                }
            }
            Self::Reports(file) => {
                let mut buffer = [0; 4096];
                let size = file.read(&mut buffer)?;
                if size == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "device disconnected",
                    ));
                }
                let hex = buffer[..size]
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                println!("{:.3} {} {hex}", elapsed.as_secs_f64(), path.display());
            }
        }
        Ok(())
    }
}

pub fn open_remote(path: &Path) -> io::Result<Reader> {
    // Read-only, nonblocking: never grab, write reports, or change device state.
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    let id = file.metadata()?.rdev();
    let sysfs = PathBuf::from(format!(
        "/sys/dev/char/{}:{}",
        libc::major(id),
        libc::minor(id)
    ));
    if !is_remote(&sysfs) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "opened device is not USB 28bd:0202",
        ));
    }
    if path.starts_with("/dev/input") {
        Ok(Reader::Events(RawDevice::from_fd(OwnedFd::from(file))?))
    } else {
        Ok(Reader::Reports(file))
    }
}

use crate::Result as AppResult;
use evdev::KeyCode;
use std::collections::BTreeSet;

fn sys_path(fd: &impl AsRawFd) -> io::Result<PathBuf> {
    let id = fs::metadata(format!("/proc/self/fd/{}", fd.as_raw_fd()))?.rdev();
    fs::canonicalize(format!(
        "/sys/dev/char/{}:{}",
        libc::major(id),
        libc::minor(id)
    ))
}

pub fn raw_node(hid: &Path) -> AppResult<PathBuf> {
    let entries = fs::read_dir(hid.join("hidraw"))?.collect::<io::Result<Vec<_>>>()?;
    if entries.len() != 1 {
        return Err("expected one matching hidraw interface".into());
    }
    Ok(Path::new("/dev").join(entries[0].file_name()))
}

fn require_idle(keys: &RawDevice) -> AppResult<()> {
    let held: Vec<_> = keys.get_key_state()?.iter().collect();
    if !held.is_empty() {
        return Err(format!("remote still reports {held:?} held. Release the controls or reconnect the remote, then retry.").into());
    }
    Ok(())
}

pub struct Remote {
    _grab: RawDevice,
    raw: File,
}
pub fn remote_nodes() -> AppResult<Vec<(PathBuf, PathBuf)>> {
    let descriptor = include_str!("../../docs/hardware/descriptors/usb-0.hex")
        .split_whitespace()
        .map(|x| u8::from_str_radix(x, 16))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut nodes = vec![];
    for path in discover()? {
        if !path.starts_with("/dev/input") {
            continue;
        }
        let node = Path::new("/sys/class/input")
            .join(path.file_name().unwrap())
            .canonicalize()?;
        let Some(hid) = node.ancestors().nth(3) else {
            continue;
        };
        if fs::read(hid.join("report_descriptor"))? == descriptor
            && fs::read_to_string(node.join("device/capabilities/key"))?
                .split_whitespace()
                .last()
                .and_then(|word| u64::from_str_radix(word, 16).ok())
                .is_some_and(|bits| bits & (1u64 << KeyCode::KEY_Z.0) != 0)
        {
            nodes.push((path, hid.to_owned()));
        }
    }
    Ok(nodes)
}
impl Remote {
    pub fn connect() -> AppResult<Option<Self>> {
        let mut nodes = remote_nodes()?;
        if nodes.is_empty() {
            return Ok(None);
        }
        if nodes.len() != 1 {
            return Err("ambiguous remote keyboard interface".into());
        }
        let (path, hid) = nodes.pop().unwrap();
        let Reader::Events(mut keys) = open_remote(&path)? else {
            unreachable!()
        };
        if !sys_path(&keys)?.starts_with(&hid)
            || !keys
                .supported_keys()
                .is_some_and(|s| s.contains(KeyCode::KEY_Z))
        {
            return Err("unexpected remote node".into());
        }
        let raw_path = raw_node(&hid)?;
        require_idle(&keys)?;
        keys.grab()?;
        require_idle(&keys)?;
        let Reader::Reports(raw) = open_remote(&raw_path)? else {
            unreachable!()
        };
        if !sys_path(&raw)?.starts_with(&hid) {
            return Err("device changed".into());
        }
        Ok(Some(Self { _grab: keys, raw }))
    }
    pub fn fd(&self) -> i32 {
        self.raw.as_raw_fd()
    }
    pub fn read(&mut self) -> io::Result<Vec<u8>> {
        let mut b = [0; 64];
        let n = self.raw.read(&mut b)?;
        if n == 0 {
            return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
        }
        Ok(b[..n].to_vec())
    }
}

#[derive(Default)]
pub struct Decoder {
    held: BTreeSet<&'static str>,
}
impl Decoder {
    // Neutral snapshots are indistinguishable from ordinary key releases.
    pub fn decode(&mut self, b: &[u8]) -> AppResult<Vec<(&'static str, bool)>> {
        if b.first() != Some(&6) {
            return Ok(vec![]);
        }
        if b.len() != 8 {
            return Err("invalid keyboard report length".into());
        }
        let mut next = BTreeSet::new();
        let mut changes = vec![];
        let mut remaining = b[1];
        let mut turn = None;
        for &usage in &b[2..] {
            let (key, mask) = match usage {
                0 => continue,
                0x1d if b[1] & 3 == 3 => ("K9", 3),
                0x1d => ("K1", 1),
                0x12 => ("K3", 1),
                0x2c => ("K4", 0),
                0x11 => ("K6", 1),
                0x3e => ("K8", 0),
                0x16 => ("K10", 1),
                0x56 | 0x57 if b[1] & 1 != 0 => {
                    remaining &= !1;
                    turn = Some(if usage == 0x57 { "+" } else { "-" });
                    continue;
                }
                _ => continue,
            };
            if b[1] & mask == mask {
                next.insert(key);
                remaining &= !mask;
            }
        }
        for (bit, key) in [(1, "K5"), (2, "K2"), (4, "K7")] {
            if remaining & bit != 0 {
                next.insert(key);
            }
        }
        for &key in self.held.difference(&next) {
            changes.push((key, false))
        }
        for &key in next.difference(&self.held) {
            changes.push((key, true))
        }
        self.held = next;
        if let Some(key) = turn {
            changes.push((key, true))
        }
        Ok(changes)
    }
}

/// Keep every grab alive together. A failed check drops all open descriptors.
pub fn test_interfaces() -> AppResult<Vec<(PathBuf, Reader)>> {
    let nodes = remote_nodes()?;
    let [(_, hid)] = nodes.as_slice() else {
        return Err("connect exactly one supported USB remote".into());
    };
    let usb = hid.ancestors().nth(2).ok_or("missing USB parent")?;
    let mut readers = Vec::new();
    let mut events = 0;
    let mut reports = 0;
    for path in discover()? {
        let reader = open_remote(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let actual = match &reader {
            Reader::Events(d) => {
                events += 1;
                sys_path(d)?
            }
            Reader::Reports(f) => {
                reports += 1;
                sys_path(f)?
            }
        };
        if !actual.starts_with(usb) {
            return Err("multiple or changed USB remotes".into());
        }
        readers.push((path, reader));
    }
    if (events, reports) != (3, 3) {
        return Err("expected three evdev and three raw nodes on the verified remote".into());
    }
    for (path, reader) in &mut readers {
        if let Reader::Events(d) = reader {
            d.grab().map_err(|e| {
                format!(
                    "cannot grab {}: {e}. Stop any live remapper first.",
                    path.display()
                )
            })?;
            if d.get_key_state()?.iter().next().is_some() {
                return Err("release all remote buttons before testing".into());
            }
        }
    }
    Ok(readers)
}
