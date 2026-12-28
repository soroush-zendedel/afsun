use super::{RemoteDriver, inventory};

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
    discover_at(Path::new("/sys"))
}

pub fn discover_at(root: &Path) -> io::Result<Vec<PathBuf>> {
    // Diagnostics include every matching interface, even unsupported reports.
    let mut nodes = Vec::new();
    for device in inventory::scan_sysfs(root)?.devices {
        for interface in device.interfaces {
            if is_remote(&interface.sysfs) {
                nodes.push(interface.node);
            }
        }
    }
    for (node, parent) in raw_nodes(root) {
        if is_remote(&parent) {
            nodes.push(node);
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

pub(crate) fn sys_path(fd: &impl AsRawFd) -> io::Result<PathBuf> {
    let id = fs::metadata(format!("/proc/self/fd/{}", fd.as_raw_fd()))?.rdev();
    fs::canonicalize(format!(
        "/sys/dev/char/{}:{}",
        libc::major(id),
        libc::minor(id)
    ))
}

pub fn raw_node(hid: &Path) -> io::Result<PathBuf> {
    let entries = fs::read_dir(hid.join("hidraw"))?.collect::<io::Result<Vec<_>>>()?;
    if entries.len() != 1 {
        return Err(io::Error::other("expected one matching hidraw interface"));
    }
    Ok(Path::new("/dev").join(entries[0].file_name()))
}

/// Keep every grab alive together. A failed check drops all open descriptors.
pub fn test_interfaces() -> AppResult<Vec<(PathBuf, Reader)>> {
    let (_, hid) =
        RemoteDriver::unique_nodes()?.ok_or("connect exactly one supported USB remote")?;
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

pub fn raw_nodes(root: &Path) -> Vec<(PathBuf, PathBuf)> {
    let mut nodes = vec![];
    for entry in fs::read_dir(root.join("class/hidraw"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let Ok(parent) = entry.path().join("device").canonicalize() else {
            continue;
        };
        if entry.file_name().to_string_lossy().starts_with("hidraw") {
            nodes.push((Path::new("/dev").join(entry.file_name()), parent));
        }
    }
    nodes.sort();
    nodes
}
