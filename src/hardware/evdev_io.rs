use super::inventory::{Control, Interface};
use evdev::raw_stream::RawDevice;
use std::{
    collections::BTreeSet,
    fs, io,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
};

pub fn exclusive(device: &mut RawDevice) -> io::Result<()> {
    grab_result(device.grab())
}

fn grab_result(result: io::Result<()>) -> io::Result<()> {
    result.map_err(|e| {
        if e.raw_os_error() == Some(libc::EBUSY) {
            io::Error::new(
                io::ErrorKind::ResourceBusy,
                "interface already grabbed; stop the other live session",
            )
        } else {
            e
        }
    })
}

pub(super) fn acquire(i: &Interface) -> io::Result<RawDevice> {
    acquire_on_bus(i, 3)
}

pub(super) fn acquire_on_bus(i: &Interface, bus: u16) -> io::Result<RawDevice> {
    let mut device = open_verified(i, bus)?;
    let idle = |d: &RawDevice| -> io::Result<()> {
        if d.get_key_state()?.iter().next().is_some() {
            return Err(io::Error::other("release all keys before input grab"));
        }
        Ok(())
    };
    idle(&device)?;
    exclusive(&mut device)?;
    idle(&device)?;
    match device.fetch_events() {
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
        Err(e) => return Err(e),
        Ok(_) => return Err(io::Error::other("input busy during grab")),
    }
    Ok(device)
}

/// Open one already identified input interface for diagnostics without
/// acquiring an exclusive grab. Callers must pass an interface from the
/// verified selected device, never an arbitrary event path.
pub(super) fn observe_on_bus(i: &Interface, bus: u16) -> io::Result<RawDevice> {
    open_verified(i, bus)
}

fn open_verified(i: &Interface, bus: u16) -> io::Result<RawDevice> {
    let path = |m: fs::Metadata| {
        fs::canonicalize(format!(
            "/sys/dev/char/{}:{}",
            libc::major(m.rdev()),
            libc::minor(m.rdev())
        ))
    };
    let expected = i.sysfs.join(i.node.file_name().unwrap());
    if path(fs::metadata(&i.node)?)? != expected {
        return Err(io::Error::other("input changed"));
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(&i.node)?;
    if path(file.metadata()?)? != expected {
        return Err(io::Error::other("input changed"));
    }
    let device = RawDevice::from_fd(file.into())?;
    let id = device.input_id();
    let keys = device
        .supported_keys()
        .ok_or(io::ErrorKind::InvalidData)?
        .iter()
        .map(|k| {
            if k.0 < 256 {
                Control::Key(k.0)
            } else {
                Control::Button(k.0)
            }
        })
        .collect::<BTreeSet<_>>();
    let types = device
        .supported_events()
        .iter()
        .map(|t| t.0)
        .collect::<BTreeSet<_>>();
    if id.bus_type().0 != bus
        || i.identity.bus != Some(bus)
        || Some(id.vendor()) != i.identity.vendor
        || Some(id.product()) != i.identity.product
        || Some(&keys) != i.capabilities.keys_and_buttons.as_ref()
        || Some(&types) != i.capabilities.event_types.as_ref()
        || device.unique_name().filter(|s| !s.is_empty()) != i.identity.serial.as_deref()
        || device.physical_path().filter(|p| !p.is_empty()) != i.identity.physical_path.as_deref()
    {
        return Err(io::Error::other("input verification failed"));
    }
    let axes = device
        .supported_relative_axes()
        .map(|r| r.iter().map(|v| v.0).collect::<BTreeSet<_>>())
        .unwrap_or_default();
    if Some(&axes) != i.capabilities.relative_axes.as_ref() {
        return Err(io::Error::other("relative axes changed"));
    }
    Ok(device)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exclusive_grab_conflict_does_not_fall_back_to_ungrabbed_reading() {
        let err = grab_result(Err(io::Error::from_raw_os_error(libc::EBUSY))).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::ResourceBusy);
        assert!(err.to_string().contains("already grabbed"));
        assert_eq!(
            grab_result(Err(io::ErrorKind::PermissionDenied.into()))
                .unwrap_err()
                .kind(),
            io::ErrorKind::PermissionDenied
        );
    }
}
