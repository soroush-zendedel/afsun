use crate::daemon;
use afsun::{
    Result,
    streaming::{Layout, MAX_CHARS},
    text_client::TextClient,
};
use std::{
    io::{self, Read},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    time::{Duration, Instant},
};

const USAGE: &str = "afsun stream [DEVICE_ID] [--layout us|fa] [--start-delay SECONDS] [--demo]
Use the configured default device and layout unless overridden. Read UTF-8 stdin
or type short built-in chunks with --demo. Approve manually, then focus an empty
editor within the delay (default 8 s, range 0–3600). Global output follows focus.
Enter and Tab require separate permissions. Ctrl+C cancels the session.";

// This command runs on the single main thread until process exit. Blocking
// before open lets poll consume cancellation even between two requests.
fn signals() -> io::Result<OwnedFd> {
    // SAFETY: initialized signal set, signalfd creates a new owned descriptor.
    unsafe {
        let mut set = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            libc::sigaddset(&mut set, sig);
        }
        let result = libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        if result != 0 {
            return Err(io::Error::from_raw_os_error(result));
        }
        let fd = libc::signalfd(-1, &set, libc::SFD_CLOEXEC | libc::SFD_NONBLOCK);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(OwnedFd::from_raw_fd(fd))
    }
}

pub fn run(mut args: &[&str]) -> Result<()> {
    let (mut device, mut layout, mut delay, mut demo) = (None, None, 8u64, false);
    while !args.is_empty() {
        match args {
            ["--help" | "-h", ..] => {
                println!("{USAGE}");
                return Ok(());
            }
            ["--demo", rest @ ..] => {
                demo = true;
                args = rest
            }
            ["--layout", lang, rest @ ..] => {
                layout = Some(match *lang {
                    "us" => Layout::Us,
                    "fa" => Layout::Fa,
                    _ => return Err(USAGE.into()),
                });
                args = rest
            }
            ["--start-delay", value, rest @ ..] => {
                delay = value.parse().ok().filter(|n| *n <= 3600).ok_or(USAGE)?;
                args = rest
            }
            [id, rest @ ..] if !id.starts_with('-') && device.is_none() => {
                device = Some(*id);
                args = rest
            }
            _ => return Err(USAGE.into()),
        }
    }
    let cancel = signals()?;
    let mut client = TextClient::connect(
        &daemon::socket_location()?.with_file_name("external.sock"),
        Some(cancel.as_raw_fd()),
    )?;
    let grant = client.open(device, layout, |code| {
        eprintln!("Compare and manually approve this text request in Afsun · {code}")
    })?;
    eprintln!(
        "Authorized · layout {} · focus an empty editor within {delay} s",
        grant["layout"]
    );
    client.wait(None, Some(Instant::now() + Duration::from_secs(delay)))?;
    if demo {
        let chunks = if grant["layout"] == "fa" {
            ["سلام، ", "این یک ", "آزمایش است."]
        } else {
            ["A little ", "light moves ", "across the page."]
        };
        for chunk in chunks {
            client.type_and_wait(chunk)?;
        }
    } else {
        let mut input =
            std::fs::File::from(std::os::fd::AsFd::as_fd(&io::stdin()).try_clone_to_owned()?);
        let mut bytes = [0; MAX_CHARS];
        let mut used = 0;
        loop {
            client.wait(Some(input.as_raw_fd()), None)?;
            // Read the descriptor directly so no prefetched data is hidden
            // from poll by a buffered reader.
            let n = input.read(&mut bytes[used..])?;
            if n == 0 {
                if used != 0 {
                    return Err("incomplete UTF-8 at EOF".into());
                }
                break;
            }
            used += n;
            let end = match std::str::from_utf8(&bytes[..used]) {
                Ok(_) => used,
                Err(e) if e.error_len().is_none() => e.valid_up_to(),
                Err(_) => return Err("invalid UTF-8".into()),
            };
            if end > 0 {
                client.type_and_wait(std::str::from_utf8(&bytes[..end])?)?;
            }
            bytes.copy_within(end..used, 0);
            used -= end;
        }
    }
    client.finish()
}
