//! Verified Bluetooth Shortcut Remote acquisition shared by diagnostics and managed sessions.
use super::{
    Decoder,
    inventory::{self, Control, Device, Identification, Interface, Inventory},
    raw_node,
    remote::linux::sys_path,
};
use std::{
    fs,
    io::{self, Read, Write},
    os::fd::AsRawFd,
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    sync::mpsc::{TrySendError, sync_channel},
    time::{Duration, Instant},
};

pub fn probe(d: &Device) -> io::Result<PathBuf> {
    keyboard(d)?;
    raw_node(&d.parent)
}

pub fn valid_address(s: &str) -> bool {
    s.len() == 17
        && s.split(':').count() == 6
        && s.split(':').all(|v| {
            v.len() == 2
                && v.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
        && !matches!(s, "00:00:00:00:00:00" | "ff:ff:ff:ff:ff:ff")
}

pub(super) fn keyboard(d: &Device) -> io::Result<&Interface> {
    let id = &d.identity;
    if (id.bus, id.vendor, id.product) != (Some(5), Some(0x28bd), Some(0x0202))
        || d.identification == Identification::Ambiguous
        || !id.serial.as_deref().is_some_and(valid_address)
        || !fs::read_to_string(d.parent.join("uevent"))?
            .lines()
            .any(|l| l.eq_ignore_ascii_case("HID_ID=0005:000028BD:00000202"))
        || !super::matches_descriptor(
            &d.parent,
            include_str!("../../docs/hardware/descriptors/bt-remote.hex"),
        )?
    {
        return Err(io::Error::other(
            "unverified Bluetooth remote identity or descriptor",
        ));
    }
    let mut keys = d.interfaces.iter().filter(|i| {
        i.capabilities
            .keys_and_buttons
            .as_ref()
            .is_some_and(|k| k.contains(&Control::Key(44)))
    });
    let Some(i) = keys.next() else {
        return Err(io::Error::other("missing remote keyboard"));
    };
    let c = &i.capabilities;
    if keys.next().is_some()
        || i.sysfs.ancestors().nth(2) != Some(d.parent.as_path())
        || c.event_types.as_ref() != Some(&[0, 1, 4, 20].into())
        || !c
            .keys_and_buttons
            .as_ref()
            .is_some_and(|k| k.len() == 163 && k.iter().all(|v| matches!(v, Control::Key(_))))
        || !c.absolute_axes.as_ref().is_some_and(|a| a.is_empty())
        || !c.relative_axes.as_ref().is_some_and(|a| a.is_empty())
    {
        return Err(io::Error::other("unexpected Bluetooth keyboard topology"));
    }
    Ok(i)
}

fn target(snapshot: &Inventory) -> io::Result<&Device> {
    let mut candidates = snapshot
        .devices
        .iter()
        .filter(|d| d.identity.bus == Some(5) && super::RemoteDriver::reserved(d));
    let d = candidates
        .next()
        .ok_or_else(|| io::Error::other("no Bluetooth Shortcut Remote found"))?;
    if candidates.next().is_some() {
        return Err(io::Error::other("multiple Bluetooth remotes"));
    }
    Ok(d)
}

/// Only keyboard frames can be compared with the USB decoder.
pub fn keyboard_frame(bytes: &[u8]) -> io::Result<bool> {
    match (bytes.first(), bytes.len()) {
        (Some(6), 8) => Ok(true),
        (Some(1 | 9), 8) | (Some(7), 10) => Ok(false),
        _ => Err(io::Error::other("unexpected Bluetooth report ID or length")),
    }
}

#[derive(Debug, PartialEq)]
struct Options {
    grab: bool,
    seconds: u64,
}

fn options(mut args: &[&str]) -> io::Result<Options> {
    let mut grab = false;
    let mut seconds = None;
    while !args.is_empty() {
        match args {
            ["--grab", rest @ ..] if !grab => {
                grab = true;
                args = rest;
            }
            ["--seconds", value, rest @ ..] if seconds.is_none() => {
                seconds = Some(
                    value
                        .parse()
                        .ok()
                        .filter(|v| (1..=120).contains(v))
                        .ok_or_else(|| io::Error::other("expected 1 to 120 seconds"))?,
                );
                args = rest;
            }
            _ => {
                return Err(io::Error::other(
                    "usage: afsun bluetooth-test [--grab] [--seconds 1..120]",
                ));
            }
        }
    }
    Ok(Options {
        grab,
        seconds: seconds.unwrap_or(30),
    })
}

fn report(
    decoder: &mut Decoder,
    frame: &[u8],
    elapsed: Duration,
    out: &mut impl Write,
) -> io::Result<()> {
    let id = frame.first().ok_or(io::ErrorKind::UnexpectedEof)?;
    write!(out, "{} us ID={id:02x} {frame:02x?} ", elapsed.as_micros())?;
    match keyboard_frame(frame) {
        Ok(true) => writeln!(
            out,
            "keyboard · USB hypothesis {:?}",
            decoder.decode(frame)?
        ),
        Ok(false) => writeln!(out, "sibling · no keyboard interpretation"),
        Err(e) => {
            writeln!(out, "unexpected framing")?;
            Err(e)
        }
    }
}

fn record(
    mut file: impl Read,
    seconds: u64,
    mut elapsed: impl FnMut() -> Duration,
    mut emit: impl FnMut(Vec<u8>) -> io::Result<()>,
) -> io::Result<()> {
    let mut decoder = Decoder::default();
    let mut bytes = [0; 64];
    while elapsed() < Duration::from_secs(seconds) {
        match file.read(&mut bytes) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "remote disconnected",
                ));
            }
            Ok(n) => {
                let timestamp = elapsed();
                let mut line = Vec::with_capacity(128);
                let result = report(&mut decoder, &bytes[..n], timestamp, &mut line);
                // Keep the offending bytes in the trace on malformed input.
                emit(line)?;
                result?;
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(1))
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn input_trace_line(
    label: &str,
    elapsed: Duration,
    event_type: u16,
    code: u16,
    value: i32,
) -> Vec<u8> {
    format!(
        "{} us INPUT {} type={} code={} value={}\n",
        elapsed.as_micros(),
        label,
        event_type,
        code,
        value
    )
    .into_bytes()
}

fn record_with_inputs(
    mut file: impl Read + AsRawFd,
    mut inputs: Vec<(PathBuf, evdev::raw_stream::RawDevice)>,
    seconds: u64,
    mut elapsed: impl FnMut() -> Duration,
    mut emit: impl FnMut(Vec<u8>) -> io::Result<()>,
) -> io::Result<()> {
    let mut decoder = Decoder::default();
    let mut bytes = [0; 64];
    while elapsed() < Duration::from_secs(seconds) {
        let mut fds = Vec::with_capacity(inputs.len() + 1);
        fds.push(libc::pollfd {
            fd: file.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        });
        for (_, device) in &inputs {
            fds.push(libc::pollfd {
                fd: device.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
        }
        // A short bounded poll keeps the duration check and Ctrl+C handling
        // responsive without adding another reader or opening sibling nodes.
        // SAFETY: both descriptors remain alive for the duration of this call.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 1) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        if fds
            .iter()
            .any(|fd| fd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0)
        {
            return Err(io::Error::other(
                "Bluetooth remote input interface disconnected",
            ));
        }
        for (index, (path, device)) in inputs.iter_mut().enumerate() {
            if fds[index + 1].revents & libc::POLLIN != 0 {
                match device.fetch_events() {
                    Ok(events) => {
                        for event in events {
                            emit(input_trace_line(
                                &path.display().to_string(),
                                elapsed(),
                                event.event_type().0,
                                event.code(),
                                event.value(),
                            ))?;
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                    Err(error) => return Err(error),
                }
            }
        }
        if fds[0].revents & libc::POLLIN != 0 {
            match file.read(&mut bytes) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "remote disconnected",
                    ));
                }
                Ok(size) => {
                    let mut line = Vec::with_capacity(128);
                    let result = report(&mut decoder, &bytes[..size], elapsed(), &mut line);
                    emit(line)?;
                    result?;
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}

// Keep the grab scoped to the reader. A blocked stdout must never hold it.
fn session<G>(
    opts: &Options,
    acquire: impl FnOnce() -> io::Result<G>,
    read: impl FnOnce(Option<G>) -> io::Result<()>,
) -> io::Result<()> {
    let guard = opts.grab.then(acquire).transpose()?;
    read(guard)
}

enum Message {
    Start,
    Report(Vec<u8>),
}

// The producer owns both hardware descriptors and returns before any
// blocking drain. The writer only receives complete, ordered trace lines.
fn stream(
    capacity: usize,
    mut output: impl Write + Send,
    produce: impl FnOnce(&mut dyn FnMut(Message) -> io::Result<()>) -> io::Result<()>,
) -> io::Result<()> {
    let (tx, rx) = sync_channel::<Message>(capacity);
    std::thread::scope(|scope| {
        let writer = scope.spawn(move || -> io::Result<()> {
            for message in rx {
                match message {
                    Message::Start => writeln!(io::stderr(), "START · begin idle baseline now")?,
                    Message::Report(line) => {
                        output.write_all(&line)?;
                        output.flush()?;
                    }
                }
            }
            Ok(())
        });
        let mut overflow = None;
        let result = produce(&mut |line| match tx.try_send(line) {
            Ok(()) => Ok(()),
            Err(TrySendError::Disconnected(_)) => Err(io::ErrorKind::BrokenPipe.into()),
            Err(TrySendError::Full(line)) => {
                overflow = Some(line);
                Err(io::Error::other(
                    "trace output stalled, capture stopped early",
                ))
            }
        });
        if let Some(last) = overflow {
            // The grab and hidraw lock have already been dropped.
            let _ = tx.send(last);
        }
        drop(tx);
        writer
            .join()
            .map_err(|_| io::Error::other("trace writer failed"))??;
        result
    })
}

fn reserve(file: &fs::File) -> io::Result<()> {
    file.try_lock().map_err(|e| match e {
        fs::TryLockError::WouldBlock => io::Error::new(
            io::ErrorKind::ResourceBusy,
            "Bluetooth remote busy in another diagnostic or live session",
        ),
        fs::TryLockError::Error(e) => e,
    })
}

// EIO also occurs for unrelated failures. Require evidence that the
// originally opened HID node vanished before translating it to disconnect.
fn confirmed_loss(err: &io::Error, node: &std::path::Path) -> bool {
    matches!(err.raw_os_error(), Some(libc::EIO | libc::ENODEV))
        && matches!(node.try_exists(), Ok(false))
}

pub(super) fn read_error(err: io::Error, node: &std::path::Path) -> io::Error {
    if confirmed_loss(&err, node) {
        io::Error::new(io::ErrorKind::NotConnected, "Bluetooth remote disconnected")
    } else {
        err
    }
}

pub(super) fn open_raw(d: &Device, diagnostic: bool) -> io::Result<(fs::File, PathBuf)> {
    let keys = keyboard(d)?;
    let path = raw_node(&d.parent)?;
    let raw_name = path.file_name().ok_or(io::ErrorKind::InvalidData)?;
    if fs::canonicalize(
        std::path::Path::new("/sys/class/hidraw")
            .join(raw_name)
            .join("device"),
    )? != d.parent
    {
        return Err(io::Error::other("unexpected hidraw parent"));
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(&path)?;
    if sys_path(&file)? != d.parent.join("hidraw").join(raw_name) {
        return Err(io::Error::other("Bluetooth hidraw interface changed"));
    }
    reserve(&file)?;
    let fresh = inventory::scan()?;
    let current = if diagnostic {
        target(&fresh)?
    } else {
        fresh
            .devices
            .iter()
            .find(|other| other.identification == d.identification)
            .ok_or(io::ErrorKind::NotFound)?
    };
    let now = keyboard(current)?;
    if current.identification != d.identification
        || current.parent != d.parent
        || now.sysfs != keys.sysfs
        || now.node != keys.node
        || raw_node(&current.parent)? != path
    {
        return Err(io::Error::other("Bluetooth remote changed before capture"));
    }
    Ok((file, d.parent.join("hidraw").join(raw_name)))
}

pub fn capture(args: &[&str], stopping: fn() -> bool) -> io::Result<()> {
    let opts = options(args)?;
    let snapshot = inventory::scan()?;
    let d = target(&snapshot)?;
    let (file, node) = open_raw(d, true)?;
    let now = keyboard(d)?;
    let sibling_inputs = if opts.grab {
        d.interfaces
            .iter()
            .filter(|interface| interface.node != now.node)
            .map(|interface| {
                super::evdev_io::observe_on_bus(interface, 5)
                    .map(|input| (interface.node.clone(), input))
            })
            .collect::<io::Result<Vec<_>>>()?
    } else {
        Vec::new()
    };
    let path = raw_node(&d.parent)?;
    if opts.grab {
        eprintln!(
            "Shortcut Remote · temporarily grabbing and tracing keyboard interface {} only · mouse and stylus remain ungrabbed. Associated raw HID reports and keyboard events stream live.",
            now.node.display()
        );
    } else {
        eprintln!("Passive Shortcut Remote diagnostic · factory shortcuts remain active.");
    }
    eprintln!(
        "Reading {} for {} seconds. USB interpretations are hypotheses. Ctrl+C exits.",
        path.display(),
        opts.seconds
    );
    if stopping() {
        return Ok(());
    }
    let mut disconnected = false;
    let result = stream(65_536, io::stdout(), |emit| {
        session(
            &opts,
            || super::evdev_io::acquire_on_bus(now, 5),
            |keyboard| {
                let start = Instant::now();
                emit(Message::Start)?;
                let mut elapsed = || {
                    if stopping() {
                        Duration::MAX
                    } else {
                        start.elapsed()
                    }
                };
                let mut output = |line| emit(Message::Report(line));
                let result = if let Some(keyboard) = keyboard {
                    let mut inputs = Vec::with_capacity(sibling_inputs.len() + 1);
                    inputs.push((now.node.clone(), keyboard));
                    inputs.extend(sibling_inputs);
                    record_with_inputs(file, inputs, opts.seconds, &mut elapsed, &mut output)
                } else {
                    record(file, opts.seconds, &mut elapsed, &mut output)
                };
                match result {
                    Err(e) if confirmed_loss(&e, &node) => {
                        disconnected = true;
                        Ok(())
                    }
                    other => other,
                }
            },
        )
    });
    if disconnected {
        eprintln!("Bluetooth remote disconnected.");
    }
    eprintln!("END · diagnostic closed");
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn event_trace_preserves_remote_evdev_press_release_and_sync_values() {
        assert_eq!(
            input_trace_line("/dev/input/event7", Duration::from_micros(1234), 1, 29, 1),
            b"1234 us INPUT /dev/input/event7 type=1 code=29 value=1\n"
        );
        assert_eq!(
            input_trace_line("/dev/input/event7", Duration::from_micros(1300), 0, 0, 0),
            b"1300 us INPUT /dev/input/event7 type=0 code=0 value=0\n"
        );
        assert_eq!(
            input_trace_line("/dev/input/event7", Duration::from_micros(1400), 1, 29, 0),
            b"1400 us INPUT /dev/input/event7 type=1 code=29 value=0\n"
        );
    }

    #[test]
    fn passive_default_never_acquires_even_with_custom_duration() {
        assert_eq!(
            options(&[]).unwrap(),
            Options {
                grab: false,
                seconds: 30
            }
        );
        for args in [&[][..], &["--seconds", "120"]] {
            session::<()>(
                &options(args).unwrap(),
                || panic!("unexpected grab"),
                |_| Ok(()),
            )
            .unwrap();
        }
    }

    #[test]
    fn grab_is_explicit_and_duration_is_bounded() {
        assert_eq!(
            options(&["--grab", "--seconds", "60"]).unwrap(),
            Options {
                grab: true,
                seconds: 60
            }
        );
        assert!(options(&["--seconds", "1", "--grab"]).unwrap().grab);
        for args in [
            &["--grab", "--grab"][..],
            &["--seconds"],
            &["--seconds", "0"],
            &["--seconds", "121"],
            &["--seconds", "-1"],
            &["--seconds", "60", "--seconds", "30"],
            &["--live"],
        ] {
            assert!(options(args).is_err());
        }
        // A read past the deadline would fail with EOF.
        record(io::empty(), 1, || Duration::from_secs(1), |_| Ok(())).unwrap();
    }

    #[test]
    fn busy_grab_never_starts_reader() {
        let result = session::<()>(
            &options(&["--grab"]).unwrap(),
            || Err(io::ErrorKind::ResourceBusy.into()),
            |_| panic!("must not read"),
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::ResourceBusy);
    }

    #[test]
    fn releases_guard_on_timeout_disconnect_and_malformed_input() {
        struct Guard<'a>(&'a Cell<bool>);
        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        for (frame, elapsed, expected) in [
            (&[][..], 1, None),
            (&[][..], 0, Some(io::ErrorKind::UnexpectedEof)),
            (&[6, 1][..], 0, Some(io::ErrorKind::Other)),
        ] {
            let held = Cell::new(false);
            let result = session(
                &options(&["--grab"]).unwrap(),
                || {
                    held.set(true);
                    Ok(Guard(&held))
                },
                |guard| {
                    assert!(held.get());
                    assert!(guard.is_some());
                    record(frame, 1, || Duration::from_secs(elapsed), |_| Ok(()))
                },
            );
            assert!(!held.get());
            assert_eq!(result.err().map(|e| e.kind()), expected);
        }
    }

    #[test]
    fn sibling_frames_preserve_keyboard_state_and_trace_order() {
        let mut decoder = Decoder::default();
        let mut trace = vec![];
        for (n, frame) in [
            [6, 3, 0x1d, 0, 0, 0, 0, 0],
            [1, 0, 0, 0, 0, 0, 0, 0],
            [6, 0, 0, 0, 0, 0, 0, 0],
            [6, 1, 0x57, 0, 0, 0, 0, 0],
            [6, 1, 0x56, 0, 0, 0, 0, 0],
        ]
        .iter()
        .enumerate()
        {
            report(
                &mut decoder,
                frame,
                Duration::from_micros(n as u64 * 5000),
                &mut trace,
            )
            .unwrap();
        }
        assert!(report(&mut decoder, &[6, 1], Duration::from_secs(1), &mut trace).is_err());
        let trace = String::from_utf8(trace).unwrap();
        let lines: Vec<_> = trace.lines().collect();
        assert!(
            lines[0].contains("ID=06 [06, 03, 1d")
                && lines[0].contains("USB hypothesis [(\"K9\", true)")
        );
        assert!(lines[1].contains("ID=01") && lines[1].contains("sibling"));
        assert!(lines[2].contains("(\"K9\", false)"));
        assert!(lines[3].contains("15000 us") && lines[3].contains("(\"+\", true)"));
        assert!(lines[4].contains("20000 us") && lines[4].contains("(\"-\", true)"));
        assert!(lines[5].contains("unexpected framing"));
    }

    #[test]
    fn flushes_each_complete_report_before_capture_finishes() {
        use std::sync::mpsc::{Sender, channel};
        struct Sink(Vec<u8>, Sender<Vec<u8>>);
        impl Write for Sink {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.0.extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                self.1.send(std::mem::take(&mut self.0)).unwrap();
                Ok(())
            }
        }
        let (tx, rx) = channel();
        stream(2, Sink(vec![], tx), |emit| {
            let mut decoder = Decoder::default();
            for (us, frame, transition) in [
                (10, [6, 3, 0x1d, 0, 0, 0, 0, 0], "(\"K9\", true)"),
                (20, [6, 0, 0, 0, 0, 0, 0, 0], "(\"K9\", false)"),
                (30, [6, 1, 0x57, 0, 0, 0, 0, 0], "(\"+\", true)"),
            ] {
                let mut line = vec![];
                report(&mut decoder, &frame, Duration::from_micros(us), &mut line)?;
                emit(Message::Report(line))?;
                let live =
                    String::from_utf8(rx.recv_timeout(Duration::from_secs(2)).unwrap()).unwrap();
                assert!(live.starts_with(&format!("{us} us ID=06 {frame:02x?}")));
                assert!(live.ends_with(&format!("{transition}]\n")));
            }
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn stalled_writer_releases_grab_before_draining_every_captured_line() {
        use std::sync::mpsc::{Receiver, Sender, channel};
        struct Grab(Sender<()>);
        impl Drop for Grab {
            fn drop(&mut self) {
                let _ = self.0.send(());
            }
        }
        struct SlowSink {
            entered: Sender<()>,
            released: Receiver<()>,
            bytes: Vec<u8>,
        }
        impl Write for SlowSink {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if self.bytes.is_empty() {
                    self.entered.send(()).unwrap();
                    self.released.recv_timeout(Duration::from_secs(2)).unwrap();
                }
                self.bytes.extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let (entered, waiting) = channel();
        let (release, released) = channel();
        let mut output = SlowSink {
            entered,
            released,
            bytes: vec![],
        };
        let result = stream(1, &mut output, |emit| {
            session(
                &options(&["--grab"])?,
                || Ok(Grab(release)),
                |guard| {
                    assert!(guard.is_some());
                    emit(Message::Report(b"first\n".to_vec()))?;
                    waiting.recv_timeout(Duration::from_secs(2)).unwrap();
                    emit(Message::Report(b"second\n".to_vec()))?;
                    emit(Message::Report(b"third\n".to_vec()))
                },
            )
        });
        assert!(result.unwrap_err().to_string().contains("stalled"));
        assert_eq!(output.bytes, b"first\nsecond\nthird\n");
    }

    #[test]
    fn malformed_report_is_logged_before_read_error_returns() {
        let mut saved = vec![];
        let result = stream(2, &mut saved, |emit| {
            record(
                &[6, 1][..],
                30,
                || Duration::from_micros(77),
                |line| emit(Message::Report(line)),
            )
        });
        assert!(result.is_err());
        assert_eq!(saved, b"77 us ID=06 [06, 01] unexpected framing\n");
    }

    #[test]
    fn only_confirmed_loss_translates_io_errors() {
        let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let gone = here.join("Cargo.toml/missing");
        let missing = here.join("absent-bluetooth-test-node");
        let error = |n| io::Error::from_raw_os_error(n);
        assert_eq!(
            read_error(error(libc::EIO), here).raw_os_error(),
            Some(libc::EIO)
        );
        assert_eq!(
            read_error(error(libc::EIO), &gone).raw_os_error(),
            Some(libc::EIO)
        );
        assert_eq!(
            read_error(error(libc::EIO), &missing).kind(),
            io::ErrorKind::NotConnected
        );
        assert_eq!(
            read_error(error(libc::EACCES), &missing).raw_os_error(),
            Some(libc::EACCES)
        );
    }

    #[test]
    fn diagnostic_and_managed_reservations_cannot_overlap() {
        let path = std::env::temp_dir().join(format!("afsun-lock-{}", std::process::id()));
        let first = fs::File::create_new(&path).unwrap();
        let second = fs::File::open(&path).unwrap();
        fs::remove_file(path).unwrap();
        reserve(&first).unwrap();
        assert_eq!(
            reserve(&second).unwrap_err().kind(),
            io::ErrorKind::ResourceBusy
        );
        drop(first);
        reserve(&second).unwrap();
    }
}
