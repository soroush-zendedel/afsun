pub(crate) mod external;
use afsun::{
    Result,
    config::{Config, button},
    devices::{self, runtime::Fleet},
    engine::{Engine, Event},
    hardware::{
        Decoder, Managed, Remote, binding,
        inventory::{self, Control, Driver as _, Input, Session as _},
    },
    output::uinput::Output,
};
use std::{
    env, fs,
    io::{self, Read, Seek, SeekFrom, Write},
    os::fd::AsRawFd,
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

static STOP: AtomicBool = AtomicBool::new(false);
const SHUTDOWN_DIAGNOSTIC_TIMEOUT: Duration = Duration::from_secs(10);
extern "C" fn interrupt(_: i32) {
    STOP.store(true, Ordering::Relaxed)
}
pub fn signals() {
    // SAFETY: the handler only stores a flag and remains installed until process exit.
    unsafe {
        for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            libc::signal(sig, interrupt as *const () as libc::sighandler_t);
        }
    }
}
pub fn stopping() -> bool {
    STOP.load(Ordering::Relaxed)
}
fn socket_path(create: bool) -> Result<PathBuf> {
    let root = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or(crate::cli::home()?.join(".cache"));
    let dir = root.join("afsun");
    if create {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)?;
    } else if !dir.try_exists()? {
        return Ok(dir.join("control.sock"));
    }
    let m = fs::symlink_metadata(&dir)?;
    // SAFETY: geteuid has no preconditions.
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
        return Err("need private, user-owned runtime directory".into());
    }
    Ok(dir.join("control.sock"))
}
pub fn client(request: &str) -> Result<String> {
    let stream = UnixStream::connect(socket_path(true)?)
        .map_err(|e| format!("cannot connect to afsun daemon: {e}"))?;
    exchange(stream, request)
}

pub(crate) fn socket_location() -> Result<PathBuf> {
    socket_path(false)
}

pub(crate) fn status_readonly() -> Result<String> {
    read_only_request("status")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Lifecycle {
    Running,
    Stopped,
    Starting,
    ShuttingDown,
    Unresponsive { pid: u32 },
}

/// Determine daemon lifecycle without creating files or changing locks.
/// IPC is authoritative for a running daemon; `/proc/locks` distinguishes a
/// stopped daemon from a process that still owns the lock but no longer serves.
pub(crate) fn lifecycle() -> Result<Lifecycle> {
    if status_readonly().is_ok() {
        return Ok(Lifecycle::Running);
    }
    let socket = socket_path(false)?;
    let lock_path = socket.with_extension("lock");
    let metadata = match fs::symlink_metadata(&lock_path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Lifecycle::Stopped);
        }
        Err(error) => return Err(error.into()),
    };
    // Refuse to infer state from a replaced or unsafe lock path.
    if !metadata.is_file() || metadata.uid() != unsafe { libc::geteuid() } || metadata.nlink() != 1
    {
        return Err("refusing unsafe daemon lock file while checking status".into());
    }
    let pid = lock_holder(&fs::read_to_string("/proc/locks")?, &metadata);
    let marker = read_lock_marker(&lock_path, &metadata).unwrap_or_default();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    Ok(classify_lifecycle(false, pid, &marker, now))
}

fn classify_lifecycle(
    ipc_responsive: bool,
    holder: Option<u32>,
    marker: &str,
    now: u64,
) -> Lifecycle {
    if ipc_responsive {
        return Lifecycle::Running;
    }
    let Some(pid) = holder else {
        return Lifecycle::Stopped;
    };
    let (phase, timestamp) = marker
        .split_once(' ')
        .and_then(|(phase, timestamp)| timestamp.parse::<u64>().ok().map(|time| (phase, time)))
        .unwrap_or(("", 0));
    let recent = now.saturating_sub(timestamp) <= 10;
    match (phase, recent) {
        ("starting", true) => Lifecycle::Starting,
        ("shutting-down", true) => Lifecycle::ShuttingDown,
        _ => Lifecycle::Unresponsive { pid },
    }
}

fn lock_holder(proc_locks: &str, metadata: &fs::Metadata) -> Option<u32> {
    let device = format!(
        "{:02x}:{:02x}:{}",
        libc::major(metadata.dev()),
        libc::minor(metadata.dev()),
        metadata.ino()
    );
    proc_locks.lines().find_map(|line| {
        let fields = line.split_whitespace().collect::<Vec<_>>();
        if fields.get(1) != Some(&"FLOCK") || fields.get(5) != Some(&device.as_str()) {
            return None;
        }
        fields.get(4)?.parse().ok()
    })
}

fn read_lock_marker(path: &Path, expected: &fs::Metadata) -> io::Result<String> {
    let mut file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
        .open(path)?;
    let actual = file.metadata()?;
    if actual.dev() != expected.dev() || actual.ino() != expected.ino() {
        return Err(io::Error::other("daemon lock changed while reading status"));
    }
    let mut marker = String::new();
    file.read_to_string(&mut marker)?;
    Ok(marker)
}

fn write_lock_marker(lock: &mut fs::File, phase: &str) -> io::Result<()> {
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    lock.set_len(0)?;
    lock.seek(SeekFrom::Start(0))?;
    writeln!(lock, "{phase} {timestamp}")?;
    lock.sync_data()
}

fn read_only_request(request: &str) -> Result<String> {
    let socket = socket_path(false)?;
    let stream = UnixStream::connect(&socket)
        .map_err(|e| format!("daemon is not reachable at {}: {e}", socket.display()))?;
    exchange(stream, request)
}

/// Structured fields from the daemon's private device-state IPC response.
/// Unlike `status`, this response is a fixed tabular protocol for clients.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ManagedDeviceState {
    pub id: String,
    pub name: String,
    pub transport: String,
    pub state: String,
    pub profile: String,
    pub capabilities: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RuntimeDeviceSettings {
    pub id: String,
    pub profile: String,
    pub group: String,
    pub dial: String,
    pub reversal_ms: Option<u32>,
}

pub(crate) fn parse_managed_device_states(response: &str) -> Result<Vec<ManagedDeviceState>> {
    if response.trim() == "none" || response.trim().is_empty() {
        return Ok(Vec::new());
    }
    response
        .lines()
        .map(|line| {
            let fields = line.split('\t').collect::<Vec<_>>();
            if fields.len() != 6 {
                return Err("malformed managed-device state response".into());
            }
            Ok(ManagedDeviceState {
                id: fields[0].into(),
                name: fields[1].into(),
                transport: fields[2].into(),
                state: fields[3].into(),
                profile: fields[4].into(),
                capabilities: fields[5].into(),
            })
        })
        .collect()
}

pub(crate) fn managed_device_states() -> Result<Vec<ManagedDeviceState>> {
    let response = read_only_request("wizard list")?;
    parse_managed_device_states(&response)
}

pub(crate) fn active_device_settings(
    id: &str,
    reversal_applicable: bool,
) -> Result<Option<RuntimeDeviceSettings>> {
    let response = read_only_request(&format!("wizard runtime {id}"))?;
    parse_runtime_device_settings(&response, id, reversal_applicable)
}

pub(crate) fn parse_runtime_device_settings(
    response: &str,
    expected_id: &str,
    reversal_applicable: bool,
) -> Result<Option<RuntimeDeviceSettings>> {
    if response.trim() == "unavailable" {
        return Ok(None);
    }
    // The final reversal field is deliberately empty for keyboard sessions.
    // Strip line terminators only; trim_end() also removes the tab delimiter.
    let fields = response
        .trim_end_matches(['\r', '\n'])
        .split('\t')
        .collect::<Vec<_>>();
    if !(4..=5).contains(&fields.len()) {
        return Err("malformed active-device settings response".into());
    }
    if reversal_applicable && (fields.len() != 5 || fields[4].is_empty()) {
        return Err("active device is missing its effective reversal window".into());
    }
    if !reversal_applicable && fields.get(4).is_some_and(|value| !value.is_empty()) {
        return Err("non-filter device returned a reversal window".into());
    }
    let settings = RuntimeDeviceSettings {
        id: fields[0].into(),
        profile: fields[1].into(),
        group: fields[2].into(),
        dial: fields[3].into(),
        reversal_ms: if fields.get(4).is_none_or(|value| value.is_empty()) {
            None
        } else {
            Some(fields[4].parse()?)
        },
    };
    if settings.id != expected_id {
        return Err("active-device settings identity did not match request".into());
    }
    Ok(Some(settings))
}

fn exchange(mut stream: UnixStream, request: &str) -> Result<String> {
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.write_all(request.as_bytes())?;
    stream.shutdown(std::net::Shutdown::Write)?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply)?;
    if let Some(msg) = reply.strip_prefix("error ") {
        return Err(msg.to_owned().into());
    }
    if reply.is_empty() {
        return Err("empty daemon reply".into());
    }
    Ok(reply)
}

fn lock_socket(sock: &Path) -> Result<fs::File> {
    let lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
        .open(sock.with_extension("lock"))?;
    let metadata = lock.metadata()?;
    // SAFETY: geteuid has no preconditions. Refuse a substituted or foreign lock.
    if !metadata.is_file() || metadata.uid() != unsafe { libc::geteuid() } || metadata.nlink() != 1
    {
        return Err("refusing unsafe daemon lock file".into());
    }
    if metadata.mode() & 0o7777 != 0o600 {
        lock.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    lock.try_lock()
        .map_err(|_| "daemon already running or device update in progress")?;
    Ok(lock)
}

fn remove_stale_socket(sock: &Path) -> Result<()> {
    let metadata = match fs::symlink_metadata(sock) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    // SAFETY: geteuid has no preconditions. Only an owned socket in the private
    // runtime directory can be removed after the caller has acquired the lock.
    if !metadata.file_type().is_socket() || metadata.uid() != unsafe { libc::geteuid() } {
        return Err("refusing to replace a non-socket or foreign daemon path".into());
    }
    fs::remove_file(sock)?;
    Ok(())
}

pub fn device_command(path: &Path, args: &[&str]) -> Result<String> {
    if args
        .iter()
        .any(|s| s.is_empty() || s.chars().any(char::is_whitespace))
    {
        return Err("invalid device argument".into());
    }
    let read_only = matches!(
        args,
        [] | ["inspect" | "preview", _] | ["profiles", _, "list"]
    );
    let socket = socket_path(!read_only)?;
    match UnixStream::connect(&socket) {
        Ok(stream) => return exchange(stream, &format!("devices {}", args.join(" "))),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) => {}
        Err(e) => return Err(e.into()),
    }
    let _guard = if read_only {
        None
    } else {
        Some(lock_socket(&socket)?)
    };
    let cfg = if read_only && !path.try_exists()? {
        Config::initial()?
    } else {
        Config::load(path)?
    };
    Ok(devices::command(&cfg, args, path)?.0)
}

struct Session {
    external: external::Server,
    persisted: Config,
    fleet: Fleet<Managed>,
    commands: crate::activity::Commands,
    notifications: crate::notifications::Notifier,
    engine: Engine,
    decoder: Decoder,
    output: Option<Output>,
    remote: Option<Remote>,
    since: Instant,
    detail: String,
    wizard_capture: Option<WizardCapture>,
    wizard_serial: u64,
}

struct WizardCapture {
    token: String,
    device: String,
    started: Instant,
    last_poll: Instant,
    active: bool,
    result: Option<String>,
}
impl WizardCapture {
    fn lease_expired(&self) -> bool {
        self.last_poll.elapsed() > Duration::from_secs(3)
    }
}
impl Session {
    fn notify_selection_changes(
        &self,
        id: &str,
        before: (&str, &str, &str),
        after: (&str, &str, &str),
    ) {
        let Some(saved) = self
            .persisted
            .devices
            .as_ref()
            .and_then(|devices| devices.iter().find(|device| device.id == id))
        else {
            return;
        };
        for notice in crate::notifications::selection_notices(
            &saved.name,
            before,
            after,
            &self.engine.cfg.notifications,
        ) {
            self.notifications
                .event(&notice.key, &notice.title, &notice.body, true);
        }
    }

    fn selection(engine: &Engine) -> (String, String, String) {
        let (profile, group, mode) = engine.indices();
        let current = &engine.cfg.profiles[profile];
        (
            current.name.clone(),
            current.groups[group].name.clone(),
            current.modes[mode].name.clone(),
        )
    }

    fn persist_active_profile(&mut self, id: &str, profile: &str, path: &Path) -> Result<()> {
        if Config::load(path)? != self.persisted {
            return Err(
                "configuration changed on disk; active profile could not be persisted".into(),
            );
        }
        let mut next = self.persisted.clone();
        let entry = next
            .devices
            .as_mut()
            .and_then(|devices| devices.iter_mut().find(|device| device.id == id))
            .ok_or("active device is no longer saved")?;
        if !entry.profile_order.is_empty()
            && !entry.profile_order.iter().any(|name| name == profile)
        {
            return Err("active profile is not in this device's selectable profile list".into());
        }
        entry.profile = profile.to_owned();
        next.validate()?;
        next.save(path)?;
        self.persisted = next.clone();
        self.engine.cfg.devices = next.devices;
        self.fleet.note_profile_persisted(id, profile);
        Ok(())
    }

    fn press(
        engine: &mut Engine,
        commands: &mut crate::activity::Commands,
        since: Instant,
        simulate: bool,
        key: &str,
        stream_actions: &mut Vec<String>,
    ) -> Result<Vec<Event>> {
        Self::press_at(
            engine,
            commands,
            since.elapsed().as_micros().min(u128::from(u64::MAX)) as u64,
            simulate,
            key,
            stream_actions,
        )
    }

    fn press_at(
        engine: &mut Engine,
        commands: &mut crate::activity::Commands,
        now_us: u64,
        simulate: bool,
        key: &str,
        stream_actions: &mut Vec<String>,
    ) -> Result<Vec<Event>> {
        let p = &engine.cfg.profiles[engine.indices().0];
        let context = format!("{}/{}/{}", p.name, p.group, p.mode);
        let Some((binding, events)) = engine.activate(key, now_us)? else {
            return Ok(vec![]);
        };
        let status = Self::dispatch_binding(commands, &binding, simulate, stream_actions);
        if engine.cfg.log_limit != 0
            && let Err(e) = crate::activity::record(&context, key, &binding, status)
        {
            eprintln!("history unavailable: {e}");
        }
        Ok(events)
    }

    fn dispatch_binding(
        commands: &mut crate::activity::Commands,
        binding: &str,
        simulate: bool,
        stream_actions: &mut Vec<String>,
    ) -> &'static str {
        if let Some(action) = binding.strip_prefix("stream.") {
            stream_actions.push(action.to_owned());
            "runtime"
        } else {
            commands.dispatch(binding, simulate)
        }
    }

    fn emit(&mut self, events: Vec<Event>) -> Result<String> {
        if let Some(output) = &mut self.output
            && let Err(error) = output.send(&events)
        {
            // A failed release must not leave the virtual devices alive.
            STOP.store(true, Ordering::Relaxed);
            return Err(error);
        }
        Ok(format!("{events:?}"))
    }
    fn release(&mut self) -> Result<String> {
        if let Some(remote) = &mut self.remote {
            remote.reset();
        }
        self.decoder = Decoder::default();
        let events = self.engine.release_all();
        self.emit(events)
    }

    fn wizard_devices(&self, cfg: &Config) -> String {
        let lines = cfg
            .devices
            .iter()
            .flatten()
            .map(|saved| {
                let state = if !saved.enabled {
                    "disabled".to_owned()
                } else if self.fleet.active.contains_key(&saved.id) {
                    "connected".to_owned()
                } else if let Some(reason) = self.fleet.waiting.get(&saved.id) {
                    format!("paused: {}", reason.replace(['\t', '\n', '\r'], " "))
                } else {
                    "disconnected".to_owned()
                };
                let profile = self
                    .fleet
                    .active
                    .get(&saved.id)
                    .map(|active| {
                        let (pi, _, _) = active.engine.indices();
                        active.engine.cfg.profiles[pi].name.as_str()
                    })
                    .unwrap_or(saved.profile.as_str());
                let capabilities = match saved.driver.as_str() {
                    afsun::hardware::RemoteDriver::ID
                    | afsun::hardware::RemoteDriver::BLUETOOTH_ID => {
                        afsun::devices::remote_controls(saved.remote_mode)
                    }
                    afsun::hardware::keyboard::Keyboard::ID => "keyboard keys",
                    afsun::hardware::mouse::Mouse::ID => "mouse buttons, wheels",
                    _ => "unsupported",
                };
                let capabilities = format!("configured controls: {capabilities}");
                format!(
                    "{}\t{}\t{}\t{}\t{}\t{}",
                    saved.id,
                    saved.name.replace(['\t', '\n', '\r'], " "),
                    if saved.driver == afsun::hardware::RemoteDriver::BLUETOOTH_ID {
                        "Bluetooth"
                    } else if saved.driver == afsun::hardware::RemoteDriver::ID {
                        "USB"
                    } else if saved.id.starts_with("0003-062a-4101") {
                        "USB wireless receiver"
                    } else {
                        "USB"
                    },
                    state,
                    profile,
                    capabilities
                )
            })
            .collect::<Vec<_>>();
        if lines.is_empty() {
            "none".into()
        } else {
            lines.join("\n")
        }
    }

    fn wizard_runtime(&self, id: &str, cfg: &Config) -> String {
        let Some(active) = self.fleet.active.get(id) else {
            return "unavailable".into();
        };
        let (profile_index, group_index, mode_index) = active.engine.indices();
        let profile = &active.engine.cfg.profiles[profile_index];
        let saved = cfg.devices.iter().flatten().find(|device| device.id == id);
        let reversal = saved.and_then(|device| {
            if device.driver == afsun::hardware::mouse::Mouse::ID {
                Some(active.engine.cfg.wheel_reversal_ms)
            } else if device.driver == afsun::hardware::RemoteDriver::ID
                || device.driver == afsun::hardware::RemoteDriver::BLUETOOTH_ID
            {
                Some(profile.dial_reversal_ms)
            } else {
                None
            }
        });
        format!(
            "{}\t{}\t{}\t{}\t{}",
            id,
            profile.name.replace(['\t', '\n', '\r'], " "),
            profile.groups[group_index]
                .name
                .replace(['\t', '\n', '\r'], " "),
            profile.modes[mode_index]
                .name
                .replace(['\t', '\n', '\r'], " "),
            reversal.map_or_else(String::new, |value| value.to_string())
        )
    }

    fn wizard_binding(
        &self,
        id: &str,
        control: &str,
        requested_profile: Option<&str>,
        cfg: &Config,
    ) -> Result<String> {
        let active = self.fleet.active.get(id).ok_or("device is not active")?;
        let saved = cfg
            .devices
            .iter()
            .flatten()
            .find(|device| device.id == id)
            .ok_or("device is not saved")?;
        let mut effective = saved.configuration(cfg);
        let profile_name = requested_profile.unwrap_or(&active.engine.cfg.active_profile);
        if !effective
            .device_profile_order
            .as_ref()
            .is_some_and(|profiles| profiles.iter().any(|name| name == profile_name))
        {
            return Err(format!("profile {profile_name} is not assigned to this device").into());
        }
        effective.active_profile = profile_name.into();
        let profile = effective
            .profiles
            .iter()
            .find(|profile| profile.name == profile_name)
            .ok_or("requested device profile is unavailable")?;
        let gi = profile
            .groups
            .iter()
            .position(|group| group.name == profile.group)
            .ok_or("requested device profile group is unavailable")?;
        let mi = profile
            .modes
            .iter()
            .position(|mode| mode.name == profile.mode)
            .ok_or("requested device profile dial mode is unavailable")?;
        let profile_override = saved.profile_overrides.get(&profile.name);
        let macro_action = profile.groups[gi]
            .macros
            .get(control)
            .map(|definition| format!("Sequential macro ({} steps)", definition.steps.len()));
        let action = macro_action.as_deref().or_else(|| match control {
            "+" => Some(profile.modes[mi].clockwise.as_str()),
            "-" => Some(profile.modes[mi].counterclockwise.as_str()),
            "DIAL_PRESS" => Some(profile.center.as_str()),
            _ => profile.groups[gi].buttons.get(control).map(String::as_str),
        });
        let (action, source) = if profile_override
            .is_some_and(|override_| override_.macros.contains_key(control))
        {
            (action.unwrap_or("disabled"), "device profile macro")
        } else if saved.macros.contains_key(control) {
            (action.unwrap_or("disabled"), "device all-profile macro")
        } else if profile.groups[gi].macros.contains_key(control) {
            (action.unwrap_or("disabled"), "inherited from profile")
        } else if profile_override.is_some_and(|override_| override_.bindings.contains_key(control))
        {
            (action.unwrap_or("disabled"), "device profile override")
        } else if saved.bindings.contains_key(control) {
            (action.unwrap_or("disabled"), "device all-profile override")
        } else if let Some(action) = action {
            (action, "inherited from profile")
        } else if matches!(
            saved.driver.as_str(),
            afsun::hardware::keyboard::Keyboard::ID | afsun::hardware::mouse::Mouse::ID
        ) {
            ("Native passthrough", "unmapped control")
        } else {
            ("Unbound", "no profile binding")
        };
        let profile_repeat = profile.groups[gi].repeat.get(control).copied();
        let (repeat, repeat_source) = if let Some(policy) = profile_override
            .and_then(|override_| override_.repeat.get(control))
            .copied()
        {
            (Some(policy), "device profile override")
        } else if let Some(policy) = saved.repeat.get(control).copied() {
            (Some(policy), "device all-profile override")
        } else if let Some(policy) = profile_repeat {
            (Some(policy), "inherited from profile")
        } else {
            (None, "application default")
        };
        let (enabled, delay, interval) = repeat.map_or((false, 300, 100), |policy| {
            (
                policy.repeat_enabled,
                policy.repeat_delay_ms,
                policy.repeat_interval_ms,
            )
        });
        let cycle = profile.groups[gi].cycles.get(control);
        let cycle_repeat = profile.groups[gi]
            .cycle_repeat
            .get(control)
            .copied()
            .unwrap_or_default();
        let cycle_repeat_source = if profile_override
            .is_some_and(|override_| override_.cycle_repeat.contains_key(control))
        {
            "device profile override"
        } else if saved.cycle_repeat.contains_key(control) {
            "device all-profile override"
        } else if profile.groups[gi].cycle_repeat.contains_key(control) {
            "inherited from profile"
        } else {
            "application default"
        };
        let cycle_repeat_name = match cycle_repeat.mode {
            afsun::config::CycleRepeatMode::Native => "native",
            afsun::config::CycleRepeatMode::None => "none",
            afsun::config::CycleRepeatMode::Cycle => "cycle",
        };
        let fallback = if cycle.is_some() {
            profile_override
                .and_then(|override_| override_.bindings.get(control))
                .or_else(|| saved.bindings.get(control))
                .map(String::as_str)
                .or_else(|| match control {
                    "+" => Some(profile.modes[mi].clockwise.as_str()),
                    "-" => Some(profile.modes[mi].counterclockwise.as_str()),
                    _ => profile.groups[gi].buttons.get(control).map(String::as_str),
                })
                .unwrap_or({
                    if matches!(
                        saved.driver.as_str(),
                        afsun::hardware::keyboard::Keyboard::ID | afsun::hardware::mouse::Mouse::ID
                    ) {
                        "Native passthrough"
                    } else {
                        "Unbound"
                    }
                })
        } else {
            action
        };
        let cycle_source = if profile_override
            .is_some_and(|override_| override_.disabled_cycles.contains(control))
        {
            "disabled by device-profile override"
        } else if profile_override.is_some_and(|override_| override_.cycles.contains_key(control)) {
            "device profile override"
        } else if saved.disabled_cycles.contains(control) {
            "disabled by global device override"
        } else if saved.cycles.contains_key(control) {
            "global device override"
        } else if cycle.is_some() {
            "inherited from profile"
        } else {
            "none"
        };
        let action = cycle.map_or(action.to_owned(), |actions| {
            format!("Cycle ({} actions)", actions.len())
        });
        let source = if cycle.is_some() {
            cycle_source
        } else {
            source
        };
        Ok(format!(
            "{action}\t{source}\t{}\t{}\t{delay}\t{interval}\t{repeat_source}\t{}\t{cycle_source}\t{fallback}\t{:?}\t{}\t{}\t{cycle_repeat_source}\t{}",
            profile.name,
            if enabled { "enabled" } else { "disabled" },
            cycle.map_or_else(String::new, |actions| actions.join("\u{1f}")),
            cycle_repeat_name,
            cycle_repeat.repeat_delay_ms,
            cycle_repeat.repeat_interval_ms,
            profile.groups[gi].name,
        ))
    }

    fn start_wizard_capture(&mut self, id: &str) -> Result<String> {
        if self.wizard_capture.is_some() {
            return Err("another binding capture is already in progress".into());
        }
        let saved = self
            .persisted
            .devices
            .iter()
            .flatten()
            .find(|device| device.id == id && device.enabled)
            .ok_or("device is not an enabled saved device")?;
        let _ = saved;
        let active = self
            .fleet
            .active
            .get_mut(id)
            .ok_or("device is not connected and active")?;
        // Clear this device's old synthetic holds before suspending its actions.
        let release = active.engine.release_all();
        let release = self.fleet.owners.merge(id, release);
        self.emit(release)?;
        self.wizard_serial = self.wizard_serial.wrapping_add(1);
        let token = format!("{}-{}", self.wizard_serial, self.since.elapsed().as_nanos());
        let now = Instant::now();
        self.wizard_capture = Some(WizardCapture {
            token: token.clone(),
            device: id.into(),
            started: now,
            last_poll: now,
            active: true,
            result: None,
        });
        Ok(format!("capture {token}"))
    }

    fn wizard_poll(&mut self, token: &str) -> Result<String> {
        let capture = self
            .wizard_capture
            .as_mut()
            .ok_or("no binding capture is active")?;
        if capture.token != token {
            return Err("binding capture token mismatch".into());
        }
        capture.last_poll = Instant::now();
        if capture.active && capture.started.elapsed() >= Duration::from_secs(45) {
            capture.active = false;
            capture.result = Some("capture timed out".into());
        }
        if let Some(result) = &capture.result {
            if result.starts_with("detected ") {
                return Ok(result.clone());
            }
            return Err(result.clone().into());
        }
        Ok("waiting".into())
    }

    fn capture_managed_inputs(&mut self, id: &str, inputs: Vec<Input>) -> Vec<Input> {
        let Some(capture) = self
            .wizard_capture
            .as_mut()
            .filter(|capture| capture.device == id && capture.active)
        else {
            return inputs;
        };
        let (candidate, motion) = crate::wizard::route_capture_batch(inputs);
        if let Some(control) = candidate {
            capture.result = Some(format!("detected {control}"));
            capture.active = false;
        }
        // Source controls and scrolls are suppressed during capture. Mouse X/Y
        // frames still flow through the normal engine so pointer use is intact.
        motion
    }

    fn wizard_disconnected(&mut self, id: &str, reason: &str) {
        if let Some(capture) = self
            .wizard_capture
            .as_mut()
            .filter(|capture| capture.device == id && capture.active)
        {
            capture.active = false;
            capture.result = Some(format!("device disconnected during capture: {reason}"));
        }
    }

    fn handle(&mut self, request: &str, path: &Path) -> Result<String> {
        let words: Vec<_> = request.split_whitespace().collect();
        let (i, g, m) = self.engine.indices();
        let mut cfg = self.engine.cfg.clone();
        let prior_profile_names = cfg
            .profiles
            .iter()
            .map(|profile| profile.name.clone())
            .collect::<Vec<_>>();
        let p = &mut cfg.profiles[i];
        let mut save = false;
        match words.as_slice() {
            ["external", "status"] | ["external", "status", _] => {
                return Ok(serde_json::to_string(
                    &self.external.status(&cfg, words.get(2).copied()),
                )?);
            }
            ["external", "approve", id, code] => {
                if self.external.managed_guard() == Some(*id)
                    && !self.fleet.active.contains_key(*id)
                {
                    return Err("press monitor unavailable: designated device is not active".into());
                }
                return self.external.approve(&cfg, id, code);
            }
            ["external", "revoke", id] => return self.external.revoke(id),
            ["command", "status"] => {
                let (enabled, running) = self.commands.status_fields();
                return Ok(format!(
                    "{}\t{running}\t{}",
                    if enabled { "enabled" } else { "disabled" },
                    if self.output.is_none() {
                        "simulation"
                    } else {
                        "live"
                    }
                ));
            }
            ["notifications", "status"] => return Ok(self.notifications.status().into()),
            ["notifications", "test"] => {
                self.notifications.test();
                return Ok(format!(
                    "test notification queued (delivery is best-effort); normal notifications: {}",
                    self.notifications.status()
                ));
            }
            ["notifications", "set", key, value] => {
                let enabled = match *value {
                    "on" => true,
                    "off" => false,
                    _ => return Err("notification value must be on or off".into()),
                };
                match *key {
                    "enabled" => cfg.notifications.enabled = enabled,
                    "profile" => cfg.notifications.profile_changes = enabled,
                    "group" => cfg.notifications.group_changes = enabled,
                    "dial" => cfg.notifications.dial_mode_changes = enabled,
                    "connection" => cfg.notifications.connection_changes = enabled,
                    "command-failures" => cfg.notifications.command_failures = enabled,
                    "macro-events" => cfg.notifications.macro_events = enabled,
                    "command-successes" => cfg.notifications.command_successes = enabled,
                    _ => return Err("unknown notification setting".into()),
                }
                save = true;
            }
            ["notifications", "duration", value] => {
                cfg.notifications.duration_ms = value
                    .parse()
                    .map_err(|_| "duration must be 250..10000 ms")?;
                cfg.validate()?;
                save = true;
            }
            ["wizard", "list"] => return Ok(self.wizard_devices(&cfg)),
            ["wizard", "runtime", id] => return Ok(self.wizard_runtime(id, &cfg)),
            ["wizard", "capture", id] => return self.start_wizard_capture(id),
            ["wizard", "poll", token] => return self.wizard_poll(token),
            ["wizard", "cancel", token] | ["wizard", "done", token] => {
                if self
                    .wizard_capture
                    .as_ref()
                    .is_some_and(|capture| capture.token == *token)
                {
                    self.wizard_capture = None;
                    return Ok("capture closed".into());
                }
                return Err("binding capture token mismatch".into());
            }
            ["wizard", "binding", id, control] => {
                return self.wizard_binding(id, control, None, &cfg);
            }
            ["wizard", "binding", id, control, profile] => {
                return self.wizard_binding(id, control, Some(profile), &cfg);
            }
            ["devices", args @ ..] => {
                let selected_id = args.get(1).copied();
                let previous_runtime = selected_id.and_then(|id| {
                    self.fleet
                        .active
                        .get(id)
                        .map(|slot| Self::selection(&slot.engine))
                });
                if matches!(
                    args,
                    [
                        "enable"
                            | "disable"
                            | "streaming"
                            | "external-enable"
                            | "external-disable"
                            | "forget"
                            | "profile"
                            | "group"
                            | "dial"
                            | "reversal-ms"
                            | "driver-mode"
                            | "bind"
                            | "unbind"
                            | "inherit-binding"
                            | "disable-binding"
                            | "repeat"
                            | "cycle"
                            | "cycle-config"
                            | "cycle-repeat"
                            | "profiles"
                            | "profile-bind"
                            | "macro"
                            | "profile-macro"
                            | "shared-macro"
                            | "profile-unbind"
                            | "profile-disable-binding"
                            | "profile-repeat"
                            | "profile-setting"
                            | "profile-dial-create"
                            | "profile-inference-dial-create"
                            | "profile-manual-dial-create"
                            | "profile-cycle"
                            | "profile-cycle-repeat"
                            | "profile-cycle-config"
                            | "shared-cycle-config"
                            | "shared-bind"
                            | "shared-unbind"
                            | "shared-disable-binding",
                        ..
                    ]
                ) && Config::load(path)? != self.persisted
                {
                    return Err(
                        "configuration changed on disk, reload before editing devices".into(),
                    );
                }
                if let ["inspect", id] = args {
                    let text = devices::command(&cfg, args, path)?.0;
                    if let Some(active) = self.fleet.active.get(*id) {
                        return Ok(format!(
                            "{text}\n{}",
                            runtime_inspection(&active.engine, &cfg, id)
                        ));
                    }
                    return Ok(format!("{text}\nRuntime unavailable · no active session"));
                }
                let (mut text, changes) = devices::command(&cfg, args, path)?;
                if let Some(next) = changes {
                    let target = args.get(1).copied();
                    let explicit_profile = match args {
                        ["profile", id, profile] => Some((*id, *profile)),
                        _ => None,
                    };
                    self.apply(next)?;
                    // A device profile selection is an explicit runtime
                    // command, even when it selects the already-saved profile.
                    // Fleet::configure normally preserves a runtime-only
                    // profile.next selection during unrelated config edits;
                    // honor this explicit target after applying saved config.
                    if let Some((id, profile)) = explicit_profile
                        && self.fleet.active.contains_key(id)
                    {
                        let (_, events) = self.fleet.select(id, "profile", profile)?;
                        self.emit(events)?;
                    }
                    if let Some(id) = target {
                        if let (Some(before), Some(active)) =
                            (previous_runtime.as_ref(), self.fleet.active.get(id))
                        {
                            let after = Self::selection(&active.engine);
                            self.notify_selection_changes(
                                id,
                                (&before.0, &before.1, &before.2),
                                (&after.0, &after.1, &after.2),
                            );
                        }
                        return Ok(format!("{text}\n{}", self.fleet.status(Some(id))));
                    }
                } else {
                    text.push_str(&self.fleet.status(args.get(1).copied()));
                }
                return Ok(text);
            }
            ["cycle", profile, group, control, "list"] => {
                let (_, message) =
                    devices::profile_cycle_edit(&cfg, profile, group, control, &["list"])?;
                return Ok(message);
            }
            ["cycle", profile, group, control, operation @ ..] => {
                if Config::load(path)? != self.persisted {
                    return Err(
                        "configuration changed on disk, reload before editing cycles".into(),
                    );
                }
                let (next, message) =
                    devices::profile_cycle_edit(&cfg, profile, group, control, operation)?;
                next.save(path)?;
                self.apply(next)?;
                return Ok(format!("{message}\n{}", self.engine.status()));
            }
            ["cycle-repeat", profile, group, control, "inherit"] => {
                if Config::load(path)? != self.persisted {
                    return Err(
                        "configuration changed on disk, reload before editing cycle repeat".into(),
                    );
                }
                let next = devices::profile_cycle_repeat_edit(&cfg, profile, group, control, None)?;
                next.save(path)?;
                self.apply(next)?;
                return Ok(format!(
                    "restored default cycle repeat mode for {control}\n{}",
                    self.engine.status()
                ));
            }
            [
                "cycle-repeat",
                profile,
                group,
                control,
                mode @ ("native" | "none"),
            ] => {
                if Config::load(path)? != self.persisted {
                    return Err(
                        "configuration changed on disk, reload before editing cycle repeat".into(),
                    );
                }
                let policy = devices::cycle_repeat_policy(mode, None, None)?;
                let next = devices::profile_cycle_repeat_edit(
                    &cfg,
                    profile,
                    group,
                    control,
                    Some(policy),
                )?;
                next.save(path)?;
                self.apply(next)?;
                return Ok(format!(
                    "saved {mode} cycle repeat mode for {control}\n{}",
                    self.engine.status()
                ));
            }
            ["cycle-repeat", profile, group, control, "cycle"] => {
                if Config::load(path)? != self.persisted {
                    return Err(
                        "configuration changed on disk, reload before editing cycle repeat".into(),
                    );
                }
                let policy = devices::cycle_repeat_policy("cycle", None, None)?;
                let next = devices::profile_cycle_repeat_edit(
                    &cfg,
                    profile,
                    group,
                    control,
                    Some(policy),
                )?;
                next.save(path)?;
                self.apply(next)?;
                return Ok(format!(
                    "saved cycle repeat for {control} (300 ms delay, 100 ms interval)\n{}",
                    self.engine.status()
                ));
            }
            [
                "cycle-repeat",
                profile,
                group,
                control,
                "cycle",
                delay,
                interval,
            ] => {
                if Config::load(path)? != self.persisted {
                    return Err(
                        "configuration changed on disk, reload before editing cycle repeat".into(),
                    );
                }
                let policy = devices::cycle_repeat_policy("cycle", Some(delay), Some(interval))?;
                let next = devices::profile_cycle_repeat_edit(
                    &cfg,
                    profile,
                    group,
                    control,
                    Some(policy),
                )?;
                next.save(path)?;
                self.apply(next)?;
                return Ok(format!(
                    "saved cycle repeat for {control} ({delay} ms delay, {interval} ms interval)\n{}",
                    self.engine.status()
                ));
            }
            ["status"] => {
                if cfg.devices.is_some() {
                    return Ok(if self.output.is_none() {
                        format!(
                            "{} managed {} active {} {} bash={} log_limit={}",
                            self.detail,
                            self.fleet.active.len(),
                            self.fleet.status(None),
                            self.engine.status(),
                            self.commands.enabled,
                            cfg.log_limit
                        )
                    } else {
                        format!(
                            "{} managed {} active {} bash={} log_limit={}",
                            self.detail,
                            self.fleet.active.len(),
                            self.fleet.status(None),
                            self.commands.enabled,
                            cfg.log_limit
                        )
                    });
                }
                return Ok(format!(
                    "{} {} bash={} log_limit={}",
                    if cfg.devices.is_some() {
                        format!(
                            "{} managed {} active {}",
                            self.detail,
                            self.fleet.active.len(),
                            self.fleet.status(None)
                        )
                    } else {
                        self.detail.clone()
                    },
                    self.engine.status(),
                    self.commands.enabled,
                    cfg.log_limit
                ));
            }
            ["log-limit", value] => {
                cfg.log_limit = value.parse()?;
                save = true;
            }
            ["--log"] => {
                let text = crate::activity::show(cfg.log_limit)?;
                return Ok(if text.is_empty() {
                    "No recent buttons".into()
                } else {
                    text
                });
            }
            ["show"] => return Ok(toml::to_string_pretty(&cfg)?),
            ["stop"] => {
                STOP.store(true, Ordering::Relaxed);
                return Ok("stopping".into());
            }
            ["save"] => {
                cfg.save(path)?;
                self.persisted = cfg;
                return Ok(format!("saved {}", path.display()));
            }
            ["reload"] => cfg = Config::load(path)?,
            ["tap" | "press" | "release", key] if self.output.is_none() => {
                let mut events = vec![];
                if words[0] != "release" {
                    events = Self::press(
                        &mut self.engine,
                        &mut self.commands,
                        self.since,
                        true,
                        key,
                        &mut vec![],
                    )?
                }
                if words[0] != "press" {
                    events.extend(self.engine.up(key))
                }
                return Ok(format!("{} {}", self.emit(events)?, self.engine.status()));
            }
            ["disconnect"] if self.output.is_none() => {
                return self.release();
            }
            ["report", bytes @ ..] if self.output.is_none() => {
                let data = bytes
                    .iter()
                    .map(|b| u8::from_str_radix(b, 16))
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                let inputs = self.decoder.inputs(&data)?;
                let events = self.dispatch(inputs)?;
                return Ok(format!("{events:?} {}", self.engine.status()));
            }
            ["bind", key, value] => {
                match *key {
                    "DIAL_PRESS" => p.center = value.to_string(),
                    "+" => p.modes[m].clockwise = value.to_string(),
                    "-" => p.modes[m].counterclockwise = value.to_string(),
                    k if button(k)
                        || afsun::config::keyboard_key(k)
                        || afsun::config::mouse_control(k) =>
                    {
                        p.groups[g].buttons.insert(k.into(), value.to_string());
                    }
                    _ => {
                        return Err(
                            "expected BTN_*, WHEEL_*, KEY_*, K1..K10, DIAL_PRESS, + or -".into(),
                        );
                    }
                }
                save = true;
            }
            ["unbind", key]
                if afsun::config::keyboard_key(key) || afsun::config::mouse_control(key) =>
            {
                p.groups[g].buttons.remove(*key);
                save = true;
            }
            ["unbind", key] => return self.handle(&format!("bind {key} disabled"), path),
            ["wheel-ms", value] => {
                cfg.wheel_reversal_ms = value.parse()?;
                cfg.wheel_reversal_is_default = false;
                save = true;
            }
            ["dial-confirmations", value] => {
                p.dial_confirmations = value.parse()?;
                save = true;
            }
            ["dial-ms", value] => {
                p.dial_reversal_ms = value.parse()?;
                p.dial_reversal_is_default = false;
                save = true;
            }
            [kind, "list" | "modes"] => return Ok(self.engine.names(kind)?.join(" ")),
            [kind, "rename", from, to] => {
                let shared_profile = p.name.clone();
                let index = self
                    .engine
                    .names(kind)?
                    .iter()
                    .position(|v| v == from)
                    .ok_or("unknown name")?;
                let (name, selected) = match *kind {
                    "profile" => (&mut cfg.profiles[index].name, &mut cfg.active_profile),
                    "group" => (&mut p.groups[index].name, &mut p.group),
                    "dial" => (&mut p.modes[index].name, &mut p.mode),
                    _ => unreachable!(),
                };
                if selected == name {
                    *selected = to.to_string();
                }
                *name = to.to_string();
                if *kind == "profile" {
                    for d in cfg.devices.iter_mut().flatten() {
                        if d.profile == *from {
                            d.profile = to.to_string();
                        }
                        for item in &mut d.profile_order {
                            if item == from {
                                *item = to.to_string();
                            }
                        }
                        if let Some(overrides) = d.profile_overrides.remove(*from) {
                            d.profile_overrides.insert(to.to_string(), overrides);
                        }
                    }
                } else if *kind == "group" {
                    for d in
                        cfg.devices.iter_mut().flatten().filter(|d| {
                            d.profile == shared_profile && d.group.as_deref() == Some(from)
                        })
                    {
                        d.group = Some(to.to_string());
                    }
                } else if *kind == "dial" {
                    for d in
                        cfg.devices.iter_mut().flatten().filter(|d| {
                            d.profile == shared_profile && d.dial.as_deref() == Some(from)
                        })
                    {
                        d.dial = Some(to.to_string());
                    }
                }
                save = true;
            }
            [kind, "delete", name] => {
                let index = self
                    .engine
                    .names(kind)?
                    .iter()
                    .position(|v| v == name)
                    .ok_or("unknown name")?;
                match *kind {
                    "profile" if index != i => {
                        if cfg.devices.iter().flatten().any(|device| {
                            device.profile == *name
                                || device.profile_order.iter().any(|item| item == name)
                                || device.profile_overrides.contains_key(*name)
                        }) {
                            return Err("profile is referenced by a saved device; remove its device association and overrides first".into());
                        }
                        cfg.profiles.remove(index);
                    }
                    "group" if index != g => {
                        p.groups.remove(index);
                    }
                    "dial" if index != m => {
                        p.modes.remove(index);
                    }
                    _ => return Err("select a different item before deleting this one".into()),
                }
                save = true;
            }
            [kind, "create", name] => {
                match *kind {
                    "profile" => {
                        for device in cfg.devices.iter_mut().flatten() {
                            if device.profile_order.is_empty() {
                                device.profile_order = prior_profile_names.clone();
                            }
                        }
                        let mut item = p.clone();
                        item.name = name.to_string();
                        cfg.profiles.push(item)
                    }
                    "group" => {
                        let mut item = p.groups[g].clone();
                        item.name = name.to_string();
                        p.groups.push(item)
                    }
                    "dial" => {
                        let mut item = p.modes[m].clone();
                        item.name = name.to_string();
                        p.modes.push(item)
                    }
                    _ => return Err("expected profile, group or dial".into()),
                }
                save = true;
            }
            ["profile", "duplicate", source, name] => {
                if cfg.profiles.iter().any(|profile| profile.name == *name) {
                    return Err("profile name already exists".into());
                }
                let mut profile = cfg
                    .profiles
                    .iter()
                    .find(|profile| profile.name == *source)
                    .cloned()
                    .ok_or("unknown source profile")?;
                for device in cfg.devices.iter_mut().flatten() {
                    if device.profile_order.is_empty() {
                        device.profile_order = prior_profile_names.clone();
                    }
                }
                profile.name = (*name).into();
                cfg.profiles.push(profile);
                save = true;
            }
            [kind, "activate", target] | [kind, target @ ("next" | "previous")] => {
                if cfg.devices.is_some() && self.output.is_some() {
                    return Err(
                        format!("managed live sessions use afsun devices {kind} ID VALUE").into(),
                    );
                }
                let before = Self::selection(&self.engine);
                let events = self.engine.select(kind, target)?;
                self.emit(events)?;
                let after = Self::selection(&self.engine);
                for notice in crate::notifications::selection_notices(
                    "Afsun",
                    (&before.0, &before.1, &before.2),
                    (&after.0, &after.1, &after.2),
                    &self.engine.cfg.notifications,
                ) {
                    self.notifications
                        .event(&notice.key, &notice.title, &notice.body, true);
                }
                return Ok(self.engine.status());
            }
            _ => return Err("unknown request or invalid arguments (see afsun --help)".into()),
        }
        cfg.validate()?;
        if save {
            cfg.save(path)?
        }
        self.apply(cfg)?;
        Ok(self.engine.status())
    }
    fn apply(&mut self, cfg: Config) -> Result<()> {
        if self.engine.cfg.devices.is_some() && cfg.devices.is_none() {
            return Err("restart explicitly to return to legacy mode".into());
        }
        self.external.configure(&cfg, self.output.is_some());
        if self.engine.cfg.devices.is_none() || self.output.is_none() {
            self.release()?;
        }
        if cfg.devices.is_some() {
            self.remote = None;
            let releases = self.fleet.configure(&cfg);
            self.emit(releases)?;
            if self.output.is_some() {
                self.detail = "live".into();
            }
        }
        self.persisted = cfg.clone();
        self.notifications.update(cfg.notifications.clone());
        self.engine = Engine::new(cfg);
        Ok(())
    }
    fn dispatch(&mut self, inputs: Vec<Input>) -> Result<Vec<Event>> {
        let before = Self::selection(&self.engine);
        let failures_before = self.commands.failure_count();
        let launches_before = self.commands.launch_count();
        let mut stream_actions = Vec::new();
        let events = Self::map_inputs(
            &mut self.engine,
            &mut self.commands,
            self.since,
            self.output.is_none(),
            inputs,
            &mut stream_actions,
        )?;
        self.apply_stream_actions(stream_actions);
        let after = Self::selection(&self.engine);
        for (changed, enabled, key, body) in [
            (
                before.0 != after.0,
                self.engine.cfg.notifications.profile_changes,
                "profile",
                format!("Profile: {}", after.0),
            ),
            (
                before.1 != after.1,
                self.engine.cfg.notifications.group_changes,
                "group",
                format!("Group: {}", after.1),
            ),
            (
                before.2 != after.2,
                self.engine.cfg.notifications.dial_mode_changes,
                "dial",
                format!("Dial mode: {}", after.2),
            ),
        ] {
            if changed {
                self.notifications
                    .event(&format!("legacy:{key}"), "Afsun", &body, enabled);
            }
        }
        if self.commands.failure_count() > failures_before
            && self.engine.cfg.notifications.command_failures
        {
            self.notifications.event(
                "command-failure",
                "Afsun",
                "A named command could not be launched",
                true,
            );
        }
        if self.commands.launch_count() > launches_before
            && self.engine.cfg.notifications.command_successes
        {
            self.notifications
                .event("command-launched", "Afsun", "Named command launched", true);
        }
        Ok(events)
    }
    fn apply_stream_actions(&mut self, actions: Vec<String>) {
        for action in actions {
            if let Some((title, body)) = self.external.rhythm_action(&action) {
                self.notifications
                    .event("stream-rhythm", title, &body, true);
            }
        }
    }
    fn map_inputs(
        engine: &mut Engine,
        commands: &mut crate::activity::Commands,
        since: Instant,
        simulate: bool,
        inputs: Vec<Input>,
        stream_actions: &mut Vec<String>,
    ) -> Result<Vec<Event>> {
        let mut events = vec![];
        for input in inputs {
            if let Input::TurnAt(Control::Dial, direction, received_at) = input {
                if direction == 0 {
                    continue;
                }
                let key = if direction > 0 { "+" } else { "-" };
                let now_us = received_at
                    .saturating_duration_since(since)
                    .as_micros()
                    .min(u128::from(u64::MAX)) as u64;
                events.extend(Self::press_at(
                    engine,
                    commands,
                    now_us,
                    simulate,
                    key,
                    stream_actions,
                )?);
                continue;
            }
            if let Input::PointerFrame(frame) = input {
                let now_us = since.elapsed().as_micros().min(u128::from(u64::MAX)) as u64;
                let (actions, batch) = engine.pointer_frame_at(frame, now_us)?;
                for action in actions {
                    Self::dispatch_binding(commands, &action, simulate, stream_actions);
                }
                events.extend(batch);
                continue;
            }
            if matches!(
                input,
                Input::Press(Control::Key(_))
                    | Input::Release(Control::Key(_))
                    | Input::Repeat(Control::Key(_))
            ) {
                let (action, batch) = engine.keyboard(input, since.elapsed().as_micros() as u64)?;
                if let Some(action) = action {
                    Self::dispatch_binding(commands, &action, simulate, stream_actions);
                }
                events.extend(batch);
                continue;
            }
            let (key, down) = binding(input)?;
            if down {
                events.extend(Self::press(
                    engine,
                    commands,
                    since,
                    simulate,
                    key,
                    stream_actions,
                )?);
            } else {
                events.extend(engine.up(key))
            }
        }
        Ok(events)
    }
    fn request(&mut self, mut stream: UnixStream, path: &Path) -> Result<()> {
        stream.set_read_timeout(Some(Duration::from_millis(100)))?;
        stream.set_write_timeout(Some(Duration::from_millis(100)))?;
        let mut buf = String::new();
        (&mut stream).take(4097).read_to_string(&mut buf)?;
        if buf.len() > 4096 {
            return Err("request too long".into());
        }
        let reply = self
            .handle(&buf, path)
            .unwrap_or_else(|e| format!("error {e}"));
        stream.write_all(reply.as_bytes())?;
        Ok(())
    }
    fn process_read(&mut self, result: io::Result<Vec<Input>>, ready: i16) -> Result<String> {
        match result {
            Ok(inputs) => {
                let events = self.dispatch(inputs)?;
                self.emit(events)
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && ready == libc::POLLIN => {
                Ok(String::new())
            }
            Err(e) => {
                let released = self.release()?;
                self.remote = None;
                self.detail = "disconnected".into();
                // Preserve the fatal error for malformed keyboard frames.
                if e.kind() == io::ErrorKind::InvalidData {
                    return Err(e.into());
                }
                Ok(released)
            }
        }
    }
    fn serve(&mut self, listener: UnixListener, path: &Path) -> Result<()> {
        let mut next = Instant::now();
        while !stopping() {
            self.commands.reap();
            if self.engine.cfg.devices.is_some() && self.output.is_some() && Instant::now() >= next
            {
                next = Instant::now() + Duration::from_secs(1);
                let releases = match inventory::scan() {
                    Ok(snapshot) => {
                        self.external.check(&self.engine.cfg, Some(&snapshot));
                        self.detail = "live".into();
                        let previously_active = self
                            .fleet
                            .active
                            .keys()
                            .cloned()
                            .collect::<std::collections::BTreeSet<_>>();
                        let releases = self.fleet.reconcile_selected(
                            &self.engine.cfg,
                            &snapshot,
                            Managed::open_selected,
                        );
                        if self.engine.cfg.notifications.connection_changes {
                            let now_active = self
                                .fleet
                                .active
                                .keys()
                                .cloned()
                                .collect::<std::collections::BTreeSet<_>>();
                            for (ids, body) in [
                                (
                                    now_active
                                        .difference(&previously_active)
                                        .collect::<Vec<_>>(),
                                    "Device connected",
                                ),
                                (
                                    previously_active
                                        .difference(&now_active)
                                        .collect::<Vec<_>>(),
                                    "Device disconnected",
                                ),
                            ] {
                                for id in ids {
                                    if let Some(device) =
                                        self.persisted.devices.as_ref().and_then(|devices| {
                                            devices.iter().find(|device| device.id == **id)
                                        })
                                    {
                                        self.notifications.event(
                                            &format!("{id}:connection"),
                                            &format!("Afsun — {}", device.name),
                                            body,
                                            true,
                                        );
                                    }
                                }
                            }
                        }
                        releases
                    }
                    Err(e) => {
                        self.external.check(&self.engine.cfg, None);
                        self.detail = format!("inventory unavailable: {e}");
                        self.fleet.stop()
                    }
                };
                self.emit(releases)?;
                if let Some(id) = self
                    .wizard_capture
                    .as_ref()
                    .filter(|capture| {
                        capture.active && !self.fleet.active.contains_key(&capture.device)
                    })
                    .map(|capture| capture.device.clone())
                {
                    self.wizard_disconnected(&id, "saved interface is no longer active");
                }
            } else if self.engine.cfg.devices.is_none()
                && self.output.is_some()
                && self.remote.is_none()
                && Instant::now() >= next
            {
                next = Instant::now() + Duration::from_secs(1);
                match Remote::connect() {
                    Ok(Some(r)) => {
                        self.remote = Some(r);
                        self.detail = "connected".into();
                    }
                    Ok(None) => self.detail = "waiting for USB remote".into(),
                    Err(e) => self.detail = format!("waiting: {e}"),
                }
            }
            if self
                .wizard_capture
                .as_ref()
                .is_some_and(WizardCapture::lease_expired)
            {
                self.wizard_capture = None;
            }
            let now_us = self.since.elapsed().as_micros().min(u128::from(u64::MAX)) as u64;
            let next_repeat = self
                .engine
                .next_repeat_us()
                .into_iter()
                .chain(self.fleet.next_repeat_us())
                .min();
            let poll_timeout = next_repeat.map_or(200, |due| {
                due.saturating_sub(now_us).div_ceil(1000).min(200) as i32
            });
            let mut fds = vec![
                libc::pollfd {
                    fd: listener.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: self.remote.as_ref().map_or(-1, Remote::fd),
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            let ids: Vec<_> = self.fleet.active.keys().cloned().collect();
            for slot in self.fleet.active.values() {
                fds.push(libc::pollfd {
                    fd: slot.source.fd(),
                    events: libc::POLLIN,
                    revents: 0,
                });
            }
            let poll_timeout = self.external.timeout(poll_timeout);
            let external_start = fds.len();
            if !self.engine.cfg.external_keyboard.is_empty() {
                fds.extend(self.external.polls());
            }
            // SAFETY: all entries remain live for the bounded poll.
            if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, poll_timeout) } < 0
            {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(e.into());
            }
            // A stop signal may interrupt or race with poll readiness. Once
            // observed, do not consume another physical action or timer tick;
            // teardown releases the engine's complete held-output state.
            if stopping() {
                break;
            }
            if fds[1].revents != 0 {
                let input = self.remote.as_mut().unwrap().next_input();
                self.process_read(input, fds[1].revents)?;
            }
            for (id, fd) in ids.iter().zip(&fds[2..]) {
                if fd.revents == 0 {
                    continue;
                }
                let result = self
                    .fleet
                    .active
                    .get_mut(id)
                    .expect("polled fleet session remains active")
                    .source
                    .next_input();
                let events = match result {
                    Ok(batch) => {
                        self.external.physical(id, &batch);
                        let routed = self.capture_managed_inputs(id, batch);
                        let slot = self.fleet.active.get_mut(id).unwrap();
                        let before = Self::selection(&slot.engine);
                        let failures_before = self.commands.failure_count();
                        let launches_before = self.commands.launch_count();
                        let mut stream_actions = Vec::new();
                        let events = Self::map_inputs(
                            &mut slot.engine,
                            &mut self.commands,
                            self.since,
                            false,
                            routed,
                            &mut stream_actions,
                        )?;
                        self.apply_stream_actions(stream_actions);
                        let after = &self.fleet.active.get(id).unwrap().engine;
                        let after = Self::selection(after);
                        self.notify_selection_changes(
                            id,
                            (&before.0, &before.1, &before.2),
                            (&after.0, &after.1, &after.2),
                        );
                        if self.commands.failure_count() > failures_before
                            && self.engine.cfg.notifications.command_failures
                        {
                            let name = self
                                .persisted
                                .devices
                                .as_ref()
                                .and_then(|devices| devices.iter().find(|device| device.id == *id))
                                .map(|device| device.name.as_str())
                                .unwrap_or("Input device");
                            self.notifications.event(
                                &format!("{id}:command-failure"),
                                &format!("Afsun — {name}"),
                                "A named command could not be launched",
                                true,
                            );
                        }
                        if self.commands.launch_count() > launches_before
                            && self.engine.cfg.notifications.command_successes
                        {
                            let name = self
                                .persisted
                                .devices
                                .as_ref()
                                .and_then(|devices| devices.iter().find(|device| device.id == *id))
                                .map(|device| device.name.as_str())
                                .unwrap_or("Input device");
                            self.notifications.event(
                                &format!("{id}:command-success"),
                                &format!("Afsun — {name}"),
                                "Named command launched",
                                true,
                            );
                        }
                        let active_profile = after.0;
                        if active_profile != before.0
                            && let Err(error) =
                                self.persist_active_profile(id, &active_profile, path)
                        {
                            self.detail = format!(
                                "profile changed to {active_profile}, but selection was not persisted: {error}"
                            );
                            eprintln!("afsun: {}", self.detail);
                        }
                        self.fleet.owners.merge(id, events)
                    }
                    Err(e)
                        if e.kind() == io::ErrorKind::WouldBlock && fd.revents == libc::POLLIN =>
                    {
                        continue;
                    }
                    Err(e) => {
                        self.external.lost(id);
                        self.wizard_disconnected(id, &e.to_string());
                        self.fleet.waiting.insert(id.clone(), e.to_string());
                        self.fleet.remove(id)
                    }
                };
                self.emit(events)?;
            }
            if stopping() {
                break;
            }
            if fds[0].revents & libc::POLLIN != 0 {
                let (stream, _) = listener.accept()?;
                if let Err(e) = self.request(stream, path) {
                    let expected_disconnect = e.downcast_ref::<io::Error>().is_some_and(|error| {
                        matches!(
                            error.kind(),
                            io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
                        )
                    });
                    if !expected_disconnect {
                        eprintln!("control request: {e}")
                    }
                }
                if stopping() {
                    break;
                }
            }
            if self
                .external
                .managed_guard()
                .is_some_and(|id| !self.fleet.active.contains_key(id))
            {
                self.external.monitor_lost();
            }
            if fds.len() > external_start && !stopping() {
                self.external
                    .service(&self.engine.cfg, &fds[external_start..]);
            }
            if let Some(body) = self.external.notice.take() {
                self.notifications.event("external", "Afsun", body, true);
            }
            if let Some((title, body)) = self.external.feedback_notice.take() {
                let key = if title.contains("Manual Inference") {
                    "manual-inference"
                } else {
                    "inference-tolerance"
                };
                self.notifications.event(key, &title, &body, true);
            }
            // Read ready releases and apply IPC changes before firing timers,
            // avoiding a repeat after a release already queued by the device.
            if stopping() {
                break;
            }
            let now_us = self.since.elapsed().as_micros().min(u128::from(u64::MAX)) as u64;
            let mut repeated = match self.engine.advance_time(now_us) {
                Ok(events) => events,
                Err(error) => {
                    if self.engine.macro_running() && self.engine.cfg.notifications.macro_events {
                        self.notifications
                            .event("legacy:macro", "Afsun", "Macro failed", true);
                    }
                    return Err(error);
                }
            };
            if self.engine.take_macro_completions() > 0
                && self.engine.cfg.notifications.macro_events
            {
                self.notifications
                    .event("legacy:macro", "Afsun", "Macro completed", true);
            }
            let fleet_events = match self.fleet.advance_time(now_us) {
                Ok(events) => events,
                Err(error) => {
                    if self.engine.cfg.notifications.macro_events {
                        for (id, active) in &self.fleet.active {
                            if active.engine.macro_running() {
                                let name = self
                                    .persisted
                                    .devices
                                    .as_ref()
                                    .and_then(|devices| {
                                        devices.iter().find(|device| device.id == *id)
                                    })
                                    .map(|device| device.name.as_str())
                                    .unwrap_or("Input device");
                                self.notifications.event(
                                    &format!("{id}:macro"),
                                    &format!("Afsun — {name}"),
                                    "Macro failed",
                                    true,
                                );
                            }
                        }
                    }
                    return Err(error);
                }
            };
            repeated.extend(fleet_events);
            let macro_events = self
                .fleet
                .active
                .iter_mut()
                .filter_map(|(id, active)| {
                    (active.engine.take_macro_completions() > 0).then(|| {
                        (
                            id.clone(),
                            active.engine.cfg.notifications.macro_events,
                            self.persisted
                                .devices
                                .as_ref()
                                .and_then(|devices| devices.iter().find(|device| device.id == *id))
                                .map(|device| device.name.clone())
                                .unwrap_or_else(|| "Input device".into()),
                        )
                    })
                })
                .collect::<Vec<_>>();
            for (id, enabled, name) in macro_events {
                if enabled {
                    self.notifications.event(
                        &format!("{id}:macro"),
                        &format!("Afsun — {name}"),
                        "Macro completed",
                        true,
                    );
                }
            }
            if !repeated.is_empty() {
                self.emit(repeated)?;
            }
        }
        Ok(())
    }
}

fn runtime_inspection(engine: &Engine, cfg: &Config, id: &str) -> String {
    let (pi, gi, mi) = engine.indices();
    let profile = &engine.cfg.profiles[pi];
    let saved = cfg.devices.iter().flatten().find(|d| d.id == id);
    let driver = saved.map(|d| d.driver.as_str()).unwrap_or("");
    let group_source = if saved.is_some_and(|d| d.group.is_some()) {
        "device override"
    } else {
        "profile inherited"
    };
    let mut text = format!(
        "Runtime active profile={} group={} group_source={group_source}",
        profile.name, profile.groups[gi].name,
    );
    if driver == afsun::hardware::RemoteDriver::ID
        || driver == afsun::hardware::RemoteDriver::BLUETOOTH_ID
    {
        let dial_source = if saved.is_some_and(|d| d.dial.is_some()) {
            "device override"
        } else {
            "profile inherited"
        };
        let reversal_source = if saved.is_some_and(|d| d.reversal_ms.is_some()) {
            "device override"
        } else if profile.dial_reversal_is_default {
            "application default"
        } else {
            "profile value"
        };
        text.push_str(&format!(
            " dial={} dial_source={dial_source} reversal={} ms reversal_source={reversal_source}",
            profile.modes[mi].name, profile.dial_reversal_ms
        ));
    } else if driver == afsun::hardware::mouse::Mouse::ID {
        let reversal_source = if saved.is_some_and(|d| d.reversal_ms.is_some()) {
            "device override"
        } else if engine.cfg.wheel_reversal_is_default {
            "application default"
        } else {
            "shared configuration"
        };
        text.push_str(&format!(
            " wheel_reversal={} ms reversal_source={reversal_source}",
            engine.cfg.wheel_reversal_ms
        ));
    }
    text
}

#[cfg(test)]
mod runtime_inspection_tests {
    use super::*;
    #[test]
    fn reports_active_runtime_mode_and_reversal_window() {
        let mut cfg = Config::initial().unwrap();
        cfg.devices = Some(vec![afsun::devices::SavedDevice {
            id: "id".into(),
            identity_policy: Default::default(),
            driver: "usb-28bd-0202".into(),
            remote_mode: Default::default(),
            name: "remote".into(),
            enabled: true,
            profile: "personal".into(),
            profile_order: Vec::new(),
            profile_overrides: Default::default(),
            group: None,
            dial: None,
            bindings: Default::default(),
            repeat: Default::default(),
            cycles: Default::default(),
            macros: Default::default(),
            disabled_cycles: Default::default(),
            cycle_repeat: Default::default(),
            reversal_ms: Some(10),
        }]);
        let mut engine = Engine::new(cfg.clone());
        engine.select("dial", "scroll").unwrap();
        for p in &mut engine.cfg.profiles {
            p.dial_reversal_ms = 200;
        }
        let text = runtime_inspection(&engine, &cfg, "id");
        assert!(text.contains("profile=personal group=drawing group_source=profile inherited dial=scroll dial_source=profile inherited reversal=200 ms reversal_source=device override"));
    }

    #[test]
    fn reports_application_default_when_profile_filter_was_omitted() {
        let mut cfg = Config::initial().unwrap();
        cfg.devices = Some(vec![afsun::devices::SavedDevice {
            id: "id".into(),
            identity_policy: Default::default(),
            driver: "usb-28bd-0202".into(),
            remote_mode: Default::default(),
            name: "remote".into(),
            enabled: true,
            profile: "personal".into(),
            profile_order: Vec::new(),
            profile_overrides: Default::default(),
            group: None,
            dial: None,
            bindings: Default::default(),
            repeat: Default::default(),
            cycles: Default::default(),
            macros: Default::default(),
            disabled_cycles: Default::default(),
            cycle_repeat: Default::default(),
            reversal_ms: None,
        }]);
        cfg.profiles[0].dial_reversal_is_default = true;
        let engine = Engine::new(cfg.clone());
        assert!(runtime_inspection(&engine, &cfg, "id").contains(
            "dial=zoom dial_source=profile inherited reversal=10 ms reversal_source=application default"
        ));
    }
}
struct SocketGuard {
    path: PathBuf,
    device: u64,
    inode: u64,
    uid: u32,
}
impl SocketGuard {
    fn new(path: PathBuf) -> Result<Self> {
        let metadata = fs::symlink_metadata(&path)?;
        // SAFETY: geteuid has no preconditions.
        let uid = unsafe { libc::geteuid() };
        if !metadata.file_type().is_socket() || metadata.uid() != uid {
            return Err("daemon socket is not an owned Unix socket".into());
        }
        Ok(Self {
            path,
            device: metadata.dev(),
            inode: metadata.ino(),
            uid,
        })
    }
}
impl Drop for SocketGuard {
    fn drop(&mut self) {
        if let Ok(metadata) = fs::symlink_metadata(&self.path)
            && metadata.file_type().is_socket()
            && metadata.uid() == self.uid
            && metadata.dev() == self.device
            && metadata.ino() == self.inode
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}
pub fn run(path: &Path, simulate: bool, allow_bash: bool) -> Result<()> {
    let commands = crate::activity::Commands::new(allow_bash && !simulate)?;
    let cfg = Config::load(path)?;
    let sock = socket_path(true)?;
    let mut lock = lock_socket(&sock)?;
    write_lock_marker(&mut lock, "starting")?;
    remove_stale_socket(&sock)?;
    let listener = UnixListener::bind(&sock)?;
    let _guard = SocketGuard::new(sock.clone())?;
    signals();
    let output = if simulate {
        None
    } else {
        let out = Output::open()?;
        std::thread::sleep(Duration::from_millis(500));
        Some(out)
    };
    let mut state = Session {
        external: external::Server::default(),
        fleet: Fleet::new(),
        commands,
        notifications: crate::notifications::Notifier::new(cfg.notifications.clone()),
        persisted: cfg.clone(),
        engine: Engine::new(cfg),
        decoder: Decoder::default(),
        remote: None,
        output,
        since: Instant::now(),
        detail: if simulate { "simulation" } else { "starting" }.into(),
        wizard_capture: None,
        wizard_serial: 0,
    };
    state.external.configure(&state.persisted, !simulate);
    write_lock_marker(&mut lock, "running")?;
    let serve_result = state.serve(listener, path);
    // Keep the exclusive lock and socket until every session has released its
    // resources. Status clients can distinguish this bounded cleanup phase.
    let _ = write_lock_marker(&mut lock, "shutting-down");
    // Release every synthetic control and cancel every timer before dropping
    // hardware sessions. A session destructor may wait for a transport worker,
    // and must never delay the user's keyboard or pointer recovery.
    state.external.shutdown();
    let legacy_release_result = state.release();
    let managed_release_events = state.fleet.release_outputs();
    let managed_release_result = state.emit(managed_release_events);
    let removed_session_events = state.fleet.stop();
    let session_cleanup_release_result = state.emit(removed_session_events);
    serve_result
        .and(legacy_release_result.map(|_| ()))
        .and(managed_release_result.map(|_| ()))
        .and(session_cleanup_release_result.map(|_| ()))
}

pub fn stop() -> Result<String> {
    STOP.store(false, Ordering::Relaxed);
    signals();
    let socket = socket_path(false)?;
    let reply = match stop_request() {
        Ok(reply) => reply,
        Err(_) if stopping() => {
            return Err(
                "stop waiting was interrupted; the stop request may have reached the daemon, so check `afsun status` before retrying".into(),
            );
        }
        Err(error) => {
            if daemon_lock_is_free(&socket)? {
                return Ok("already stopped".into());
            }
            return Err(format!(
                "daemon is unresponsive or shutting down while holding its lifecycle lock; refusing to report it stopped ({error})"
            )
            .into());
        }
    };
    if reply.trim() != "stopping" {
        return Err(format!("unexpected daemon stop response: {}", reply.trim()).into());
    }
    eprintln!("Stopping Afsun; waiting for device sessions and synthetic input cleanup.");
    let deadline = Instant::now() + SHUTDOWN_DIAGNOSTIC_TIMEOUT;
    loop {
        if stopping() {
            return Err(
                "stop waiting was interrupted; the daemon received the request and continues cleanup in the background".into(),
            );
        }
        let socket_gone = match fs::symlink_metadata(&socket) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => true,
            Ok(_) => false,
            Err(error) => return Err(error.into()),
        };
        if socket_gone {
            match lock_socket(&socket) {
                Ok(lock) => {
                    drop(lock);
                    return Ok("stopped".into());
                }
                Err(error) if error.to_string().contains("already running") => {}
                Err(error) => return Err(error),
            }
        }
        if Instant::now() >= deadline {
            return Err("daemon did not finish shutdown within 10 seconds; inspect `afsun status` and `afsun doctor`".into());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn daemon_lock_is_free(socket: &Path) -> Result<bool> {
    match lock_socket(socket) {
        Ok(lock) => {
            drop(lock);
            Ok(true)
        }
        Err(error) if error.to_string().contains("already running") => Ok(false),
        Err(error)
            if error
                .downcast_ref::<io::Error>()
                .is_some_and(|io_error| io_error.kind() == io::ErrorKind::NotFound) =>
        {
            Ok(true)
        }
        Err(error) => Err(error),
    }
}

fn stop_request() -> Result<String> {
    let mut stream = UnixStream::connect(socket_path(true)?)
        .map_err(|error| format!("cannot connect to afsun daemon: {error}"))?;
    stream.set_read_timeout(Some(Duration::from_millis(100)))?;
    stream.write_all(b"stop")?;
    stream.shutdown(std::net::Shutdown::Write)?;
    let mut reply = Vec::new();
    let mut buffer = [0; 256];
    loop {
        if stopping() {
            return Err(
                "stop waiting was interrupted; the stop request may have reached the daemon, so check `afsun status` before retrying".into(),
            );
        }
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(size) => reply.extend_from_slice(&buffer[..size]),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) => {}
            Err(error) => return Err(error.into()),
        }
    }
    let reply = String::from_utf8(reply)?;
    if let Some(message) = reply.strip_prefix("error ") {
        return Err(message.to_owned().into());
    }
    if reply.is_empty() {
        return Err("empty daemon reply".into());
    }
    Ok(reply)
}

pub fn start(option: Option<&str>) -> Result<()> {
    use std::{
        os::unix::process::CommandExt,
        process::{Command, Stdio},
    };
    wait_until_startable(&socket_path(false)?, Duration::from_secs(10))?;
    let mut cmd = Command::new(env::current_exe()?);
    cmd.arg("daemon")
        .args(option)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    // SAFETY: setsid is async-signal-safe and the child has no controlling terminal afterward.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
    }
    let mut child = cmd.spawn()?;
    for _ in 0..60 {
        if let Some(status) = child.try_wait()? {
            let detail = child
                .wait_with_output()
                .ok()
                .map(|output| String::from_utf8_lossy(&output.stderr).trim().to_string())
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| format!("daemon exited during startup ({status})"));
            return Err(detail.into());
        }
        if client("status").is_ok() {
            println!("Afsun daemon started.");
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    Err("daemon startup timed out".into())
}

fn wait_until_startable(socket: &Path, timeout: Duration) -> Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        if UnixStream::connect(socket)
            .and_then(|stream| {
                exchange(stream, "status").map_err(|error| io::Error::other(error.to_string()))
            })
            .is_ok()
        {
            return Err("already running; stop the daemon before changing options".into());
        }

        match lock_socket(socket) {
            Ok(lock) => {
                drop(lock);
                return Ok(());
            }
            Err(error) if error.to_string().contains("already running") => {
                if Instant::now() >= deadline {
                    return Err("daemon shutdown is still in progress after 10 seconds; inspect `afsun status` and `afsun doctor`".into());
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(error)
                if error
                    .downcast_ref::<io::Error>()
                    .is_some_and(|io_error| io_error.kind() == io::ErrorKind::NotFound) =>
            {
                // No runtime directory or lock exists yet. The child creates it
                // and still performs the authoritative exclusive lock operation.
                return Ok(());
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use afsun::config::DEFAULT;

    #[test]
    fn managed_device_state_protocol_accepts_empty_inventory_sentinel() {
        assert!(parse_managed_device_states("none").unwrap().is_empty());
        assert!(parse_managed_device_states("").unwrap().is_empty());
        let state = parse_managed_device_states(
            "id-1\tShortcut Remote\tBluetooth\tconnected\tpersonal\tK1–K10, dial",
        )
        .unwrap();
        assert_eq!(state.len(), 1);
        assert_eq!(state[0].id, "id-1");
        assert_eq!(state[0].transport, "Bluetooth");
        assert_eq!(state[0].state, "connected");
        assert!(parse_managed_device_states("id-1\tmissing-fields").is_err());
    }

    #[test]
    fn runtime_device_state_protocol_distinguishes_active_and_unavailable_settings() {
        assert!(
            parse_runtime_device_settings("unavailable", "id-1", true)
                .unwrap()
                .is_none()
        );
        let settings =
            parse_runtime_device_settings("id-1\tpersonal\tdrawing\tscroll\t200", "id-1", true)
                .unwrap()
                .unwrap();
        assert_eq!(settings.id, "id-1");
        assert_eq!(settings.profile, "personal");
        assert_eq!(settings.group, "drawing");
        assert_eq!(settings.dial, "scroll");
        assert_eq!(settings.reversal_ms, Some(200));
        for response in [
            "keyboard-id\tpersonal\tmain\tzoom",
            "keyboard-id\tpersonal\tmain\tzoom\t",
            "keyboard-id\tpersonal\tmain\tzoom\t\n",
        ] {
            let keyboard = parse_runtime_device_settings(response, "keyboard-id", false).unwrap();
            assert_eq!(keyboard.unwrap().reversal_ms, None);
        }
        assert!(parse_runtime_device_settings("id-1\tpersonal", "id-1", true).is_err());
        assert!(
            parse_runtime_device_settings("id-1\tpersonal\tmain\tzoom\tbad", "id-1", true).is_err()
        );
        assert!(parse_runtime_device_settings("id-1\tpersonal\tmain\tzoom", "id-1", true).is_err());
        assert!(
            parse_runtime_device_settings(
                "different\tpersonal\tdrawing\tscroll\t200",
                "id-1",
                true
            )
            .is_err()
        );
    }

    fn simulated() -> Session {
        let mut cfg =
            Config::parse(&DEFAULT.replace("K4 = \"Space\"", "K4 = \"Mouse.LeftClick\"")).unwrap();
        cfg.log_limit = 0;
        Session {
            external: external::Server::default(),
            fleet: Fleet::new(),
            commands: crate::activity::Commands::new(false).unwrap(),
            notifications: crate::notifications::Notifier::new(
                afsun::config::Notifications::default(),
            ),
            persisted: cfg.clone(),
            engine: Engine::new(cfg),
            decoder: Decoder::default(),
            remote: None,
            output: None,
            since: Instant::now(),
            detail: "simulation".into(),
            wizard_capture: None,
            wizard_serial: 0,
        }
    }

    #[test]
    fn batched_bluetooth_dial_reports_use_acquisition_time_for_reversal_filter() {
        let since = Instant::now();
        let mut cfg = Config::initial().unwrap();
        cfg.profiles[0].dial_reversal_ms = 200;
        let mut collapsed = Engine::new(cfg.clone());
        collapsed.select("dial", "scroll").unwrap();
        let mut collapsed_events = Vec::new();
        for direction in [1, -1, -1, -1, -1] {
            collapsed_events.extend(
                collapsed
                    .press(if direction > 0 { "+" } else { "-" }, 0)
                    .unwrap(),
            );
        }
        assert_eq!(collapsed_events, [Event::Scroll(0, -1)]);

        let mut engine = Engine::new(cfg);
        engine.select("dial", "scroll").unwrap();
        let mut commands = crate::activity::Commands::new(false).unwrap();
        let inputs = [
            Input::TurnAt(Control::Dial, 1, since),
            Input::TurnAt(Control::Dial, -1, since + Duration::from_millis(10)),
            Input::TurnAt(Control::Dial, -1, since + Duration::from_millis(90)),
            Input::TurnAt(Control::Dial, -1, since + Duration::from_millis(199)),
            Input::TurnAt(Control::Dial, -1, since + Duration::from_millis(200)),
        ];
        let events = Session::map_inputs(
            &mut engine,
            &mut commands,
            since,
            true,
            inputs.into(),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(events, [Event::Scroll(0, -1), Event::Scroll(0, 1)]);
        assert!(engine.advance_time(u64::MAX).unwrap().is_empty());
    }

    #[test]
    fn managed_profile_persistence_is_device_local_and_survives_reload() {
        let mut state = simulated();
        let id = "0005-28bd-0202-b66393a63323a66333a66353a64333a6332";
        let mut cfg = state.persisted.clone();
        let mut firefox = cfg.profiles[0].clone();
        firefox.name = "Firefox".into();
        cfg.profiles.push(firefox);
        let mut device = afsun::devices::SavedDevice {
            id: id.into(),
            identity_policy: afsun::devices::IdentityPolicy::Bluetooth,
            driver: afsun::hardware::RemoteDriver::BLUETOOTH_ID.into(),
            remote_mode: afsun::devices::RemoteMode::StandardHid,
            name: "Fixture remote".into(),
            enabled: false,
            profile: "personal".into(),
            profile_order: vec!["personal".into(), "Firefox".into()],
            profile_overrides: Default::default(),
            group: None,
            dial: None,
            bindings: Default::default(),
            repeat: Default::default(),
            cycles: Default::default(),
            macros: Default::default(),
            disabled_cycles: Default::default(),
            cycle_repeat: Default::default(),
            reversal_ms: None,
        };
        device.bindings.insert("K9".into(), "profile.next".into());
        let mut other = device.clone();
        other.id = "0005-28bd-0202-b66393a63323a66333a66353a64333a6333".into();
        other.name = "Other remote".into();
        other.profile_order = vec!["personal".into()];
        cfg.devices = Some(vec![device, other]);
        cfg.validate().unwrap();
        let path =
            std::env::temp_dir().join(format!("afsun-profile-persist-{}.toml", std::process::id()));
        cfg.save(&path).unwrap();
        state.persisted = cfg.clone();
        state.engine.cfg = cfg;
        state.persist_active_profile(id, "Firefox", &path).unwrap();
        let saved = Config::load(&path).unwrap();
        assert_eq!(saved.devices.as_ref().unwrap()[0].profile, "Firefox");
        assert_eq!(saved.devices.as_ref().unwrap()[1].profile, "personal");
        let _ = std::fs::remove_file(path);
    }

    fn hold(state: &mut Session) {
        let inputs = state.decoder.inputs(&[6, 1, 0x2c, 0, 0, 0, 0, 0]);
        let emitted = state.process_read(inputs, libc::POLLIN).unwrap();
        assert_eq!(emitted, "[Key(BTN_LEFT, true), Key(KEY_LEFTCTRL, true)]");
    }

    #[test]
    fn read_failure_and_termination_release_in_reverse_order_once() {
        let mut state = simulated();
        let released = "[Key(KEY_LEFTCTRL, false), Key(BTN_LEFT, false)]";
        for kind in [
            io::ErrorKind::UnexpectedEof,
            io::ErrorKind::Other,
            io::ErrorKind::WouldBlock,
        ] {
            hold(&mut state);
            assert!(
                state
                    .process_read(Err(io::ErrorKind::WouldBlock.into()), libc::POLLIN)
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(
                state.process_read(Err(kind.into()), libc::POLLHUP).unwrap(),
                released
            );
            assert_eq!(state.release().unwrap(), "[]");
        }
        hold(&mut state);
        assert_eq!(state.release().unwrap(), released);
        assert_eq!(state.release().unwrap(), "[]");
    }

    #[test]
    fn malformed_report_cleans_up_before_propagating_failure() {
        let mut state = simulated();
        hold(&mut state);
        let invalid = state.decoder.inputs(&[6, 1]);
        assert!(state.process_read(invalid, libc::POLLIN).is_err());
        assert_eq!(state.release().unwrap(), "[]");
        hold(&mut state);
        state.release().unwrap();
    }

    #[test]
    fn wizard_lists_saved_devices_without_enrolling_or_opening_them() {
        let mut state = simulated();
        let mut cfg = state.persisted.clone();
        cfg.devices = Some(vec![afsun::devices::SavedDevice {
            id: "0003-03f0-334a-p7573622d303030303a30303a31342e302d31".into(),
            identity_policy: afsun::devices::IdentityPolicy::Location,
            driver: afsun::hardware::keyboard::Keyboard::ID.into(),
            remote_mode: Default::default(),
            name: "HP Keyboard".into(),
            enabled: true,
            profile: cfg.active_profile.clone(),
            profile_order: Vec::new(),
            profile_overrides: Default::default(),
            group: None,
            dial: None,
            bindings: Default::default(),
            repeat: Default::default(),
            cycles: Default::default(),
            macros: Default::default(),
            disabled_cycles: Default::default(),
            cycle_repeat: Default::default(),
            reversal_ms: None,
        }]);
        state.persisted = cfg.clone();
        state.engine = Engine::new(cfg);
        let listing = state.handle("wizard list", Path::new("unused")).unwrap();
        assert!(listing.contains(
            "HP Keyboard\tUSB\tdisconnected\tpersonal\tconfigured controls: keyboard keys"
        ));
        assert!(state.fleet.active.is_empty());
        assert!(state.wizard_capture.is_none());
        assert!(
            state
                .handle(
                    "wizard capture 0003-03f0-334a-p7573622d303030303a30303a31342e302d31",
                    Path::new("unused")
                )
                .is_err()
        );
        assert!(state.wizard_capture.is_none());
    }

    #[test]
    fn command_authorization_status_reports_current_session_without_launching() {
        let mut state = simulated();
        assert_eq!(
            state.handle("command status", Path::new("unused")).unwrap(),
            "disabled\t0\tsimulation"
        );
        assert_eq!(state.commands.status_fields(), (false, 0));
    }

    #[test]
    fn wizard_device_capabilities_follow_saved_remote_mode_while_disconnected() {
        let mut state = simulated();
        let mut cfg = state.persisted.clone();
        cfg.devices = Some(vec![afsun::devices::SavedDevice {
            id: "0005-28bd-0202-b6573030".into(),
            identity_policy: afsun::devices::IdentityPolicy::Bluetooth,
            driver: afsun::hardware::RemoteDriver::BLUETOOTH_ID.into(),
            remote_mode: afsun::devices::RemoteMode::Vendor,
            name: "Fixture Bluetooth Remote".into(),
            enabled: true,
            profile: cfg.active_profile.clone(),
            profile_order: Vec::new(),
            profile_overrides: Default::default(),
            group: None,
            dial: None,
            bindings: Default::default(),
            repeat: Default::default(),
            cycles: Default::default(),
            macros: Default::default(),
            disabled_cycles: Default::default(),
            cycle_repeat: Default::default(),
            reversal_ms: None,
        }]);
        state.persisted = cfg.clone();
        state.engine = Engine::new(cfg);
        let listing = state.handle("wizard list", Path::new("unused")).unwrap();
        assert!(listing.contains(
            "disconnected\tpersonal\tconfigured controls: K1–K11 (DIAL_PRESS) and dial turns"
        ));
        assert!(state.fleet.active.is_empty());
    }

    #[test]
    fn wizard_capture_rejects_competing_requests_and_expires_after_client_loss() {
        let mut state = simulated();
        let now = Instant::now();
        state.wizard_capture = Some(WizardCapture {
            token: "one".into(),
            device: "device-1".into(),
            started: now,
            last_poll: now,
            active: true,
            result: None,
        });
        assert!(state.start_wizard_capture("device-2").is_err());
        assert_eq!(state.wizard_capture.as_ref().unwrap().token, "one");
        assert_eq!(state.wizard_poll("one").unwrap(), "waiting");
        assert!(state.wizard_poll("other").is_err());
        state.wizard_disconnected("device-1", "read error");
        assert!(
            state
                .wizard_poll("one")
                .unwrap_err()
                .to_string()
                .contains("disconnected")
        );
    }

    #[test]
    fn wizard_capture_timeout_cancel_and_abandoned_client_are_bounded() {
        let mut state = simulated();
        let now = Instant::now();
        state.wizard_capture = Some(WizardCapture {
            token: "timeout".into(),
            device: "device-1".into(),
            started: now - Duration::from_secs(46),
            last_poll: now,
            active: true,
            result: None,
        });
        assert!(
            state
                .wizard_poll("timeout")
                .unwrap_err()
                .to_string()
                .contains("timed out")
        );
        state.wizard_capture = Some(WizardCapture {
            token: "cancel".into(),
            device: "device-1".into(),
            started: now,
            last_poll: now - Duration::from_secs(4),
            active: true,
            result: None,
        });
        assert!(state.wizard_capture.as_ref().unwrap().lease_expired());
        assert_eq!(
            state
                .handle("wizard cancel cancel", Path::new("unused"))
                .unwrap(),
            "capture closed"
        );
        assert!(state.wizard_capture.is_none());
    }
}

#[cfg(test)]
mod lifecycle_path_tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("afsun-lock-test-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn daemon_lock_rejects_duplicate_owner_until_released() {
        let dir = temp_dir("duplicate");
        let socket = dir.join("control.sock");
        let first = lock_socket(&socket).unwrap();
        assert!(lock_socket(&socket).is_err());
        drop(first);
        let second = lock_socket(&socket).unwrap();
        drop(second);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stop_is_idempotent_only_when_lifecycle_lock_is_free() {
        let dir = temp_dir("stop-idempotent");
        let socket = dir.join("control.sock");
        assert!(daemon_lock_is_free(&socket).unwrap());
        let daemon = lock_socket(&socket).unwrap();
        assert!(!daemon_lock_is_free(&socket).unwrap());
        drop(daemon);
        assert!(daemon_lock_is_free(&socket).unwrap());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stale_cleanup_refuses_non_socket_paths() {
        let dir = temp_dir("stale-file");
        let socket = dir.join("control.sock");
        fs::write(&socket, "keep me").unwrap();
        assert!(remove_stale_socket(&socket).is_err());
        assert_eq!(fs::read_to_string(&socket).unwrap(), "keep me");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stale_owned_socket_is_removed_only_after_locking() {
        let dir = temp_dir("stale-socket");
        let socket = dir.join("control.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        drop(listener);
        let lock = lock_socket(&socket).unwrap();
        remove_stale_socket(&socket).unwrap();
        assert!(!socket.exists());
        drop(lock);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn socket_cleanup_does_not_unlink_a_replacement_path() {
        let dir = temp_dir("socket-replacement");
        let socket = dir.join("control.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let guard = SocketGuard::new(socket.clone()).unwrap();
        drop(listener);
        fs::remove_file(&socket).unwrap();
        fs::write(&socket, "replacement").unwrap();
        drop(guard);
        assert_eq!(fs::read_to_string(&socket).unwrap(), "replacement");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn lifecycle_classifies_lock_holder_and_transitions_without_claiming_stopped() {
        assert_eq!(classify_lifecycle(false, None, "", 100), Lifecycle::Stopped);
        assert_eq!(
            classify_lifecycle(false, Some(77), "starting 100", 105),
            Lifecycle::Starting
        );
        assert_eq!(
            classify_lifecycle(false, Some(77), "shutting-down 100", 105),
            Lifecycle::ShuttingDown
        );
        assert_eq!(
            classify_lifecycle(false, Some(77), "shutting-down 100", 111),
            Lifecycle::Unresponsive { pid: 77 }
        );
        assert_eq!(
            classify_lifecycle(false, Some(77), "", 100),
            Lifecycle::Unresponsive { pid: 77 }
        );
        assert_eq!(
            classify_lifecycle(true, Some(77), "shutting-down 100", 101),
            Lifecycle::Running
        );
    }

    #[test]
    fn lock_holder_parser_matches_only_exact_flock_inode() {
        let dir = temp_dir("lock-holder-parser");
        let path = dir.join("control.lock");
        let file = lock_socket(&path).unwrap();
        let metadata = file.metadata().unwrap();
        let device = format!(
            "{:02x}:{:02x}:{}",
            libc::major(metadata.dev()),
            libc::minor(metadata.dev()),
            metadata.ino()
        );
        let locks = format!(
            "1: FLOCK ADVISORY WRITE 123 {device} 0 EOF\n2: POSIX ADVISORY WRITE 456 {device} 0 EOF\n"
        );
        assert_eq!(lock_holder(&locks, &metadata), Some(123));
        let unrelated = format!("1: FLOCK ADVISORY WRITE 123 00:01:{} 0 EOF", metadata.ino());
        assert_eq!(lock_holder(&unrelated, &metadata), None);
        drop(file);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn lock_marker_writes_startup_and_shutdown_phase_atomically_in_place() {
        let dir = temp_dir("lock-marker");
        let path = dir.join("control.sock");
        let mut file = lock_socket(&path).unwrap();
        let inode = file.metadata().unwrap().ino();
        write_lock_marker(&mut file, "starting").unwrap();
        assert!(
            fs::read_to_string(path.with_extension("lock"))
                .unwrap()
                .starts_with("starting ")
        );
        write_lock_marker(&mut file, "shutting-down").unwrap();
        assert!(
            fs::read_to_string(path.with_extension("lock"))
                .unwrap()
                .starts_with("shutting-down ")
        );
        assert_eq!(file.metadata().unwrap().ino(), inode);
        drop(file);
        fs::remove_dir_all(dir).unwrap();
    }
}
