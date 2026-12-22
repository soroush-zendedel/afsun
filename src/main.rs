use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use evdev::raw_stream::RawDevice;

// Discovery and descriptor checks never open unrelated input devices.
fn is_remote(path: &Path) -> bool {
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

fn discover() -> io::Result<Vec<PathBuf>> {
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

enum Reader {
    Events(RawDevice),
    Reports(File),
}

impl Reader {
    fn fd(&self) -> i32 {
        match self {
            Self::Events(device) => device.as_raw_fd(),
            Self::Reports(file) => file.as_raw_fd(),
        }
    }

    fn print_ready(&mut self, path: &Path, elapsed: Duration) -> io::Result<()> {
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

fn open_remote(path: &Path) -> io::Result<Reader> {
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

fn parse_seconds(value: &str) -> Result<u64, &'static str> {
    match value.parse::<u64>() {
        Ok(seconds @ 1..=600) => Ok(seconds),
        _ => Err("capture duration must be an integer from 1 to 600 seconds"),
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.is_empty() || args == ["--help"] {
        println!(
            "afsun discover\nafsun monitor SECONDS\n\nRead-only USB 28bd:0202 diagnostics. Monitor reads all matching evdev and hidraw nodes.\nNo grabbing or output: existing shortcuts still reach applications. Maximum 600 seconds."
        );
        return Ok(());
    }
    let seconds = match args.as_slice() {
        [command] if command == "discover" => None,
        [command, seconds] if command == "monitor" => Some(parse_seconds(seconds)?),
        _ => return Err("expected: afsun discover | afsun monitor SECONDS".into()),
    };
    let nodes = discover()?;
    if nodes.is_empty() {
        return Err("no USB 28bd:0202 nodes found; connect the remote by USB".into());
    }
    for path in &nodes {
        println!("{}", path.display());
    }
    let Some(seconds) = seconds else {
        return Ok(());
    };
    // Open every interface before starting so permission failures cannot look like
    // a successful but incomplete capture.
    let mut readers = nodes
        .iter()
        .map(|path| {
            open_remote(path).map_err(|error| {
                io::Error::new(error.kind(), format!("{}: {error}", path.display()))
            })
        })
        .collect::<io::Result<Vec<_>>>()?;
    eprintln!("Capturing for {seconds}s; Ctrl-C stops. Existing remote shortcuts remain active.");
    let start = Instant::now();
    let duration = Duration::from_secs(seconds);
    while start.elapsed() < duration {
        let mut polls: Vec<_> = readers
            .iter()
            .map(|reader| libc::pollfd {
                fd: reader.fd(),
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        let timeout =
            (duration.saturating_sub(start.elapsed()).as_millis() + 1).min(i32::MAX as u128) as i32;
        // SAFETY: polls owns valid pollfd entries for descriptors held by readers;
        // its pointer and length remain valid for the duration of this call.
        let ready = unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as libc::nfds_t, timeout) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error.into());
        }
        for ((reader, path), poll) in readers.iter_mut().zip(&nodes).zip(polls) {
            if poll.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                return Err(
                    format!("{}: device disconnected or polling failed", path.display()).into(),
                );
            }
            if poll.revents & libc::POLLIN != 0 {
                match reader.print_ready(path, start.elapsed()) {
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => (),
                    result => result?,
                }
            }
        }
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("afsun: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_duration_is_bounded() {
        assert_eq!(parse_seconds("1"), Ok(1));
        assert_eq!(parse_seconds("600"), Ok(600));
        for invalid in ["0", "601", "-1", "abc", "18446744073709551616"] {
            assert!(parse_seconds(invalid).is_err());
        }
    }

    #[test]
    fn unrelated_sysfs_path_is_rejected() {
        assert!(!is_remote(Path::new("/sys/devices/virtual")));
        assert!(!is_remote(Path::new("/does-not-exist")));
    }
}
