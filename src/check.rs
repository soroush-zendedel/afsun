//! Physical preview uses the same decoder and engine as the service. It has no
//! output device, command runner, persistent state or history writer.
use crate::wheel;
use afsun::{
    Result,
    config::Config,
    engine::Engine,
    hardware::{
        Decoder, Remote, binding,
        inventory::{Input, Session as _},
    },
};
use evdev::EventType;
use std::{
    io::{self, IsTerminal, Write},
    os::fd::AsRawFd,
    time::{Instant, UNIX_EPOCH},
};

#[derive(Default)]
struct Counts {
    last: Option<u64>,
    accepted: usize,
    filtered: usize,
}
impl Counts {
    fn line(&mut self, key: &str, us: u64, accepted: bool) -> String {
        let gap = self
            .last
            .replace(us)
            .and_then(|t| us.checked_sub(t))
            .map_or_else(
                || "first".into(),
                |dt| format!("{:.3} ms", dt as f64 / 1000.),
            );
        let result = if accepted {
            self.accepted += 1;
            "ACCEPTED"
        } else {
            self.filtered += 1;
            "FILTERED"
        };
        format!("{key:>4}   {gap:>12}   {result}")
    }
    fn summary(&self) {
        println!(
            "Wheel reports: {} accepted, {} filtered",
            self.accepted, self.filtered
        );
    }
}

struct Preview {
    engine: Engine,
    decoder: Decoder,
    counts: Counts,
}
impl Preview {
    fn new(cfg: Config) -> Self {
        Self {
            engine: Engine::new(cfg),
            decoder: Decoder::default(),
            counts: Counts::default(),
        }
    }
    fn status(&self) -> String {
        let p = &self.engine.cfg.profiles[self.engine.indices().0];
        format!(
            "{} confirmations={}",
            self.engine.status(),
            p.dial_confirmations
        )
    }
    fn report(&mut self, bytes: &[u8], us: u64) -> Result<Vec<String>> {
        let inputs = self.decoder.inputs(bytes)?;
        self.preview(inputs, bytes == [6, 0, 0, 0, 0, 0, 0, 0], us)
    }
    fn preview(&mut self, inputs: Vec<Input>, neutral: bool, us: u64) -> Result<Vec<String>> {
        let mut lines = vec![];
        for input in inputs {
            let (key, down) = binding(input)?;
            if !down {
                let released = self.engine.up(key);
                lines.push(format!("{key:>4}   released   {released:?}"));
                continue;
            }
            let activation = self.engine.activate(key, us)?;
            let prefix = if matches!(key, "+" | "-") {
                self.counts.line(key, us, activation.is_some())
            } else {
                format!("{key:>4}   pressed")
            };
            if let Some((action, events)) = activation {
                let effect = if action.starts_with("bash:") {
                    "preview only".into()
                } else if action.starts_with("group.")
                    || action.starts_with("profile.")
                    || action.starts_with("dial.")
                {
                    format!("{} {events:?}", self.status())
                } else if events.is_empty() {
                    String::new()
                } else {
                    format!("{events:?}")
                };
                lines.push(format!("{prefix}   {action}   {effect}"));
            } else {
                lines.push(format!("{prefix}   no output"))
            }
        }
        if lines.is_empty() && neutral {
            lines.push("       neutral (release or unverified center)".into());
        }
        Ok(lines)
    }
}

fn listen(fd: i32, mut on_input: impl FnMut() -> Result<()>) -> Result<()> {
    let mut polls = [fd, 0].map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    println!(
        "READY • No synthetic input or commands. Press Enter to finish.\n RAW   PREVIOUS GAP   RESULT     ACTION"
    );
    loop {
        io::stdout().flush()?;
        // SAFETY: both descriptors and poll entries remain valid during poll.
        if unsafe { libc::poll(polls.as_mut_ptr(), 2, -1) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error.into());
        }
        if polls
            .iter()
            .any(|p| p.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0)
        {
            return Err("device or terminal disconnected".into());
        }
        if polls[0].revents & libc::POLLIN != 0 {
            on_input()?;
        }
        if polls[1].revents & libc::POLLIN != 0 {
            io::stdin().read_line(&mut String::new())?;
            return Ok(());
        }
    }
}

pub fn run(cfg: Config, mouse: Option<&str>) -> Result<()> {
    if !io::stdin().is_terminal() {
        return Err("run afsun check in an interactive terminal".into());
    }
    if let Some(model) = mouse {
        let mut device = wheel::open(model)?;
        let mut filters = wheel::WheelFilters::default();
        let mut counts = Counts::default();
        println!(
            "{model} wheel window {} ms. Desktop scrolling remains active.",
            cfg.wheel_reversal_ms
        );
        listen(device.as_raw_fd(), || {
            for event in device.fetch_events()? {
                if event.event_type() == EventType::SYNCHRONIZATION && event.code() == 3 {
                    return Err("mouse events lost".into());
                }
                if event.event_type() != EventType::RELATIVE || event.code() != 8 {
                    continue;
                }
                let us = event.timestamp().duration_since(UNIX_EPOCH)?.as_micros() as u64;
                let accepted = filters.accept(8, event.value(), us, cfg.wheel_reversal_ms);
                println!(
                    "{}",
                    counts.line(&format!("{:+}", event.value()), us, accepted)
                );
            }
            Ok(())
        })?;
        counts.summary();
    } else {
        let mut preview = Preview::new(cfg);
        let mut remote = Remote::connect()?
            .ok_or("no verified remote; connect via USB and stop the live daemon")?;
        println!("Remote keyboard grabbed. {}", preview.status());
        let start = Instant::now();
        listen(remote.fd(), || {
            let inputs = remote.next_input()?;
            for line in
                preview.preview(inputs, remote.neutral(), start.elapsed().as_micros() as u64)?
            {
                println!("{line}")
            }
            Ok(())
        })?;
        drop(remote);
        println!("Remote released.");
        preview.counts.summary();
    }
    Ok(())
}

/// Replay the trace format from capture-controls.py --dial-test. Only report
/// records are decoded. Reading both raw and evdev would double-count turns.
pub fn replay(cfg: Config, path: &str) -> Result<()> {
    use std::io::BufRead;
    let mut preview = Preview::new(cfg.clone());
    let mut phase = None;
    let mut last = None;
    println!("Offline preview • {}", preview.status());
    for line in io::BufReader::new(std::fs::File::open(path)?).lines() {
        let line = line?;
        if !line.starts_with("trace ") || !line.contains(" report=") {
            continue;
        }
        let fields: Vec<_> = line.split_whitespace().collect();
        let [
            "trace",
            label @ ("phase=+" | "phase=-"),
            stamp,
            _device,
            hex,
        ] = fields.as_slice()
        else {
            return Err("invalid dial trace".into());
        };
        let stamp = stamp
            .strip_prefix("read_us=")
            .ok_or("missing timestamp")?
            .parse::<u64>()?;
        let hex = hex.strip_prefix("report=").ok_or("missing report")?;
        if hex.is_empty() || !hex.is_ascii() || !hex.len().is_multiple_of(2) || hex.len() > 128 {
            return Err("invalid report".into());
        }
        let bytes = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        if phase.as_deref() != Some(*label) {
            if phase.is_some() {
                preview.counts.summary()
            }
            println!("{label}");
            phase = Some((*label).to_owned());
            preview = Preview::new(cfg.clone());
            last = None;
        }
        if last.is_some_and(|t| t > stamp) {
            return Err("out-of-order trace".into());
        }
        last = Some(stamp);
        for row in preview.report(&bytes, stamp)? {
            println!("{row}")
        }
    }
    if phase.is_none() {
        return Err("no raw dial-test traces found".into());
    }
    preview.counts.summary();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use afsun::config::DEFAULT;
    const PLUS: [u8; 8] = [6, 1, 0x57, 0, 0, 0, 0, 0];
    const MINUS: [u8; 8] = [6, 1, 0x56, 0, 0, 0, 0, 0];

    #[test]
    fn preview_uses_previous_accepted_sign_and_profile_window() {
        let mut cfg = Config::parse(DEFAULT).unwrap();
        cfg.profiles[0].dial_reversal_ms = 10;
        let mut preview = Preview::new(cfg);
        assert!(preview.report(&PLUS, 0).unwrap()[0].contains("Ctrl+KPPlus"));
        assert!(preview.report(&PLUS, 2000).unwrap()[0].contains("ACCEPTED"));
        let filtered = &preview.report(&MINUS, 10000).unwrap()[0];
        assert!(filtered.contains("8.000 ms   FILTERED   no output"));
        assert!(preview.report(&MINUS, 12000).unwrap()[0].contains("Ctrl+KPMinus"));
        assert_eq!((preview.counts.accepted, preview.counts.filtered), (3, 1));
    }

    #[test]
    fn configured_switch_and_bash_binding_are_previewed_only() {
        let mut cfg = Config::parse(DEFAULT).unwrap();
        let p = &mut cfg.profiles[0];
        p.group = "navigation".into();
        p.groups[1]
            .buttons
            .insert("K1".into(), "bash:example".into());
        let mut preview = Preview::new(cfg);
        let switch = preview.report(&[6, 1, 0x16, 0, 0, 0, 0, 0], 0).unwrap();
        assert!(switch[0].contains("dial=scroll"));
        assert!(
            preview
                .report(&PLUS, 500)
                .unwrap()
                .last()
                .unwrap()
                .contains("Mouse.ScrollDown")
        );
        assert!(
            preview.report(&[6, 1, 0x1d, 0, 0, 0, 0, 0], 600).unwrap()[0]
                .contains("bash:example   preview only")
        );
        assert!(preview.report(&[6, 0, 0, 0, 0, 0, 0, 0], 700).unwrap()[0].contains("released"));
        assert!(preview.report(&[6, 0, 0, 0, 0, 0, 0, 0], 800).unwrap()[0].contains("unverified"));
        assert!(preview.status().contains("dial=scroll"));
    }

    #[test]
    fn standard_and_high_resolution_wheel_streams_remain_independent() {
        let mut filters = wheel::WheelFilters::default();
        for code in [8, 11] {
            assert!(filters.accept(code, 1, 0, 15));
            assert!(!filters.accept(code, -1, 12000, 15));
            assert!(filters.accept(code, -1, 15000, 15));
        }
    }
}
