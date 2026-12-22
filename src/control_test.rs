//! Input-only test. Never load bindings or instantiate a virtual output device.
use afsun::{
    Result,
    hardware::{Decoder, Reader, test_interfaces},
};
use std::{
    collections::BTreeSet,
    io::{self, IsTerminal, Read, Write},
    time::Instant,
};

const STEPS: [&str; 4] = [
    "Press and release all ten buttons individually in any order.",
    "Press and release ONLY the center three times. Do not turn the dial.",
    "Turn ONLY clockwise. Try five slow steps, then a fast burst.",
    "Turn ONLY counterclockwise. Try five slow steps, then a fast burst.",
];

#[derive(Default)]
struct Phase {
    decoder: Decoder,
    buttons: BTreeSet<&'static str>,
    plus: usize,
    minus: usize,
    neutral: usize,
    other: usize,
}
impl Phase {
    fn report(&mut self, bytes: &[u8]) -> Result<String> {
        if bytes.first() != Some(&6) {
            self.other += 1;
            return Ok("other HID report".into());
        }
        let mut lines = Vec::new();
        for (key, down) in self.decoder.decode(bytes)? {
            match key {
                "+" => {
                    self.plus += 1;
                    lines.push("Dial +".into());
                }
                "-" => {
                    self.minus += 1;
                    lines.push("Dial -".into());
                }
                _ => {
                    if down {
                        self.buttons.insert(key);
                    }
                    lines.push(format!(
                        "{key} {}",
                        if down { "pressed" } else { "released" }
                    ));
                }
            }
        }
        if bytes[1..].iter().all(|v| *v == 0) {
            self.neutral += 1;
            lines.push("neutral".into());
        }
        if lines.is_empty() {
            lines.push("unchanged or unknown".into());
        }
        Ok(lines.join("  "))
    }

    fn summary(&self, index: usize) -> String {
        let mut text = format!(
            "Stage {} | Dial + {}  Dial - {}  neutral {}  other {}",
            index + 1,
            self.plus,
            self.minus,
            self.neutral,
            self.other
        );
        if index == 0 {
            let missing: Vec<_> = (1..=10)
                .map(|i| format!("K{i}"))
                .filter(|k| !self.buttons.contains(k.as_str()))
                .collect();
            text.push_str(&format!("  buttons {}/10", self.buttons.len()));
            if !missing.is_empty() {
                text.push_str(&format!("  missing {}", missing.join(", ")))
            }
        } else if index == 1 {
            text.push_str("  Center unverified. Neutral can also mean ordinary release.");
        }
        text
    }
}

pub fn run() -> Result<()> {
    if !io::stdin().is_terminal() {
        return Err("run afsun test in an interactive terminal".into());
    }
    let mut readers = test_interfaces()?;
    let mut polls: Vec<_> = readers
        .iter()
        .map(|(_, r)| libc::pollfd {
            fd: r.fd(),
            events: libc::POLLIN,
            revents: 0,
        })
        .collect();
    polls.push(libc::pollfd {
        fd: 0,
        events: libc::POLLIN,
        revents: 0,
    });
    println!(
        "READY • Remote grabbed. No bindings or virtual output.\nRelease controls and pause before Enter. Type q then Enter to quit."
    );
    let mut summaries = Vec::new();
    'steps: for (idx, prompt) in STEPS.iter().enumerate() {
        println!(
            "\n{}/4  {prompt}  Enter {}.",
            idx + 1,
            if idx == 3 { "finishes" } else { "advances" }
        );
        let mut phase = Phase::default();
        let start = Instant::now();
        loop {
            io::stdout().flush()?;
            // SAFETY: descriptors and stdin remain open for the entire poll.
            let n = unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as libc::nfds_t, -1) };
            if n < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(e.into());
            }
            if polls
                .iter()
                .any(|p| p.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0)
            {
                return Err("device or terminal disconnected; ending test".into());
            }
            for ((path, r), p) in readers.iter_mut().zip(&polls) {
                if p.revents & libc::POLLIN == 0 {
                    continue;
                }
                match r {
                    Reader::Reports(file) => {
                        let mut b = [0; 64];
                        let size = file.read(&mut b)?;
                        if size == 0 {
                            return Err("remote disconnected".into());
                        }
                        let data = &b[..size];
                        let label = phase.report(data)?;
                        println!(
                            "{:8.3}s  {label:<25} {} {data:02x?}",
                            start.elapsed().as_secs_f64(),
                            path.display()
                        );
                    }
                    Reader::Events(device) => {
                        for ev in device.fetch_events()? {
                            if ev.event_type().0 == 0 && ev.code() == 3 {
                                return Err("events dropped; repeat the test".into());
                            }
                            if idx == 1 && ev.event_type().0 != 0 {
                                println!(
                                    "          {} type={} code={} value={}",
                                    path.display(),
                                    ev.event_type().0,
                                    ev.code(),
                                    ev.value()
                                );
                            }
                        }
                    }
                }
            }
            if polls[readers.len()].revents & libc::POLLIN != 0 {
                let mut line = String::new();
                let eof = io::stdin().read_line(&mut line)? == 0;
                let quit = eof || line.trim().eq_ignore_ascii_case("q");
                if !quit && !line.trim().is_empty() {
                    println!("Press Enter to advance or q then Enter to quit.");
                    continue;
                }
                summaries.push(phase.summary(idx));
                if quit {
                    break 'steps;
                }
                break;
            }
        }
    }
    drop(readers);
    println!(
        "\nRemote released. Counts are reports, not physical steps.\n{}",
        summaries.join("\n")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn center_neutrals_are_never_confirmation() {
        let mut phase = Phase::default();
        for _ in 0..6 {
            assert_eq!(phase.report(&[6, 0, 0, 0, 0, 0, 0, 0]).unwrap(), "neutral");
        }
        assert!(phase.summary(1).contains("neutral 6"));
        assert!(phase.summary(1).contains("Center unverified"));
        assert!(phase.buttons.is_empty());
    }
    #[test]
    fn labels_and_repeated_dial_reports_are_preserved() {
        let mut phase = Phase::default();
        assert_eq!(
            phase.report(&[6, 1, 29, 0, 0, 0, 0, 0]).unwrap(),
            "K1 pressed"
        );
        assert_eq!(
            phase.report(&[6, 0, 0, 0, 0, 0, 0, 0]).unwrap(),
            "K1 released  neutral"
        );
        for usage in [0x57, 0x57, 0x56] {
            phase.report(&[6, 1, usage, 0, 0, 0, 0, 0]).unwrap();
        }
        assert_eq!((phase.plus, phase.minus), (2, 1));
        assert!(phase.summary(0).contains("buttons 1/10  missing K2"));
    }
}
