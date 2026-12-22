//! Local command definitions are intentionally separate from portable profiles.
use afsun::{Result, engine::command_name};
use std::{
    env, fs,
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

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
    if body.trim().is_empty() {
        return Err("empty command".into());
    }
    let file = script(name)?;
    let temp = file.with_extension(format!("tmp-{}", std::process::id()));
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    writeln!(f, "{body}")?;
    fs::rename(temp, file)?;
    Ok(())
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
    children: Vec<Child>,
}
impl Commands {
    pub fn new(enabled: bool) -> Result<Self> {
        if enabled {
            unprivileged()?;
        }
        Ok(Self {
            enabled,
            children: vec![],
        })
    }
    pub fn reap(&mut self) {
        self.children
            .retain_mut(|child| matches!(child.try_wait(), Ok(None)));
    }
    pub fn launch(&mut self, name: &str) -> Result<()> {
        if !self.enabled {
            return Err("Bash is disabled".into());
        }
        self.reap();
        if self.children.len() >= 8 {
            return Err("command concurrency limit reached".into());
        }
        let file = script(name)?;
        let meta = fs::symlink_metadata(&file)?;
        // SAFETY: geteuid takes no arguments.
        if !meta.is_file() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o022 != 0 {
            return Err("unsafe script permissions".into());
        }
        let child = Command::new("/bin/bash")
            .args(["--noprofile", "--norc", "--"])
            .arg(file)
            .env_remove("BASH_ENV")
            .env_remove("ENV")
            .current_dir(crate::cli::home()?)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        self.children.push(child);
        Ok(())
    }
    pub fn run_once(name: &str) -> Result<()> {
        let mut runner = Self::new(true)?;
        runner.launch(name)?;
        let result = runner.children[0].wait()?;
        if !result.success() {
            return Err(format!("bash:{name} exited with {result}").into());
        }
        Ok(())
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
            return "blocked";
        }
        match self.launch(name) {
            Ok(()) => "launched",
            Err(e) => {
                eprintln!("cannot launch {name}: {e}");
                "failed"
            }
        }
    }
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
