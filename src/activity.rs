//! Local command definitions are intentionally separate from portable profiles.
use afsun::{Result, engine::command_name};
use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const COMMAND_MIN_INTERVAL: Duration = Duration::from_millis(200);
const COMMAND_RATE_HISTORY_MAX: usize = 256;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CommandKind {
    #[default]
    Bash,
    Shell,
    Python,
    Program,
}

impl CommandKind {
    fn marker(self) -> &'static str {
        match self {
            Self::Bash => "bash",
            Self::Shell => "shell",
            Self::Python => "python",
            Self::Program => "program",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "bash" => Ok(Self::Bash),
            "shell" => Ok(Self::Shell),
            "python" => Ok(Self::Python),
            "program" => Ok(Self::Program),
            _ => Err("command kind must be bash, shell, python or program".into()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandDefinition {
    pub name: String,
    pub kind: CommandKind,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandReference {
    pub device: String,
    pub profile: String,
    pub group: String,
    pub control: String,
    pub scope: String,
}

pub fn references(config: &afsun::config::Config, name: &str) -> Vec<CommandReference> {
    let binding_name = format!("bash:{name}");
    let mut found = Vec::new();
    let mut add =
        |device: &str, profile: &str, group: &str, control: &str, scope: &str, value: &str| {
            if value == binding_name {
                found.push(CommandReference {
                    device: device.into(),
                    profile: profile.into(),
                    group: group.into(),
                    control: control.into(),
                    scope: scope.into(),
                });
            }
        };
    for profile in &config.profiles {
        for group in &profile.groups {
            for (control, value) in &group.buttons {
                add(
                    "Shared profile",
                    &profile.name,
                    &group.name,
                    control,
                    "shared profile",
                    value,
                );
            }
        }
        add(
            "Shared profile",
            &profile.name,
            &profile.group,
            "DIAL_PRESS",
            "shared profile",
            &profile.center,
        );
        for mode in &profile.modes {
            add(
                "Shared profile",
                &profile.name,
                &profile.group,
                "+",
                "shared profile",
                &mode.clockwise,
            );
            add(
                "Shared profile",
                &profile.name,
                &profile.group,
                "-",
                "shared profile",
                &mode.counterclockwise,
            );
        }
    }
    for device in config.devices.iter().flatten() {
        for (control, value) in &device.bindings {
            add(&device.name, "All profiles", "*", control, "device", value);
        }
        for (profile, override_) in &device.profile_overrides {
            for (control, value) in &override_.bindings {
                add(&device.name, profile, "*", control, "device profile", value);
            }
        }
    }
    found
}

pub fn ensure_unreferenced(config: &afsun::config::Config, name: &str) -> Result<()> {
    let uses = references(config, name);
    if uses.is_empty() {
        return Ok(());
    }
    let details = uses
        .iter()
        .map(|reference| {
            format!(
                "{} / {} / {}",
                reference.device, reference.profile, reference.control
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    Err(
        format!("command {name} is referenced by {details}; remove or change those bindings first")
            .into(),
    )
}

fn private_dir(base: &str, default: &str, sub: &str) -> Result<PathBuf> {
    let root = env::var_os(base)
        .map(PathBuf::from)
        .unwrap_or(crate::cli::home()?.join(default));
    let dir = root.join("afsun").join(sub);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let m = fs::symlink_metadata(&dir)?;
    // SAFETY: geteuid takes no arguments.
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
        return Err(format!("expected private user-owned directory {}", dir.display()).into());
    }
    Ok(dir)
}
fn script(name: &str) -> Result<PathBuf> {
    if !command_name(name) {
        return Err("use 1–64 letters, digits, underscores or hyphens".into());
    }
    Ok(private_dir("XDG_CONFIG_HOME", ".config", "commands")?.join(name))
}
pub fn define(name: &str, body: &str) -> Result<()> {
    define_kind(name, CommandKind::Bash, body)
}

fn encoded(definition: &CommandDefinition) -> String {
    if definition.kind == CommandKind::Bash {
        // Existing plain command files remain readable and executable.
        definition.body.clone()
    } else {
        format!(
            "# afsun-command-kind: {}\n{}",
            definition.kind.marker(),
            definition.body
        )
    }
}

fn decode(name: &str, value: String) -> Result<CommandDefinition> {
    let (kind, body) = if let Some((header, body)) = value.split_once('\n')
        && let Some(kind) = header.strip_prefix("# afsun-command-kind: ")
    {
        (CommandKind::parse(kind)?, body.to_owned())
    } else {
        (CommandKind::Bash, value)
    };
    Ok(CommandDefinition {
        name: name.into(),
        kind,
        body,
    })
}

pub fn define_kind(name: &str, kind: CommandKind, body: &str) -> Result<()> {
    unprivileged()?;
    if body.trim().is_empty() {
        return Err("empty command".into());
    }
    let file = script(name)?;
    if let Ok(metadata) = fs::symlink_metadata(&file) {
        // SAFETY: geteuid has no preconditions.
        if !metadata.is_file()
            || metadata.uid() != unsafe { libc::geteuid() }
            || metadata.mode() & 0o077 != 0
        {
            return Err("refusing to replace an unsafe command file".into());
        }
    }
    let temp = file.with_extension(format!("tmp-{}-{}", std::process::id(), monotonic_nonce()));
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(&temp)?;
    if let Err(error) = f
        .write_all(
            encoded(&CommandDefinition {
                name: name.into(),
                kind,
                body: body.into(),
            })
            .as_bytes(),
        )
        .and_then(|_| f.sync_all())
        .and_then(|_| fs::rename(&temp, &file))
    {
        let _ = fs::remove_file(&temp);
        return Err(error.into());
    }
    Ok(())
}

fn monotonic_nonce() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

fn read_definition(name: &str) -> Result<CommandDefinition> {
    let file = script(name)?;
    let mut handle = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&file)?;
    let metadata = handle.metadata()?;
    // SAFETY: geteuid has no preconditions.
    if !metadata.is_file()
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.mode() & 0o077 != 0
    {
        return Err("unsafe command file ownership or permissions".into());
    }
    let mut value = String::new();
    handle.read_to_string(&mut value)?;
    decode(name, value)
}

pub fn list() -> Result<Vec<CommandDefinition>> {
    unprivileged()?;
    let dir = private_dir("XDG_CONFIG_HOME", ".config", "commands")?;
    let mut definitions = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !command_name(&name) {
            continue;
        }
        definitions.push(read_definition(&name)?);
    }
    definitions.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(definitions)
}

pub fn definition(name: &str) -> Result<CommandDefinition> {
    unprivileged()?;
    read_definition(name)
}

pub fn duplicate(old: &str, new: &str) -> Result<()> {
    unprivileged()?;
    let source = read_definition(old)?;
    if script(new)?.exists() {
        return Err(format!("command {new} already exists").into());
    }
    define_kind(new, source.kind, &source.body)
}

pub fn rename(old: &str, new: &str) -> Result<()> {
    unprivileged()?;
    let source = read_definition(old)?;
    let old_path = script(old)?;
    let new_path = script(new)?;
    if new_path.exists() {
        return Err(format!("command {new} already exists").into());
    }
    define_kind(new, source.kind, &source.body)?;
    if let Err(error) = fs::remove_file(old_path) {
        let _ = fs::remove_file(new_path);
        return Err(error.into());
    }
    Ok(())
}

pub fn delete(name: &str) -> Result<()> {
    unprivileged()?;
    let path = script(name)?;
    let metadata = fs::symlink_metadata(&path)?;
    // SAFETY: geteuid has no preconditions.
    if !metadata.is_file()
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.mode() & 0o077 != 0
    {
        return Err("unsafe command file ownership or permissions".into());
    }
    fs::remove_file(path)?;
    Ok(())
}

/// Open a private temporary buffer in the user's terminal editor. This is only
/// a text editor workflow; the contents are never executed by this function.
pub fn edit(name: &str, kind: CommandKind, initial: Option<&str>) -> Result<()> {
    unprivileged()?;
    let path = script(name)?;
    if initial.is_none() && path.exists() {
        return Err(
            format!("command {name} already exists; choose Edit or a different name").into(),
        );
    }
    let editor = env::var("VISUAL")
        .or_else(|_| env::var("EDITOR"))
        .unwrap_or_else(|_| "vi".into());
    let words = split_program(&editor)?;
    let (program, args) = words.split_first().ok_or("editor command is empty")?;
    let temp = path.with_extension(format!("edit-{}-{}", std::process::id(), monotonic_nonce()));
    let initial = initial.unwrap_or("");
    let initialize = (|| -> io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(libc::O_NOFOLLOW)
            .mode(0o600)
            .open(&temp)?;
        file.write_all(initial.as_bytes())?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(error) = initialize {
        let _ = fs::remove_file(&temp);
        return Err(error.into());
    }
    let result = Command::new(program).args(args).arg(&temp).status();
    match result {
        Ok(status) if status.success() => {
            let body = match fs::read_to_string(&temp) {
                Ok(body) => body,
                Err(error) => {
                    let _ = fs::remove_file(&temp);
                    return Err(error.into());
                }
            };
            let _ = fs::remove_file(&temp);
            define_kind(name, kind, &body)
        }
        Ok(status) => {
            let _ = fs::remove_file(&temp);
            Err(format!("editor exited with {status}; command was not changed").into())
        }
        Err(error) => {
            let _ = fs::remove_file(&temp);
            Err(format!("could not start terminal editor {program}: {error}").into())
        }
    }
}
pub fn unprivileged() -> Result<()> {
    // SAFETY: these process identity queries have no preconditions.
    if unsafe {
        libc::geteuid() == 0
            || libc::geteuid() != libc::getuid()
            || libc::getegid() != libc::getgid()
    } || !fs::read_to_string("/proc/self/status")?
        .lines()
        .any(|line| {
            line.strip_prefix("CapEff:")
                .is_some_and(|s| s.trim().chars().all(|c| c == '0'))
        })
    {
        return Err("Bash requires an unprivileged account".into());
    }
    Ok(())
}

pub struct Commands {
    pub enabled: bool,
    children: Vec<RunningChild>,
    last_launch: BTreeMap<String, Instant>,
    failures: usize,
    launches: usize,
}
struct RunningChild {
    name: String,
    child: Child,
}
impl Commands {
    pub fn new(enabled: bool) -> Result<Self> {
        if enabled {
            unprivileged()?;
        }
        Ok(Self {
            enabled,
            children: vec![],
            last_launch: BTreeMap::new(),
            failures: 0,
            launches: 0,
        })
    }
    pub fn reap(&mut self) {
        self.children
            .retain_mut(|running| match running.child.try_wait() {
                Ok(None) => true,
                Ok(Some(status)) => {
                    if !status.success() {
                        let result = format!("exit {status}");
                        if let Err(error) = record(
                            "command",
                            &running.name,
                            &format!("bash:{}", running.name),
                            &result,
                        ) {
                            eprintln!("cannot record command completion: {error}");
                        }
                        eprintln!("named command {} completed with {status}", running.name);
                    }
                    false
                }
                Err(error) => {
                    let result = format!("wait error: {error}");
                    let _ = record(
                        "command",
                        &running.name,
                        &format!("bash:{}", running.name),
                        &result,
                    );
                    false
                }
            });
    }
    pub fn launch(&mut self, name: &str) -> Result<()> {
        if !self.enabled {
            return Err("Bash is disabled".into());
        }
        self.reap();
        if self.children.len() >= 8 {
            return Err("command concurrency limit reached".into());
        }
        if self
            .last_launch
            .get(name)
            .is_some_and(|last| last.elapsed() < COMMAND_MIN_INTERVAL)
        {
            return Err("command activation rate limited (one launch per 200 ms)".into());
        }
        let definition = read_definition(name)?;
        let mut command = match definition.kind {
            CommandKind::Bash | CommandKind::Shell => Command::new("/bin/bash"),
            CommandKind::Python => Command::new("python3"),
            CommandKind::Program => {
                let words = split_program(&definition.body)?;
                let (program, args) = words.split_first().ok_or("program command is empty")?;
                let mut command = Command::new(program);
                command.args(args);
                command
            }
        };
        match definition.kind {
            CommandKind::Bash => {
                command
                    .args(["--noprofile", "--norc", "--"])
                    .arg(script(name)?);
            }
            CommandKind::Shell => {
                command
                    .args(["--noprofile", "--norc", "-c"])
                    .arg(&definition.body);
            }
            CommandKind::Python => {
                command.args(["-c", &definition.body]);
            }
            CommandKind::Program => {}
        }
        let child = command
            .env_remove("BASH_ENV")
            .env_remove("ENV")
            .current_dir(crate::cli::home()?)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        self.children.push(RunningChild {
            name: name.into(),
            child,
        });
        self.launches = self.launches.saturating_add(1);
        if self.last_launch.len() >= COMMAND_RATE_HISTORY_MAX
            && let Some(oldest) = self
                .last_launch
                .iter()
                .min_by_key(|(_, launched)| **launched)
                .map(|(name, _)| name.clone())
        {
            self.last_launch.remove(&oldest);
        }
        self.last_launch.insert(name.to_owned(), Instant::now());
        Ok(())
    }
    pub fn run_once(name: &str) -> Result<()> {
        let mut runner = Self::new(true)?;
        runner.launch(name)?;
        let result = runner.children[0].child.wait()?;
        if !result.success() {
            return Err(format!("command {name} exited with {result}").into());
        }
        Ok(())
    }
    pub fn status_fields(&mut self) -> (bool, usize) {
        self.reap();
        (self.enabled, self.children.len())
    }
    pub fn dispatch(&mut self, binding: &str, simulation: bool) -> &'static str {
        if simulation {
            return "simulated";
        }
        let Some(name) = binding.strip_prefix("bash:") else {
            return if binding == "disabled" {
                "disabled"
            } else {
                "mapped"
            };
        };
        if !self.enabled {
            self.failures = self.failures.saturating_add(1);
            return "blocked";
        }
        match self.launch(name) {
            Ok(()) => "launched",
            Err(e) => {
                self.failures = self.failures.saturating_add(1);
                eprintln!("cannot launch {name}: {e}");
                "failed"
            }
        }
    }

    pub fn failure_count(&self) -> usize {
        self.failures
    }
    pub fn launch_count(&self) -> usize {
        self.launches
    }
}

fn split_program(value: &str) -> Result<Vec<String>> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut escaped = false;
    for ch in value.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
        } else if ch == '\\' && quote != Some('\'') {
            escaped = true;
        } else if let Some(active) = quote {
            if ch == active {
                quote = None;
            } else {
                current.push(ch);
            }
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch);
        } else if ch.is_whitespace() {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if escaped || quote.is_some() {
        return Err("unclosed quote or trailing escape in executable arguments".into());
    }
    if !current.is_empty() {
        words.push(current);
    }
    if words.first().is_some_and(|word| word.starts_with('-')) {
        return Err("program path cannot begin with '-'".into());
    }
    Ok(words)
}

fn history() -> Result<PathBuf> {
    Ok(private_dir("XDG_STATE_HOME", ".local/state", "history")?.join("buttons.log"))
}
pub fn record(context: &str, key: &str, binding: &str, status: &str) -> Result<()> {
    let path = history()?;
    if path.metadata().is_ok_and(|m| m.len() >= 2 * 1024 * 1024) {
        fs::rename(&path, path.with_extension("previous"))?
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(path)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
    let seconds = libc::time_t::try_from(now.as_secs())?;
    let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: gmtime_r initializes the caller-owned tm on success.
    let tm = unsafe {
        if libc::gmtime_r(&seconds, tm.as_mut_ptr()).is_null() {
            return Err("invalid log timestamp".into());
        }
        tm.assume_init()
    };
    let stamp = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec,
        now.subsec_millis()
    );
    let line = format!("{stamp} {context} {key} {binding} {status}\n");
    file.write_all(line.as_bytes())?;
    Ok(())
}
fn read(path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(s),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e.into()),
    }
}
pub fn show(limit: usize) -> Result<String> {
    if limit > 1000 {
        return Err("log limit must be 0..1000".into());
    }
    let path = history()?;
    let current = read(&path)?;
    let older = if current.lines().count() < limit {
        read(&path.with_extension("previous"))?
    } else {
        String::new()
    };
    let lines: Vec<_> = current
        .lines()
        .rev()
        .chain(older.lines().rev())
        .take(limit)
        .collect();
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeMap, os::unix::fs::symlink, sync::Mutex};

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    struct ConfigRoot(
        Option<std::ffi::OsString>,
        Option<std::ffi::OsString>,
        PathBuf,
    );
    impl ConfigRoot {
        fn new() -> Self {
            let root = env::temp_dir().join(format!(
                "afsun-command-test-{}-{}",
                std::process::id(),
                monotonic_nonce()
            ));
            fs::create_dir(&root).unwrap();
            let previous = env::var_os("XDG_CONFIG_HOME");
            let previous_state = env::var_os("XDG_STATE_HOME");
            // SAFETY: tests that modify this process environment use ENV_LOCK.
            unsafe {
                env::set_var("XDG_CONFIG_HOME", &root);
                env::set_var("XDG_STATE_HOME", &root);
            }
            Self(previous, previous_state, root)
        }
    }
    impl Drop for ConfigRoot {
        fn drop(&mut self) {
            // SAFETY: tests that modify this process environment use ENV_LOCK.
            unsafe {
                if let Some(previous) = self.0.take() {
                    env::set_var("XDG_CONFIG_HOME", previous);
                } else {
                    env::remove_var("XDG_CONFIG_HOME");
                }
                if let Some(previous) = self.1.take() {
                    env::set_var("XDG_STATE_HOME", previous);
                } else {
                    env::remove_var("XDG_STATE_HOME");
                }
            }
            let _ = fs::remove_dir_all(&self.2);
        }
    }

    #[test]
    fn command_definitions_are_private_persistent_and_manageable() {
        let _lock = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = ConfigRoot::new();
        define("open-firefox", "firefox").unwrap();
        define_kind("python-job", CommandKind::Python, "print('ok')").unwrap();
        define_kind(
            "exec-job",
            CommandKind::Program,
            "/usr/bin/printf '%s' hello",
        )
        .unwrap();
        assert_eq!(definition("open-firefox").unwrap().kind, CommandKind::Bash);
        assert_eq!(definition("python-job").unwrap().body, "print('ok')");
        define_kind("open-firefox", CommandKind::Shell, "firefox --new-window").unwrap();
        assert_eq!(definition("open-firefox").unwrap().kind, CommandKind::Shell);
        let entries = list().unwrap();
        assert_eq!(entries.len(), 3);
        let path = root.2.join("afsun/commands/open-firefox");
        let metadata = fs::symlink_metadata(path).unwrap();
        assert_eq!(metadata.mode() & 0o777, 0o600);
        assert_eq!(metadata.uid(), unsafe { libc::geteuid() });
        duplicate("open-firefox", "open-firefox-copy").unwrap();
        rename("open-firefox-copy", "browser").unwrap();
        assert!(definition("open-firefox-copy").is_err());
        assert_eq!(definition("browser").unwrap().body, "firefox --new-window");
        delete("browser").unwrap();
        assert!(definition("browser").is_err());
    }

    #[test]
    fn command_storage_rejects_symlink_targets_and_invalid_names() {
        let _lock = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = ConfigRoot::new();
        let outside = root.2.join("outside");
        fs::write(&outside, "do not touch").unwrap();
        let dir = private_dir("XDG_CONFIG_HOME", ".config", "commands").unwrap();
        symlink(&outside, dir.join("linked")).unwrap();
        assert!(define("linked", "replacement").is_err());
        assert_eq!(fs::read_to_string(outside).unwrap(), "do not touch");
        assert!(define("../escape", "bad").is_err());
        assert!(split_program("/bin/echo 'unclosed").is_err());
    }

    #[test]
    fn command_references_cover_shared_global_and_profile_device_scopes() {
        let mut config = afsun::config::Config::initial().unwrap();
        let profile = &mut config.profiles[0];
        profile.groups[0]
            .buttons
            .insert("K1".into(), "bash:shared-task".into());
        let active_profile = config.active_profile.clone();
        config.devices = Some(vec![afsun::devices::SavedDevice {
            id: "fixture-id".into(),
            identity_policy: Default::default(),
            driver: afsun::hardware::RemoteDriver::BLUETOOTH_ID.into(),
            remote_mode: Default::default(),
            name: "Fixture remote".into(),
            enabled: true,
            profile: active_profile.clone(),
            profile_order: vec![],
            profile_overrides: BTreeMap::new(),
            group: None,
            dial: None,
            bindings: BTreeMap::from([("K2".into(), "bash:shared-task".into())]),
            repeat: BTreeMap::new(),
            cycles: BTreeMap::new(),
            macros: BTreeMap::new(),
            cycle_repeat: BTreeMap::new(),
            disabled_cycles: Default::default(),
            reversal_ms: None,
        }]);
        let device = &mut config.devices.as_mut().unwrap()[0];
        device.profile_overrides.insert(
            active_profile,
            afsun::devices::DeviceProfileOverride {
                bindings: BTreeMap::from([("K3".into(), "bash:shared-task".into())]),
                ..Default::default()
            },
        );
        let found = references(&config, "shared-task");
        assert_eq!(found.len(), 3);
        assert!(
            found
                .iter()
                .any(|reference| reference.scope == "device profile" && reference.control == "K3")
        );
        assert!(
            ensure_unreferenced(&config, "shared-task")
                .unwrap_err()
                .to_string()
                .contains("remove or change")
        );
        assert!(references(&config, "unused").is_empty());
    }

    #[test]
    fn command_launch_is_authorized_async_rate_limited_and_simulation_safe() {
        let _lock = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _root = ConfigRoot::new();
        define_kind("fast", CommandKind::Shell, "true").unwrap();
        let mut config = afsun::config::Config::initial().unwrap();
        config.profiles[0].groups[0]
            .buttons
            .insert("K1".into(), "bash:fast".into());
        let mut engine = afsun::engine::Engine::new(config);
        let (resolved, generated) = engine.activate("K1", 0).unwrap().unwrap();
        assert_eq!(resolved, "bash:fast");
        assert!(generated.is_empty());
        let mut disabled = Commands::new(false).unwrap();
        assert_eq!(disabled.dispatch(&resolved, false), "blocked");
        assert_eq!(disabled.dispatch(&resolved, true), "simulated");
        let mut enabled = Commands::new(true).unwrap();
        let started = Instant::now();
        enabled.launch("fast").unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "launch must not wait for command completion"
        );
        assert!(
            enabled
                .launch("fast")
                .unwrap_err()
                .to_string()
                .contains("rate limited")
        );
        assert!(enabled.launch("missing").is_err());
        define_kind(
            "missing-program",
            CommandKind::Program,
            "/afsun/test/no-such-program",
        )
        .unwrap();
        assert!(enabled.launch("missing-program").is_err());
        assert!(afsun::engine::action("bash:fast").is_ok());
    }

    #[test]
    fn program_argument_parser_never_interprets_shell_operators() {
        assert_eq!(
            split_program("/usr/bin/printf '%s' 'hello world'").unwrap(),
            vec!["/usr/bin/printf", "%s", "hello world"]
        );
        assert_eq!(
            split_program("/bin/echo hi; touch /tmp/nope").unwrap(),
            vec!["/bin/echo", "hi;", "touch", "/tmp/nope"]
        );
    }

    #[test]
    fn dropping_command_manager_does_not_wait_for_or_kill_launched_processes() {
        let _lock = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = ConfigRoot::new();
        let marker = root.2.join("child-finished");
        define_kind(
            "survivor",
            CommandKind::Shell,
            &format!("sleep 0.05; printf done > '{}'", marker.display()),
        )
        .unwrap();
        let mut commands = Commands::new(true).unwrap();
        commands.launch("survivor").unwrap();
        let started = Instant::now();
        drop(commands);
        assert!(started.elapsed() < Duration::from_millis(100));
        let deadline = Instant::now() + Duration::from_secs(2);
        while !marker.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(fs::read_to_string(marker).unwrap(), "done");
    }
}
