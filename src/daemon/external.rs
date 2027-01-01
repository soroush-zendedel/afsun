//! One connection, one human approval, one independently owned keyboard.
//! The daemon poll thread serializes control operations, hotplug and output.
use super::{SocketGuard, remove_stale_socket, stopping};
use afsun::streaming::{CHUNKS_PER_SECOND, Layout, MAX_CHARS, Pace, Settings};
use afsun::{
    Result,
    config::Config,
    devices,
    engine::{self, Action, Event},
    hardware::{
        driver,
        inventory::{self, Inventory},
    },
    output::uinput::Keyboard,
};
use evdev::KeyCode;
mod text;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{MetadataExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use text::Stream;

const MAX_LINE: usize = 2048;
const REQUESTS: u32 = 32;
const WAIT: Duration = Duration::from_secs(60);
const UNAVAILABLE: &str = "virtual_keyboard_unavailable";
const REVOKED: &str = "authorization_revoked";
type Check<T> = std::result::Result<T, &'static str>;

#[derive(Deserialize)]
struct Message {
    v: u8,
    #[serde(flatten)]
    request: Request,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Open {
        device: Option<String>,
        capability: String,
        layout: Option<Layout>,
        #[serde(default)]
        features: Vec<String>,
    },
    ProducerStatus {
        session: String,
        tolerance: f64,
        #[serde(default)]
        uncertainty: Option<f64>,
        #[serde(default)]
        generation: Option<u64>,
        #[serde(default)]
        state: Option<String>,
        #[serde(default)]
        manual: Option<ManualStatus>,
    },
    Text {
        session: String,
        text: String,
    },
    Capabilities {
        session: String,
    },
    Tap {
        session: String,
        key: String,
    },
    Press {
        session: String,
        key: String,
    },
    Release {
        session: String,
        key: String,
    },
    Shortcut {
        session: String,
        keys: String,
    },
    ReleaseAll {
        session: String,
    },
    Cancel {},
    Close {},
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ManualStatus {
    phase: String,
    committed: u64,
    #[serde(default, deserialize_with = "deserialize_nonnull_option")]
    ready_id: Option<u64>,
    #[serde(default, deserialize_with = "deserialize_nonnull_option")]
    last_id: Option<u64>,
    #[serde(default, deserialize_with = "deserialize_nonnull_option")]
    result: Option<String>,
    #[serde(default, deserialize_with = "deserialize_nonnull_option")]
    tolerance_enabled: Option<bool>,
}

fn deserialize_nonnull_option<'de, D, T>(
    deserializer: D,
) -> std::result::Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

impl ManualStatus {
    fn validate(&self) -> Check<()> {
        let waiting = self.phase == "waiting";
        if !matches!(
            self.phase.as_str(),
            "waiting" | "blocked" | "generating" | "output" | "idle"
        ) || self.ready_id.is_some_and(|id| id == 0)
            || self.last_id.is_some_and(|id| id == 0)
            || waiting != self.ready_id.is_some()
            || self.last_id.is_some() != self.result.is_some()
            || self
                .result
                .as_deref()
                .is_some_and(|v| !matches!(v, "accepted" | "discarded"))
        {
            return Err("invalid_producer_status");
        }
        Ok(())
    }
}

// Paths and inode numbers are connection evidence only. A quick reconnect
// with identical enrollment evidence must still retire the old grant.
#[derive(PartialEq, Debug)]
struct Presence {
    bluetooth: Option<String>,
    driver: String,
    interfaces: Vec<(PathBuf, u64)>,
}

fn verify(cfg: &Config, snapshot: &Inventory, id: &str) -> Option<Presence> {
    if !snapshot.issues.is_empty() {
        return None;
    }
    let saved = cfg.devices.iter().flatten().find(|d| d.id == id);
    let device = devices::resolve(snapshot, id).ok()?;
    let current = driver(device).ok()?;
    if saved?.driver != current {
        return None;
    }
    let mut interfaces = device
        .interfaces
        .iter()
        .map(|i| Some((i.sysfs.clone(), fs::metadata(&i.sysfs).ok()?.ino())))
        .collect::<Option<Vec<_>>>()?;
    interfaces.sort();
    Some(Presence {
        bluetooth: if device.identity.bus == Some(5) {
            Some(device.identity.serial.clone()?)
        } else {
            None
        },
        driver: current.into(),
        interfaces,
    })
}

fn nonce() -> Check<String> {
    let mut bytes = [0; 16];
    fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|_| "random_source_unavailable")?;
    Ok(format!("{:032x}", u128::from_ne_bytes(bytes)))
}

type Emit = Box<dyn FnMut(&[Event]) -> io::Result<()>>;

fn keyboard() -> Result<Emit> {
    let mut keyboard = Keyboard::open("Afsun external keyboard")?;
    Ok(Box::new(move |events| keyboard.send(events)))
}

struct Grant {
    session: String,
    held: Vec<KeyCode>,
    emit: Emit,
}

impl Grant {
    fn send(&mut self, events: &[Event]) -> Check<()> {
        (self.emit)(events).map_err(|_| UNAVAILABLE)
    }

    fn release_all(&mut self) -> Check<()> {
        while let Some(&key) = self.held.last() {
            self.send(&[Event::Key(key, false)])?;
            self.held.pop();
        }
        Ok(())
    }

    fn execute(&mut self, request: Request) -> Check<Value> {
        use Request::*;
        let session = match &request {
            Capabilities { session }
            | Tap { session, .. }
            | Press { session, .. }
            | Release { session, .. }
            | Shortcut { session, .. }
            | ReleaseAll { session } => session,
            _ => return Err("invalid_operation"),
        };
        if session != &self.session {
            return Err("stale_session");
        }
        let raw = match &request {
            Capabilities { .. } => return Ok(json!({"capabilities":["keyboard"]})),
            ReleaseAll { .. } => {
                self.release_all()?;
                return Ok(json!({}));
            }
            Tap { key, .. } | Press { key, .. } | Release { key, .. } => key,
            Shortcut { keys, .. } => keys,
            _ => return Err("invalid_operation"),
        };
        let Ok(Action::Keys(keys)) = engine::action(raw) else {
            return Err("invalid_key");
        };
        if keys.iter().any(|k| k.0 > 255)
            || !(if matches!(request, Shortcut { .. }) {
                2..=8
            } else {
                1..=1
            })
            .contains(&keys.len())
        {
            return Err("invalid_key");
        }
        if matches!(request, Release { .. }) {
            let at = self
                .held
                .iter()
                .position(|k| *k == keys[0])
                .ok_or("not_held")?;
            self.send(&[Event::Key(keys[0], false)])?;
            self.held.remove(at);
        } else {
            if keys.iter().any(|k| self.held.contains(k)) {
                return Err("already_held");
            }
            self.chord(keys, matches!(request, Press { .. }))?;
        }
        Ok(json!({}))
    }

    fn chord(&mut self, keys: Vec<KeyCode>, hold: bool) -> Check<()> {
        let start = self.held.len();
        for key in keys {
            self.held.push(key);
            self.send(&[Event::Key(key, true)])?;
        }
        if !hold {
            while self.held.len() > start {
                let key = *self.held.last().unwrap();
                self.send(&[Event::Key(key, false)])?;
                self.held.pop();
            }
        }
        Ok(())
    }
}

impl Drop for Grant {
    fn drop(&mut self) {
        // Attempt every release even after a partial uinput failure. The
        // device handle is closed immediately afterwards.
        for &key in self.held.iter().rev() {
            let _ = (self.emit)(&[Event::Key(key, false)]);
        }
    }
}

// Only one observer may run, even if discovery stalls and clients churn.
// The worker has no access to the grant, the client socket or the output.
struct Link {
    updates: mpsc::Receiver<Instant>,
    confirmed: Option<Instant>,
}

impl Link {
    fn refresh(&mut self) -> Check<bool> {
        loop {
            match self.updates.try_recv() {
                Ok(at) => self.confirmed = Some(at),
                Err(mpsc::TryRecvError::Disconnected) => return Err(REVOKED),
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        if self
            .confirmed
            .is_some_and(|at| at.elapsed() > Duration::from_secs(2))
        {
            return Err(REVOKED);
        }
        Ok(self.confirmed.is_some())
    }
}

struct Binding {
    stream: Option<Stream>,
    link: Option<Link>,
    device: String,
    presence: Presence,
    approval: String,
    grant: Option<Grant>,
    producer_feedback: Option<ProducerFeedback>,
    manual_max_id: u64,
    manual_spent: bool,
    manual_last_id: Option<u64>,
    manual_result: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ProducerFeedback {
    tolerance: f64,
    uncertainty: Option<f64>,
    generation: Option<u64>,
    state: Option<String>,
    manual: Option<ManualStatus>,
}

impl ProducerFeedback {
    fn validate(&self) -> Check<()> {
        if !(0.0..=1.0).contains(&self.tolerance)
            || self.uncertainty.is_some_and(|v| !(0.0..=1.0).contains(&v))
            || self
                .state
                .as_deref()
                .is_some_and(|s| !matches!(s, "generating" | "paused" | "idle"))
        {
            return Err("invalid_producer_status");
        }
        Ok(())
    }
}

// Diagnostic only. Neither a PID nor the socket owner's UID grants access.
fn peer_pid(socket: &UnixStream) -> Option<i32> {
    let mut credentials = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: socket is live and credentials is writable for exactly len bytes.
    let result = unsafe {
        libc::getsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut credentials).cast(),
            &mut len,
        )
    };
    (result == 0 && credentials.pid > 0).then_some(credentials.pid)
}

struct Client {
    socket: UnixStream,
    buffer: Vec<u8>,
    since: Instant,
    binding: Option<Binding>,
}

fn reply(socket: &mut UnixStream, result: Check<Value>) -> Check<()> {
    let mut value = match result {
        Ok(mut data) => {
            data["ok"] = json!(true);
            data
        }
        Err(error) => json!({"ok":false,"error":error}),
    };
    value["v"] = json!(1);
    // Nonblocking. A client failing to drain replies forfeits its session.
    socket
        .write_all(format!("{value}\n").as_bytes())
        .map_err(|_| "client_disconnected")
}

impl Client {
    fn receive(&mut self) -> Check<Option<Request>> {
        let mut bytes = [0; MAX_LINE + 1];
        match self.socket.read(&mut bytes) {
            Ok(0) => return Err("client_disconnected"),
            Ok(n) => self.buffer.extend_from_slice(&bytes[..n]),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(_) => return Err("client_disconnected"),
        }
        if self.buffer.len() > MAX_LINE {
            return Err("message_too_large");
        }
        let Some(end) = self.buffer.iter().position(|&b| b == b'\n') else {
            return Ok(None);
        };
        if end + 1 != self.buffer.len() {
            return Err("queue_full");
        }
        let message: Message =
            serde_json::from_slice(&self.buffer).map_err(|_| "invalid_request")?;
        self.buffer.clear();
        if message.v != 1 {
            return Err("unsupported_version");
        }
        Ok(Some(message.request))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Cleanup {
    detected_monotonic_ns: u64,
    revoke_ns: u64,
    release_and_destroy_ns: u64,
}

fn monotonic_ns() -> u64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: Linux CLOCK_MONOTONIC writes one timespec to a valid pointer.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
    time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Status {
    pub device: String,
    pub enabled: bool,
    #[serde(default)]
    pub streaming: Settings,
    #[serde(default)]
    pub capability: Option<String>,
    #[serde(default)]
    pub stream_layout: Option<Layout>,
    #[serde(default)]
    pub pending_chars: usize,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub effective_pace: Option<Pace>,
    #[serde(default)]
    pub pace_temporary: bool,
    #[serde(default)]
    pub inference_tolerance: Option<f64>,
    #[serde(default)]
    pub inference_uncertainty: Option<f64>,
    #[serde(default)]
    pub inference_generation: Option<u64>,
    #[serde(default)]
    pub producer_state: Option<String>,
    #[serde(default)]
    pub manual_phase: Option<String>,
    #[serde(default)]
    pub manual_committed: Option<u64>,
    #[serde(default)]
    pub manual_last_id: Option<u64>,
    #[serde(default)]
    pub manual_result: Option<String>,
    pub presence: String,
    pub authorization: String,
    pub virtual_keyboard: String,
    pub approval: Option<String>,
    pub sessions: usize,
    pub peer_pid: Option<i32>,
    last_cleanup: Option<Cleanup>,
}

impl Status {
    pub fn describe(&self) -> String {
        let mut description = format!(
            "External access · {}\nPhysical presence · {}\nAuthorization · {}{}\nVirtual keyboard · {}\nExternal sessions · {}{}\nStreaming · {}{}\nRequest · {} · in flight {} characters",
            if self.enabled {
                "keyboard allowed"
            } else {
                "disabled"
            },
            self.presence,
            self.authorization,
            self.approval
                .as_ref()
                .map(|s| format!(" · {s}"))
                .unwrap_or_default(),
            self.virtual_keyboard,
            self.sessions,
            self.peer_pid
                .map(|pid| format!(" · client PID {pid}"))
                .unwrap_or_default(),
            self.streaming.describe(),
            self.effective_pace.map_or_else(String::new, |pace| {
                format!(
                    "\nActive pace · {}{}",
                    pace_label(pace),
                    if self.pace_temporary {
                        " (temporary)"
                    } else {
                        ""
                    }
                )
            }),
            match self.stream_layout {
                Some(layout) => format!(
                    "text ({layout:?}) · {}",
                    if self.paused { "paused" } else { "running" }
                ),
                None => self.capability.clone().unwrap_or_else(|| "none".into()),
            },
            self.pending_chars
        );
        if let Some(tolerance) = self.inference_tolerance {
            description.push_str(&format!(
                "\nInference tolerance · {:.0}%",
                tolerance * 100.0
            ));
            if let Some(uncertainty) = self.inference_uncertainty {
                description.push_str(&format!("\nUncertainty · {:.2}%", uncertainty * 100.0));
            }
            if let Some(state) = &self.producer_state {
                description.push_str(&format!("\nProducer state · {state}"));
            }
            if let Some(generation) = self.inference_generation {
                description.push_str(&format!("\nGeneration · {generation}"));
            }
        }
        if let Some(phase) = &self.manual_phase {
            description.push_str(&format!("\nManual inference · {phase}"));
            if let Some(committed) = self.manual_committed {
                description.push_str(&format!("\nGenerated tokens · {committed}"));
            }
            if let (Some(id), Some(result)) = (self.manual_last_id, &self.manual_result) {
                description.push_str(&format!("\nLatest turn · {id} {result}"));
            }
        }
        description
    }
}

fn pace_label(pace: Pace) -> String {
    match pace {
        Pace::Native => "Native".into(),
        Pace::Fixed { cps } => format!("{cps} chars/s · Fixed"),
        Pace::Natural { cps, .. } => format!("{cps} chars/s · Natural"),
    }
}

struct Endpoint {
    listener: UnixListener,
    _guard: SocketGuard,
}

impl Endpoint {
    fn bind(path: PathBuf) -> Result<Self> {
        remove_stale_socket(&path)?;
        let listener = UnixListener::bind(&path)?;
        let guard = SocketGuard::new(path.clone())?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            _guard: guard,
        })
    }
}

pub(super) struct Server {
    endpoint: Option<Endpoint>,
    client: Option<Client>,
    last: std::collections::BTreeMap<String, &'static str>,
    cleanup: std::collections::BTreeMap<String, Cleanup>,
    root: PathBuf,
    create: Box<dyn Fn() -> Result<Emit>>,
    observer: Option<thread::JoinHandle<()>>,
    monitor: fn(String, mpsc::SyncSender<Instant>),
    window: Instant,
    remaining: u32,
    pub notice: Option<&'static str>,
    pub feedback_notice: Option<(String, String)>,
}

impl Default for Server {
    fn default() -> Self {
        Self {
            endpoint: None,
            client: None,
            last: Default::default(),
            cleanup: Default::default(),
            root: "/sys".into(),
            create: Box::new(keyboard),
            observer: None,
            monitor: afsun::hardware::vendor::monitor_bluetooth_presence,
            window: Instant::now(),
            remaining: REQUESTS,
            notice: None,
            feedback_notice: None,
        }
    }
}

impl Server {
    /// Applies a runtime action only to an already approved text grant.
    /// Returns user-facing notice content when the action changed a session.
    pub fn rhythm_action(&mut self, action: &str) -> Option<(&'static str, String)> {
        if action == "cancel" {
            let active_text = self
                .binding()
                .is_some_and(|binding| binding.grant.is_some() && binding.stream.is_some());
            if active_text {
                self.end(Err("stream_cancelled"));
                return Some((
                    "Afsun — Stream cancelled",
                    "External text session ended".into(),
                ));
            }
            return None;
        }
        let client = self.client.as_mut()?;
        let binding = client.binding.as_mut()?;
        binding.grant.as_ref()?;
        let stream = binding.stream.as_mut()?;
        if matches!(action, "pause" | "resume" | "toggle_pause") {
            if !stream.pause_resume {
                return Some((
                    "Afsun — Pause unavailable",
                    "Producer did not negotiate pause_resume".into(),
                ));
            }
            let paused = match action {
                "pause" => true,
                "resume" => false,
                _ => !stream.paused,
            };
            if !stream.set_paused(paused, Instant::now()) {
                return None;
            }
            if stream.manual_step {
                binding.manual_spent = true;
            }
            let state = if paused { "paused" } else { "running" };
            if let Err(error) = reply(
                &mut client.socket,
                Ok(json!({"event":"session_state", "state":state})),
            ) {
                self.end(Err(error));
                return None;
            }
            return Some((
                if paused {
                    "Afsun — Typing paused"
                } else {
                    "Afsun — Typing resumed"
                },
                state.into(),
            ));
        }
        if matches!(action, "tolerance_up" | "tolerance_down") {
            if stream.manual_step
                && !binding
                    .producer_feedback
                    .as_ref()
                    .and_then(|f| f.manual.as_ref())
                    .is_some_and(|m| m.tolerance_enabled == Some(true))
            {
                return None;
            }
            if !stream.producer_controls {
                return Some((
                    "Afsun — Producer controls unavailable",
                    "Producer did not negotiate producer_controls".into(),
                ));
            }
            if !stream.allow_control(Instant::now()) {
                return Some((
                    "Afsun — Producer controls limited",
                    "Excess inference tolerance turns were discarded".into(),
                ));
            }
            let direction = if action == "tolerance_up" {
                "up"
            } else {
                "down"
            };
            if let Err(error) = reply(
                &mut client.socket,
                Ok(
                    json!({"event":"producer_control","control":{"type":"inference_tolerance","direction":direction}}),
                ),
            ) {
                self.end(Err(error));
                return None;
            }
            // The dial event is only a request; confirmed values arrive from
            // the producer through producer_status feedback.
            return None;
        }
        if action == "token_step" {
            if !stream.manual_step || !stream.producer_controls {
                return None;
            }
            let manual = binding
                .producer_feedback
                .as_ref()
                .and_then(|f| f.manual.as_ref())?;
            let ready_id = manual.ready_id?;
            let waiting = manual.phase == "waiting";
            if !waiting || binding.manual_spent || !stream.allow_control(Instant::now()) {
                return None;
            }
            binding.manual_spent = true;
            if let Err(error) = reply(
                &mut client.socket,
                Ok(
                    json!({"event":"producer_control","control":{"type":"token_step","ready_id":ready_id}}),
                ),
            ) {
                self.end(Err(error));
            }
            return None;
        }
        let pace = stream.change_pace(action, Instant::now())?;
        if pace == Pace::Native {
            Some(("Afsun — Native speed", "Native typing mode".into()))
        } else {
            Some(("Afsun — Typing speed", pace_label(pace)))
        }
    }

    fn link_ready(&mut self) -> Check<bool> {
        self.client
            .as_mut()
            .and_then(|c| c.binding.as_mut())
            .and_then(|b| b.link.as_mut())
            .map_or(Ok(true), Link::refresh)
    }

    fn binding(&self) -> Option<&Binding> {
        self.client.as_ref()?.binding.as_ref()
    }

    pub fn configure(&mut self, cfg: &Config, live: bool) {
        if self.binding().is_some_and(|b| {
            !cfg.external_keyboard.contains(&b.device)
                || b.stream
                    .as_ref()
                    .is_some_and(|s| s.policy_changed(cfg, &b.device))
        }) {
            self.end(Err(REVOKED));
        }
        if let Some(b) = self.client.as_mut().and_then(|c| c.binding.as_mut())
            && let Some(s) = &mut b.stream
        {
            let pace = cfg
                .streaming
                .get(&b.device)
                .copied()
                .unwrap_or_default()
                .pace;
            if s.settings.pace != pace {
                s.settings.pace = pace;
                s.due = Instant::now().max(s.window);
            }
        }
        self.cleanup
            .retain(|id, _| cfg.external_keyboard.contains(id));
        self.last.retain(|id, _| cfg.external_keyboard.contains(id));
        if !live || cfg.external_keyboard.is_empty() {
            self.end(Err(REVOKED));
            self.endpoint = None;
        } else if self.endpoint.is_none() {
            match super::socket_location()
                .and_then(|path| Endpoint::bind(path.with_file_name("external.sock")))
            {
                Ok(endpoint) => self.endpoint = Some(endpoint),
                Err(error) => eprintln!("external input unavailable: {error}"),
            }
        }
    }

    pub fn check(&mut self, cfg: &Config, snapshot: Option<&Inventory>) {
        if let Some(binding) = self.binding()
            && snapshot
                .and_then(|s| verify(cfg, s, &binding.device))
                .as_ref()
                != Some(&binding.presence)
        {
            self.end(Err(REVOKED));
        }
    }

    pub fn lost(&mut self, id: &str) {
        if self.binding().is_some_and(|b| b.device == id) {
            self.end(Err(REVOKED));
        }
    }

    pub fn shutdown(&mut self) {
        self.end(Err(REVOKED));
        self.endpoint = None;
    }

    fn end(&mut self, result: Check<Value>) {
        self.feedback_notice = None;
        let detected_monotonic_ns = monotonic_ns();
        let Some(mut client) = self.client.take() else {
            return;
        };
        if let Some(binding) = client.binding.take() {
            let revoked = monotonic_ns();
            let active = binding.grant.is_some();
            drop(binding.grant);
            if active {
                let destroyed = monotonic_ns();
                self.cleanup.insert(
                    binding.device.clone(),
                    Cleanup {
                        detected_monotonic_ns,
                        revoke_ns: revoked.saturating_sub(detected_monotonic_ns),
                        release_and_destroy_ns: destroyed.saturating_sub(revoked),
                    },
                );
                self.notice = Some("External keyboard session ended");
            }
            self.last.insert(
                binding.device,
                match result {
                    Err(UNAVAILABLE) => "virtual keyboard unavailable",
                    _ => "revoked",
                },
            );
        }
        let _ = reply(&mut client.socket, result);
    }

    pub fn status(&mut self, cfg: &Config, selected: Option<&str>) -> Vec<Status> {
        self.expire();
        let ids = selected.map_or_else(
            || cfg.external_keyboard.clone(),
            |id| [id.to_owned()].into(),
        );
        if ids.is_empty() {
            return vec![];
        }
        let snapshot = inventory::scan_sysfs(&self.root).ok();
        self.check(cfg, snapshot.as_ref());
        ids.into_iter()
            .map(|device| {
                let enabled = cfg.external_keyboard.contains(&device);
                let present = snapshot
                    .as_ref()
                    .and_then(|s| verify(cfg, s, &device))
                    .is_some();
                let binding = self.binding().filter(|b| b.device == device);
                let active = binding.is_some_and(|b| b.grant.is_some());
                let verifying = binding
                    .and_then(|b| b.link.as_ref())
                    .is_some_and(|l| l.confirmed.is_none());
                let authorization = if !enabled {
                    "disabled"
                } else if self.endpoint.is_none() {
                    "endpoint unavailable"
                } else if active {
                    "authorized"
                } else if verifying {
                    "checking Bluetooth connection"
                } else if binding.is_some() {
                    "awaiting approval"
                } else if let Some(last) = self.last.get(&device) {
                    last
                } else if !present {
                    "physical device unavailable"
                } else {
                    "awaiting authorization"
                };
                let virtual_keyboard = if active {
                    "active"
                } else if authorization == "virtual keyboard unavailable" {
                    "unavailable"
                } else {
                    "absent"
                };
                let device_is_bluetooth = device.starts_with("0005-");
                Status {
                    paused: binding
                        .and_then(|b| b.stream.as_ref())
                        .is_some_and(|s| s.paused),
                    streaming: cfg.streaming.get(&device).copied().unwrap_or_default(),
                    capability: binding.map(|b| {
                        if b.stream.is_some() {
                            "text"
                        } else {
                            "keyboard"
                        }
                        .into()
                    }),
                    stream_layout: binding
                        .and_then(|b| b.stream.as_ref().map(|s| s.settings.layout)),
                    pending_chars: binding
                        .and_then(|b| b.stream.as_ref())
                        .map_or(0, |s| s.queue.len()),
                    effective_pace: binding
                        .filter(|b| b.grant.is_some())
                        .and_then(|b| b.stream.as_ref().map(|s| s.settings.pace)),
                    pace_temporary: binding
                        .filter(|b| b.grant.is_some())
                        .and_then(|b| b.stream.as_ref())
                        .is_some_and(Stream::pace_temporary),
                    inference_tolerance: binding
                        .filter(|b| b.grant.is_some())
                        .and_then(|b| b.producer_feedback.as_ref().map(|f| f.tolerance)),
                    inference_uncertainty: binding
                        .filter(|b| b.grant.is_some())
                        .and_then(|b| b.producer_feedback.as_ref().and_then(|f| f.uncertainty)),
                    inference_generation: binding
                        .filter(|b| b.grant.is_some())
                        .and_then(|b| b.producer_feedback.as_ref().and_then(|f| f.generation)),
                    producer_state: binding
                        .filter(|b| b.grant.is_some())
                        .and_then(|b| b.producer_feedback.as_ref().and_then(|f| f.state.clone())),
                    manual_phase: binding.and_then(|b| {
                        b.producer_feedback
                            .as_ref()?
                            .manual
                            .as_ref()
                            .map(|m| m.phase.clone())
                    }),
                    manual_committed: binding.and_then(|b| {
                        b.producer_feedback
                            .as_ref()?
                            .manual
                            .as_ref()
                            .map(|m| m.committed)
                    }),
                    manual_last_id: binding.and_then(|b| b.manual_last_id),
                    manual_result: binding.and_then(|b| b.manual_result.clone()),
                    last_cleanup: self.cleanup.get(&device).cloned(),
                    device,
                    enabled,
                    presence: if present && device_is_bluetooth && binding.is_none() {
                        "HID present, link unchecked"
                    } else if verifying {
                        "checking link"
                    } else if present {
                        "connected"
                    } else {
                        "unavailable or unverified"
                    }
                    .into(),
                    authorization: authorization.into(),
                    virtual_keyboard: virtual_keyboard.into(),
                    approval: binding
                        .filter(|_| !active && !verifying)
                        .map(|b| b.approval.clone()),
                    sessions: usize::from(active),
                    peer_pid: self
                        .client
                        .as_ref()
                        .filter(|_| binding.is_some())
                        .and_then(|c| peer_pid(&c.socket)),
                }
            })
            .collect()
    }

    pub fn revoke(&mut self, id: &str) -> Result<String> {
        if !self.binding().is_some_and(|b| b.device == id) {
            return Err("no pending or active session for this device".into());
        }
        self.end(Err(REVOKED));
        Ok("External authorization revoked".into())
    }

    pub fn approve(&mut self, cfg: &Config, id: &str, code: &str) -> Result<String> {
        self.expire();
        if !cfg.external_keyboard.contains(id)
            || !self
                .binding()
                .is_some_and(|b| b.device == id && b.approval == code && b.grant.is_none())
        {
            return Err("no matching pending keyboard request".into());
        }
        let snapshot = inventory::scan_sysfs(&self.root).ok();
        self.check(cfg, snapshot.as_ref());
        match self.link_ready() {
            Ok(true) => (),
            Ok(false) => return Err("Bluetooth verification pending, retry approval".into()),
            Err(e) => {
                self.end(Err(e));
                return Err(e.into());
            }
        }
        let client = self.client.as_mut().ok_or(REVOKED)?;
        let binding = client.binding.as_mut().unwrap();
        let mut data = if let Some(stream) = &mut binding.stream {
            if let Err(error) = stream.monitor(snapshot.as_ref().ok_or(REVOKED)?, id) {
                self.end(Err(error));
                return Err(error.into());
            }
            stream.capabilities()
        } else {
            json!({"capabilities":["keyboard"]})
        };
        let session = nonce()?;
        data["session"] = json!(session);
        let emit = match (self.create)() {
            Ok(emit) => emit,
            Err(error) => {
                self.end(Err(UNAVAILABLE));
                return Err(format!("cannot create external keyboard: {error}").into());
            }
        };
        client.binding.as_mut().unwrap().grant = Some(Grant {
            session: session.clone(),
            held: vec![],
            emit,
        });
        if let Err(error) = reply(&mut client.socket, Ok(data)) {
            self.end(Err(error));
            return Err(error.into());
        }
        self.notice = Some("External keyboard authorized");
        Ok("External keyboard authorized for this connection".into())
    }

    fn expire(&mut self) {
        if let Err(error) = self.link_ready() {
            self.end(Err(error));
        }
        if let Some(client) = &self.client
            && client.since.elapsed() >= WAIT
            && client.binding.as_ref().is_none_or(|b| b.grant.is_none())
        {
            self.end(Err("approval_timeout"));
        }
    }

    pub fn polls(&self) -> [libc::pollfd; 3] {
        let poll = |fd| libc::pollfd {
            fd,
            events: libc::POLLIN | libc::POLLRDHUP,
            revents: 0,
        };
        [
            poll(
                self.endpoint
                    .as_ref()
                    .map_or(-1, |e| e.listener.as_raw_fd()),
            ),
            poll(self.client.as_ref().map_or(-1, |c| c.socket.as_raw_fd())),
            poll(
                self.binding()
                    .and_then(|b| b.stream.as_ref()?.observer.as_ref())
                    .map_or(-1, AsRawFd::as_raw_fd),
            ),
        ]
    }

    pub fn service(&mut self, cfg: &Config, ready: &[libc::pollfd]) {
        self.expire();
        if ready[2].revents != 0
            && let Err(error) = self.observe(ready[2].revents)
        {
            self.end(Err(error));
        }
        if let Some(client) = &mut self.client
            && ready[1].revents != 0
        {
            if ready[1].revents & !libc::POLLIN != 0 {
                self.end(Err("client_disconnected"));
            } else {
                match client.receive() {
                    Ok(Some(request)) => {
                        if let Err(error) = self.process(cfg, request) {
                            self.end(Err(error));
                        }
                    }
                    Ok(None) => (),
                    Err(error) => self.end(Err(error)),
                }
            }
        }
        if ready[1].revents == 0
            && let Err(error) = self.advance(cfg, Instant::now())
        {
            self.end(Err(error));
        }
        if ready[0].revents != 0
            && let Some(endpoint) = &self.endpoint
            && let Ok((mut socket, _)) = endpoint.listener.accept()
            && socket.set_nonblocking(true).is_ok()
        {
            if self.client.is_some() {
                let _ = reply(&mut socket, Err("busy"));
            } else {
                self.client = Some(Client {
                    socket,
                    buffer: vec![],
                    since: Instant::now(),
                    binding: None,
                });
            }
        }
    }

    fn process(&mut self, cfg: &Config, request: Request) -> Check<()> {
        if matches!(request, Request::Cancel {} | Request::Close {}) {
            self.end(Ok(json!({"closed":true})));
            return Ok(());
        }
        if self.window.elapsed() >= Duration::from_secs(1) {
            self.remaining = REQUESTS;
            self.window = Instant::now();
        }
        if !matches!(request, Request::Text { .. }) {
            self.remaining = self.remaining.checked_sub(1).ok_or("rate_limit")?;
        }
        if let Request::Open {
            device,
            capability,
            layout,
            features,
        } = request
        {
            if self.binding().is_some() {
                return Err("already_open");
            }
            let device = match (capability.as_str(), device) {
                ("keyboard", Some(id)) if layout.is_none() => id,
                ("text", Some(id)) => id,
                ("text", None) => cfg
                    .streaming
                    .iter()
                    .find(|(_, s)| s.default_device)
                    .map(|(id, _)| id.clone())
                    .ok_or("no_default_device")?,
                _ => return Err("capability_denied"),
            };
            if !cfg.external_keyboard.contains(&device) {
                return Err("disabled");
            }
            let presence = inventory::scan_sysfs(&self.root)
                .ok()
                .and_then(|s| verify(cfg, &s, &device))
                .ok_or("device_unavailable")?;
            if capability == "text"
                && cfg.streaming.get(&device).is_some_and(|s| s.stop_on_press)
                && presence.driver == "usb-mouse"
            {
                return Err("press_monitor_unavailable");
            }
            let stream = (capability == "text").then(|| {
                let mut stream = Stream::new(cfg, &device, layout);
                stream.pause_resume = features.iter().any(|f| f == "pause_resume");
                stream.producer_controls = features.iter().any(|f| f == "producer_controls");
                stream.producer_status = features.iter().any(|f| f == "producer_status");
                stream.manual_step = features.iter().any(|f| f == "manual_step_v1")
                    && stream.pause_resume
                    && stream.producer_controls
                    && stream.producer_status;
                stream
            });
            let link = if let Some(address) = presence.bluetooth.clone() {
                if self
                    .observer
                    .as_ref()
                    .is_some_and(|worker| !worker.is_finished())
                {
                    return Err("bluetooth_busy");
                }
                let monitor = self.monitor;
                let (tx, updates) = mpsc::sync_channel(4);
                self.observer = Some(
                    thread::Builder::new()
                        .spawn(move || monitor(address, tx))
                        .map_err(|_| "monitor_unavailable")?,
                );
                Some(Link {
                    updates,
                    confirmed: None,
                })
            } else {
                None
            };
            let approval = nonce()?;
            let client = self.client.as_mut().unwrap();
            client.binding = Some(Binding {
                stream,
                link,
                device,
                presence,
                approval: approval.clone(),
                grant: None,
                producer_feedback: None,
                manual_max_id: 0,
                manual_spent: false,
                manual_last_id: None,
                manual_result: None,
            });
            return reply(&mut client.socket, Ok(json!({"pending":approval})));
        }
        let binding = self.binding().ok_or("unauthorized")?;
        if binding.grant.is_none() {
            return Err("unauthorized");
        }
        // Recheck immediately before dispatch, including collisions and new
        // input instances that appeared between regular fleet snapshots.
        let snapshot = inventory::scan_sysfs(&self.root).map_err(|_| REVOKED)?;
        if !cfg.external_keyboard.contains(&binding.device)
            || verify(cfg, &snapshot, &binding.device).as_ref() != Some(&binding.presence)
            || !self.link_ready()?
            || stopping()
        {
            return Err(REVOKED);
        }
        let client = self.client.as_mut().unwrap();
        let b = client.binding.as_mut().unwrap();
        if let Some(stream) = &mut b.stream {
            let mut feedback_notice = None;
            let session = &b.grant.as_ref().unwrap().session;
            let response = match request {
                Request::ProducerStatus {
                    session: id,
                    tolerance,
                    uncertainty,
                    generation,
                    state,
                    manual,
                } => {
                    if id != *session {
                        return Err("stale_session");
                    }
                    if !stream.producer_status {
                        return Err("producer_status_not_negotiated");
                    }
                    if manual.is_some() && !stream.manual_step {
                        return Err("manual_step_not_negotiated");
                    }
                    if let Some(manual) = &manual {
                        manual.validate()?;
                    } else if stream.manual_step {
                        b.manual_spent = true;
                    }
                    let manual = manual.or_else(|| {
                        if !stream.manual_step {
                            return None;
                        }
                        let mut latest = b
                            .producer_feedback
                            .as_ref()
                            .and_then(|f| f.manual.clone())?;
                        latest.tolerance_enabled = None;
                        Some(latest)
                    });
                    let feedback = ProducerFeedback {
                        tolerance,
                        uncertainty,
                        generation,
                        state: manual
                            .as_ref()
                            .map(|m| match m.phase.as_str() {
                                "waiting" | "blocked" => "paused".into(),
                                "generating" | "output" => "generating".into(),
                                _ => "idle".into(),
                            })
                            .or(state),
                        manual,
                    };
                    feedback.validate()?;
                    let mut body = format!("{:.0}%", feedback.tolerance * 100.0);
                    if let Some(value) = feedback.uncertainty {
                        body.push_str(&format!("\nUncertainty: {:.2}%", value * 100.0));
                    }
                    if let Some(state) = &feedback.state {
                        body.push_str(&format!(
                            "\n{}",
                            match state.as_str() {
                                "generating" => "Generating",
                                "paused" => "Paused",
                                _ => "Idle",
                            }
                        ));
                    }
                    if let Some(manual) = &feedback.manual {
                        if let Some(id) = manual.ready_id {
                            if id < b.manual_max_id {
                                return Err("invalid_producer_status");
                            }
                            if id > b.manual_max_id {
                                b.manual_max_id = id;
                                b.manual_spent = false;
                            }
                        } else {
                            b.manual_spent = true;
                        }
                        if let (Some(id), Some(result)) = (manual.last_id, manual.result.as_deref())
                        {
                            if b.manual_last_id.is_some_and(|old_id| id < old_id)
                                || (b.manual_last_id == Some(id)
                                    && b.manual_result.as_deref() == Some("accepted")
                                    && result != "accepted")
                            {
                                return Err("invalid_producer_status");
                            }
                            b.manual_last_id = Some(id);
                            b.manual_result = Some(result.into());
                            if result == "accepted" && id == b.manual_max_id {
                                b.manual_spent = true;
                            }
                        }
                        body = format!("Manual Inference\nGenerated tokens: {}", manual.committed);
                        if manual.phase == "waiting" && !b.manual_spent {
                            body = format!(
                                "Manual Inference\nReady for next token\nGenerated tokens: {}",
                                manual.committed
                            );
                        }
                        if manual.result.as_deref() == Some("discarded") {
                            body = format!(
                                "Manual Inference\nWaiting — turn discarded\nGenerated tokens: {}",
                                manual.committed
                            );
                        }
                        feedback_notice = Some(("Afsun — Manual Inference".into(), body));
                    } else {
                        feedback_notice = Some(("Afsun — Inference Tolerance".into(), body));
                    }
                    b.producer_feedback = Some(feedback);
                    json!({"accepted":true})
                }
                Request::Capabilities { session: id } | Request::Text { session: id, .. }
                    if id != *session =>
                {
                    return Err("stale_session");
                }
                Request::Capabilities { .. } if stream.pause_resume => stream.capabilities(),
                _ if !stream.queue.is_empty() => return Err("queue_full"),
                Request::Capabilities { .. } => stream.capabilities(),
                Request::Text { text, .. } => stream.accept(&text, Instant::now())?,
                _ => return Err("capability_denied"),
            };
            let result = reply(&mut client.socket, Ok(response));
            if result.is_ok() {
                self.feedback_notice = feedback_notice;
            }
            return result;
        }
        let data = client
            .binding
            .as_mut()
            .unwrap()
            .grant
            .as_mut()
            .unwrap()
            .execute(request)?;
        reply(&mut client.socket, Ok(data))
    }
}

pub(crate) fn inspect(cfg: &Config, live: bool, selected: Option<&str>) -> Result<Vec<Status>> {
    if !live {
        return Ok(Server::default().status(cfg, selected));
    }
    let request = selected.map_or_else(
        || "external status".to_owned(),
        |id| format!("external status {id}"),
    );
    Ok(serde_json::from_str(&super::client(&request)?)?)
}

pub(crate) fn summary(rows: &[Status]) -> String {
    if rows.is_empty() {
        return "External access · disabled".into();
    }
    rows.iter()
        .map(|s| format!("{}\n{}", s.device, s.describe()))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod rhythm_action_tests {
    use super::Server;

    #[test]
    fn stream_actions_without_an_active_text_session_are_harmless() {
        let mut server = Server::default();
        for action in ["speed_up", "speed_down", "native_speed", "cancel"] {
            assert!(server.rhythm_action(action).is_none());
        }
    }
}

#[cfg(test)]
#[path = "../../tests/support/inventory.rs"]
mod fixtures;
#[cfg(test)]
#[path = "../../tests/support/external.rs"]
mod tests;
