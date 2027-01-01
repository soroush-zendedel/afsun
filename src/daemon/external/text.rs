//! A grant owns at most one validated chunk. Only the daemon poll thread
//! can advance it. The next deadline survives a chunk boundary.
use super::*;
use afsun::hardware::inventory::Input;
use evdev::raw_stream::RawDevice;
use std::collections::VecDeque;

pub(super) struct Stream {
    pub settings: Settings,
    pub pause_resume: bool,
    pub producer_controls: bool,
    pub producer_status: bool,
    pub manual_step: bool,
    pub paused: bool,
    control_window: Instant,
    control_count: u8,
    policy: Settings,
    managed: bool,
    pub observer: Option<RawDevice>,
    pub queue: VecDeque<(char, Vec<KeyCode>)>,
    accepted: usize,
    pub due: Instant,
    pub window: Instant,
    remaining: u32,
    sample: u32,
}

impl Stream {
    pub fn pace_temporary(&self) -> bool {
        self.settings.pace != self.policy.pace
    }

    pub fn new(cfg: &Config, id: &str, layout: Option<Layout>) -> Self {
        let policy = cfg.streaming.get(id).copied().unwrap_or_default();
        let now = Instant::now();
        Self {
            pause_resume: false,
            producer_controls: false,
            producer_status: false,
            manual_step: false,
            paused: false,
            control_window: now,
            control_count: 0,
            settings: Settings {
                layout: layout.unwrap_or(policy.layout),
                ..policy
            },
            policy,
            managed: cfg
                .devices
                .iter()
                .flatten()
                .any(|d| d.id == id && d.enabled),
            observer: None,
            queue: VecDeque::new(),
            accepted: 0,
            due: now,
            window: now,
            remaining: CHUNKS_PER_SECOND,
            sample: 1,
        }
    }

    pub fn policy_changed(&self, cfg: &Config, id: &str) -> bool {
        let next = Self::new(cfg, id, None);
        let mut current = self.policy;
        current.default_device = next.policy.default_device;
        current.pace = next.policy.pace;
        next.policy != current || (current.stop_on_press && self.managed != next.managed)
    }

    pub fn monitor(&mut self, snapshot: &Inventory, id: &str) -> Check<()> {
        if self.settings.stop_on_press && !self.managed {
            let device = devices::resolve(snapshot, id).map_err(|_| REVOKED)?;
            self.observer = Some(
                afsun::hardware::observe_presses(device)
                    .map_err(|_| "press_monitor_unavailable")?,
            );
        }
        Ok(())
    }

    pub fn capabilities(&self) -> Value {
        let mut data = json!({"capabilities":["text"],"layout":self.settings.layout,
            "layouts":["us","fa"],"pace":self.settings.pace,
            "newline":self.settings.newline,"tab":self.settings.tab,
            "stop_on_press":self.settings.stop_on_press,
            "max_chars":MAX_CHARS,"max_line_bytes":MAX_LINE,"max_in_flight":1,
            "chunks_per_second":CHUNKS_PER_SECOND});
        let mut features = Vec::new();
        if self.pause_resume {
            features.push("pause_resume");
        }
        if self.producer_controls {
            features.push("producer_controls");
        }
        if self.producer_status {
            features.push("producer_status");
        }
        if self.manual_step {
            features.push("manual_step_v1");
        }
        if !features.is_empty() {
            data["features"] = json!(features);
        }
        if self.pause_resume {
            data["state"] = json!(if self.paused { "paused" } else { "running" });
        }
        data
    }

    /// Producer controls are sent immediately, with at most eight events in
    /// each rolling one-second window. Excess dial turns are discarded.
    pub fn allow_control(&mut self, now: Instant) -> bool {
        if now.duration_since(self.control_window) >= Duration::from_secs(1) {
            self.control_window = now;
            self.control_count = 0;
        }
        if self.control_count >= 8 {
            return false;
        }
        self.control_count += 1;
        true
    }

    pub fn set_paused(&mut self, paused: bool, now: Instant) -> bool {
        if !self.pause_resume || self.paused == paused {
            return false;
        }
        self.paused = paused;
        if !paused {
            self.due = now.max(self.window);
        }
        true
    }

    pub fn change_pace(&mut self, action: &str, now: Instant) -> Option<afsun::streaming::Pace> {
        use afsun::streaming::Pace;
        let next = match (action, self.settings.pace) {
            ("speed_up", Pace::Native) => return None,
            ("speed_down", Pace::Native) => Pace::Fixed { cps: 10 },
            ("native_speed", _) => Pace::Native,
            ("speed_up", Pace::Fixed { cps }) => Pace::Fixed {
                cps: cps.saturating_add(1).min(1000),
            },
            ("speed_down", Pace::Fixed { cps }) => Pace::Fixed {
                cps: cps.saturating_sub(1).max(1),
            },
            (
                "speed_up",
                Pace::Natural {
                    cps,
                    variation,
                    word_ms,
                    sentence_ms,
                },
            ) => Pace::Natural {
                cps: cps.saturating_add(1).min(1000),
                variation,
                word_ms,
                sentence_ms,
            },
            (
                "speed_down",
                Pace::Natural {
                    cps,
                    variation,
                    word_ms,
                    sentence_ms,
                },
            ) => Pace::Natural {
                cps: cps.saturating_sub(1).max(1),
                variation,
                word_ms,
                sentence_ms,
            },
            _ => return None,
        };
        if self.settings.pace == next {
            return None;
        }
        self.settings.pace = next;
        // The current chord is already complete; discard its stale deadline.
        self.due = now.max(self.window);
        Some(next)
    }

    pub fn accept(&mut self, text: &str, now: Instant) -> Check<Value> {
        if text.is_empty() || text.chars().count() > MAX_CHARS {
            return Err("invalid_chunk_size");
        }
        let queue: VecDeque<_> = text
            .chars()
            .map(|c| {
                let keys = self.settings.keys(c).ok_or(match c {
                    '\n' => "newline_denied",
                    '\t' => "tab_denied",
                    _ => "unsupported_character",
                })?;
                Ok((c, keys))
            })
            .collect::<Check<_>>()?;
        self.accepted = queue.len();
        self.queue = queue;
        // Hold one accepted chunk until the next window if the producer
        // exhausted its budget. The completion credit remains withheld.
        if now.duration_since(self.window) >= Duration::from_secs(1) {
            self.window = now;
            self.remaining = CHUNKS_PER_SECOND;
        }
        if self.remaining == 0 {
            self.window += Duration::from_secs(1);
            self.due = self.due.max(self.window);
            self.remaining = CHUNKS_PER_SECOND;
        }
        self.remaining -= 1;
        Ok(json!({"accepted":self.accepted}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn producer_control_limit_resets_at_one_second_boundary() {
        let cfg = Config::initial().unwrap();
        let mut stream = Stream::new(&cfg, "test-device", None);
        let start = Instant::now();
        stream.control_window = start;
        for _ in 0..8 {
            assert!(stream.allow_control(start));
        }
        assert!(!stream.allow_control(start + Duration::from_millis(999)));
        assert!(stream.allow_control(start + Duration::from_secs(1)));
    }
}

impl Server {
    fn stream_mut(&mut self) -> Option<&mut Stream> {
        self.client.as_mut()?.binding.as_mut()?.stream.as_mut()
    }

    pub fn timeout(&self, limit: i32) -> i32 {
        let Some(stream) = self
            .binding()
            .and_then(|b| b.stream.as_ref())
            .filter(|s| !s.paused && !s.queue.is_empty())
        else {
            return limit;
        };
        stream
            .due
            .saturating_duration_since(Instant::now())
            .as_micros()
            .div_ceil(1000)
            .min(limit as u128) as i32
    }

    pub fn monitor_lost(&mut self) {
        if self.binding().is_some_and(|b| b.grant.is_some()) {
            self.end(Err("press_monitor_unavailable"));
        }
    }

    pub fn managed_guard(&self) -> Option<&str> {
        let b = self.binding()?;
        let s = b.stream.as_ref()?;
        (s.managed && s.settings.stop_on_press).then_some(&b.device)
    }

    pub fn physical(&mut self, id: &str, batch: &[Input]) {
        if self.managed_guard() == Some(id)
            && self.binding().is_some_and(|b| b.grant.is_some())
            && batch.iter().any(|i| matches!(i, Input::Press(_)))
        {
            self.end(Err("physical_input"));
        }
    }

    pub(super) fn observe(&mut self, ready: i16) -> Check<()> {
        if ready != libc::POLLIN {
            return Err(REVOKED);
        }
        let Some(device) = self.stream_mut().and_then(|s| s.observer.as_mut()) else {
            return Ok(());
        };
        match device.fetch_events() {
            Ok(events) => {
                let mut received = false;
                for event in events {
                    received = true;
                    match (event.event_type().0, event.code(), event.value()) {
                        (1, _, 1) => return Err("physical_input"),
                        (0, 3, _) => return Err("press_monitor_unavailable"),
                        _ => (),
                    }
                }
                if !received {
                    return Err(REVOKED);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
            Err(_) => return Err(REVOKED),
        }
        Ok(())
    }

    pub(super) fn advance(&mut self, cfg: &Config, now: Instant) -> Check<()> {
        let Some(binding) = self.binding() else {
            return Ok(());
        };
        let Some(s) = &binding.stream else {
            return Ok(());
        };
        if s.paused || s.queue.is_empty() || now < s.due {
            return Ok(());
        }
        let snapshot = inventory::scan_sysfs(&self.root).map_err(|_| REVOKED)?;
        if !cfg.external_keyboard.contains(&binding.device)
            || verify(cfg, &snapshot, &binding.device).as_ref() != Some(&binding.presence)
            || !self.link_ready()?
        {
            return Err(REVOKED);
        }
        let client = self.client.as_mut().unwrap();
        let b = client.binding.as_mut().unwrap();
        let stream = b.stream.as_mut().unwrap();
        let grant = b.grant.as_mut().ok_or("unauthorized")?;
        // Never catch up a paced stream after a delayed poll. In native
        // mode return to poll after at most eight complete chords.
        for _ in 0..8 {
            if stopping() {
                return Err(REVOKED);
            }
            let (c, keys) = stream.queue.pop_front().unwrap();
            grant.chord(keys, false)?;
            stream.sample = stream.sample.wrapping_mul(1664525).wrapping_add(1013904223);
            let delay = stream.settings.pace.interval(c, stream.sample);
            stream.due = Instant::now().max(now) + delay;
            if stream.queue.is_empty() {
                return reply(&mut client.socket, Ok(json!({"complete":stream.accepted})));
            }
            if !delay.is_zero() {
                break;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod rhythm_tests {
    use super::*;
    use afsun::{config::Config, streaming::Pace};

    fn stream(pace: Pace) -> Stream {
        let mut stream = Stream::new(&Config::initial().unwrap(), "test-device", None);
        stream.settings.pace = pace;
        stream
    }

    #[test]
    fn native_decrease_enters_fixed_ten_and_native_return_is_explicit() {
        let now = Instant::now();
        let mut stream = stream(Pace::Native);
        assert_eq!(stream.change_pace("speed_up", now), None);
        assert_eq!(
            stream.change_pace("speed_down", now),
            Some(Pace::Fixed { cps: 10 })
        );
        assert_eq!(stream.change_pace("native_speed", now), Some(Pace::Native));
    }

    #[test]
    fn fixed_and_natural_rates_clamp_and_natural_pauses_survive() {
        let now = Instant::now();
        let mut fixed = stream(Pace::Fixed { cps: 1000 });
        assert_eq!(fixed.change_pace("speed_up", now), None);
        fixed.settings.pace = Pace::Fixed { cps: 1 };
        assert_eq!(fixed.change_pace("speed_down", now), None);
        let mut natural_max = stream(Pace::Natural {
            cps: 1000,
            variation: 15,
            word_ms: 120,
            sentence_ms: 450,
        });
        assert_eq!(natural_max.change_pace("speed_up", now), None);
        let mut natural_min = stream(Pace::Natural {
            cps: 1,
            variation: 15,
            word_ms: 120,
            sentence_ms: 450,
        });
        assert_eq!(natural_min.change_pace("speed_down", now), None);

        let natural = Pace::Natural {
            cps: 8,
            variation: 15,
            word_ms: 120,
            sentence_ms: 450,
        };
        let mut stream = stream(natural);
        assert_eq!(
            stream.change_pace("speed_up", now),
            Some(Pace::Natural {
                cps: 9,
                variation: 15,
                word_ms: 120,
                sentence_ms: 450,
            })
        );
        assert_eq!(stream.change_pace("speed_down", now), Some(natural));
    }
}
