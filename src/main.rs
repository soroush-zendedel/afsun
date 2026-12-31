use afsun::hardware::{discover, open_remote};
use std::env;
use std::io;
use std::time::{Duration, Instant};
mod activity;
mod check;
mod cli;
mod control_test;
mod daemon;
mod notifications;
mod permissions;
mod status;
mod stream;
mod tui;
mod wheel;
mod wizard;

fn parse_seconds(value: &str) -> Result<u64, &'static str> {
    match value.parse::<u64>() {
        Ok(seconds @ 1..=600) => Ok(seconds),
        _ => Err("capture duration must be an integer from 1 to 600 seconds"),
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    if !matches!(
        args.first().map(String::as_str),
        Some("discover" | "monitor")
    ) {
        return cli::run(&args);
    }
    if args == ["monitor", "--help"] {
        println!(
            "afsun discover [--raw]\nafsun monitor SECONDS\n\nDiscover lists input metadata. Use --raw for USB 28bd:0202 paths. Monitor reads matching evdev and hidraw nodes.\nNo grabbing or output: existing shortcuts still reach applications. Maximum 600 seconds."
        );
        return Ok(());
    }
    let seconds = match args.as_slice() {
        [command] if command == "discover" => {
            let config_path = cli::path()?;
            let config = if config_path.exists() {
                afsun::config::Config::load(&config_path)?
            } else {
                afsun::config::Config::initial()?
            };
            print!(
                "{}",
                afsun::devices::discovery_with_config(
                    &afsun::hardware::inventory::scan()?,
                    std::path::Path::new("/sys"),
                    Some(&config)
                )
            );
            return Ok(());
        }
        [command, raw] if command == "discover" && raw == "--raw" => None,
        [command, seconds] if command == "monitor" => Some(parse_seconds(seconds)?),
        _ => return Err("expected: afsun discover [--raw] | afsun monitor SECONDS".into()),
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
        assert!(!afsun::hardware::is_remote(std::path::Path::new(
            "/sys/devices/virtual"
        )));
        assert!(!afsun::hardware::is_remote(std::path::Path::new(
            "/does-not-exist"
        )));
    }
}
