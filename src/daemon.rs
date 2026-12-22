use afsun::{
    Result,
    config::{Config, button},
    engine::{Engine, Event},
    hardware::{Decoder, Remote},
    output::uinput::Output,
};
use std::{
    env, fs,
    io::{self, Read, Write},
    os::fd::AsRawFd,
    os::unix::{
        fs::{DirBuilderExt, MetadataExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

static STOP: AtomicBool = AtomicBool::new(false);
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
fn socket() -> Result<PathBuf> {
    let root = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or(crate::cli::home()?.join(".cache"));
    let dir = root.join("afsun");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let m = fs::symlink_metadata(&dir)?;
    // SAFETY: geteuid has no preconditions.
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
        return Err("need private, user-owned runtime directory".into());
    }
    Ok(dir.join("control.sock"))
}
pub fn client(request: &str) -> Result<String> {
    let mut stream = UnixStream::connect(socket()?)
        .map_err(|e| format!("cannot connect to afsun daemon: {e}"))?;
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

struct Session {
    commands: crate::activity::Commands,
    engine: Engine,
    decoder: Decoder,
    output: Option<Output>,
    remote: Option<Remote>,
    since: Instant,
    detail: String,
}
impl Session {
    fn press(&mut self, key: &str) -> Result<Vec<Event>> {
        let p = &self.engine.cfg.profiles[self.engine.indices().0];
        let context = format!("{}/{}/{}", p.name, p.group, p.mode);
        let Some((binding, events)) = self
            .engine
            .activate(key, self.since.elapsed().as_micros() as u64)?
        else {
            return Ok(vec![]);
        };
        let status = self.commands.dispatch(&binding, self.output.is_none());
        if self.engine.cfg.log_limit != 0
            && let Err(e) = crate::activity::record(&context, key, &binding, status)
        {
            eprintln!("history unavailable: {e}");
        }
        Ok(events)
    }

    fn emit(&mut self, events: Vec<Event>) -> Result<String> {
        if let Some(output) = &mut self.output {
            output.send(&events)?;
        }
        Ok(format!("{events:?}"))
    }
    fn release(&mut self) -> Result<()> {
        self.decoder = Decoder::default();
        let events = self.engine.release_all();
        self.emit(events)?;
        Ok(())
    }
    fn handle(&mut self, request: &str, path: &Path) -> Result<String> {
        let words: Vec<_> = request.split_whitespace().collect();
        let (i, g, m) = self.engine.indices();
        let mut cfg = self.engine.cfg.clone();
        let p = &mut cfg.profiles[i];
        let mut save = false;
        match words.as_slice() {
            ["status"] => {
                return Ok(format!(
                    "{} {} bash={} log_limit={}",
                    self.detail,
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
                return Ok(format!("saved {}", path.display()));
            }
            ["reload"] => cfg = Config::load(path)?,
            ["tap" | "press" | "release", key] if self.output.is_none() => {
                let mut events = vec![];
                if words[0] != "release" {
                    events = self.press(key)?
                }
                if words[0] != "press" {
                    events.extend(self.engine.up(key))
                }
                return Ok(format!("{} {}", self.emit(events)?, self.engine.status()));
            }
            ["disconnect"] if self.output.is_none() => {
                self.decoder = Decoder::default();
                let events = self.engine.release_all();
                return self.emit(events);
            }
            ["report", bytes @ ..] if self.output.is_none() => {
                let data = bytes
                    .iter()
                    .map(|b| u8::from_str_radix(b, 16))
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                let events = self.report(&data)?;
                return Ok(format!("{events:?} {}", self.engine.status()));
            }
            ["bind", key, value] => {
                match *key {
                    "DIAL_PRESS" => p.center = value.to_string(),
                    "+" => p.modes[m].clockwise = value.to_string(),
                    "-" => p.modes[m].counterclockwise = value.to_string(),
                    k if button(k) => {
                        p.groups[g].buttons.insert(k.into(), value.to_string());
                    }
                    _ => return Err("expected K1..K10, DIAL_PRESS, + or -".into()),
                }
                save = true;
            }
            ["unbind", key] => return self.handle(&format!("bind {key} disabled"), path),
            ["wheel-ms", value] => {
                cfg.wheel_reversal_ms = value.parse()?;
                save = true;
            }
            ["dial-confirmations", value] => {
                p.dial_confirmations = value.parse()?;
                save = true;
            }
            ["dial-ms", value] => {
                p.dial_reversal_ms = value.parse()?;
                save = true;
            }
            [kind, "list" | "modes"] => return Ok(self.engine.names(kind)?.join(" ")),
            [kind, "rename", from, to] => {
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
            [kind, "activate", target] | [kind, target @ ("next" | "previous")] => {
                let events = self.engine.select(kind, target)?;
                self.emit(events)?;
                return Ok(self.engine.status());
            }
            _ => return Err("unknown request or invalid arguments (see afsun --help)".into()),
        }
        cfg.validate()?;
        if save {
            cfg.save(path)?
        }
        self.release()?;
        self.engine = Engine::new(cfg);
        Ok(self.engine.status())
    }
    fn report(&mut self, data: &[u8]) -> Result<Vec<Event>> {
        let mut events = vec![];
        for (key, down) in self.decoder.decode(data)? {
            if down {
                events.extend(self.press(key)?);
            } else {
                events.extend(self.engine.up(key))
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
    fn serve(&mut self, listener: UnixListener, path: &Path) -> Result<()> {
        let mut next = Instant::now();
        while !stopping() {
            self.commands.reap();
            if self.output.is_some() && self.remote.is_none() && Instant::now() >= next {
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
            let mut fds = [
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
            // SAFETY: both entries remain live for the bounded poll.
            if unsafe { libc::poll(fds.as_mut_ptr(), 2, 200) } < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(e.into());
            }
            if fds[1].revents != 0 {
                let input = self.remote.as_mut().unwrap().read();
                match input {
                    Ok(bytes) => {
                        let events = self.report(&bytes)?;
                        self.emit(events)?;
                    }
                    Err(e)
                        if e.kind() == io::ErrorKind::WouldBlock
                            && fds[1].revents == libc::POLLIN => {}
                    Err(_) => {
                        self.release()?;
                        self.remote = None;
                        self.detail = "disconnected".into();
                    }
                }
            }
            if fds[0].revents & libc::POLLIN != 0 {
                let (stream, _) = listener.accept()?;
                if let Err(e) = self.request(stream, path) {
                    eprintln!("control request: {e}")
                }
            }
        }
        Ok(())
    }
}
struct SocketGuard(PathBuf);
impl Drop for SocketGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
pub fn run(path: &Path, simulate: bool, allow_bash: bool) -> Result<()> {
    let commands = crate::activity::Commands::new(allow_bash && !simulate)?;
    let cfg = Config::load(path)?;
    let sock = socket()?;
    let lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(sock.with_extension("lock"))?;
    lock.try_lock().map_err(|_| "daemon already running")?;
    if sock.exists() {
        fs::remove_file(&sock)?
    }
    let listener = UnixListener::bind(&sock)?;
    let _guard = SocketGuard(sock);
    signals();
    let output = if simulate {
        None
    } else {
        let out = Output::open()?;
        std::thread::sleep(Duration::from_millis(500));
        Some(out)
    };
    let mut state = Session {
        commands,
        engine: Engine::new(cfg),
        decoder: Decoder::default(),
        remote: None,
        output,
        since: Instant::now(),
        detail: if simulate { "simulation" } else { "starting" }.into(),
    };
    let result = state.serve(listener, path);
    state.release()?;
    result
}

pub fn start(option: Option<&str>) -> Result<()> {
    use std::{
        os::unix::process::CommandExt,
        process::{Command, Stdio},
    };
    if client("status").is_ok() {
        return Err("already running; stop the daemon before changing options".into());
    }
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
        if let Ok(status) = client("status") {
            println!("{status}");
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    Err("daemon startup timed out".into())
}
