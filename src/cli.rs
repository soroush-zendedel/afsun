use crate::daemon;
use afsun::{
    Result,
    config::{Config, DEFAULT},
    engine::Engine,
};
use std::{
    env, fs,
    io::{self, Write},
    path::PathBuf,
};
const HELP: &str = r#"afsun • Linux input remapper
  test                            raw remote test, Enter advances, q exits
  check [mosart|hp]               preview saved bindings and filtering, Enter exits
  check --replay LOG              preview a saved raw dial trace offline
  inspect | doctor                 verify interface or check current access
  discover | monitor SECONDS       USB remote diagnostics (shortcuts stay active)
  init | validate                  create or check the user TOML configuration
  daemon | start [--simulate | --allow-bash]   foreground or detached service
  command set NAME 'BASH SCRIPT'   save a local command, then bind K1 bash:NAME
  command run NAME                explicitly test a saved command as this user
  --log [N]                        newest button actions first (default 33)
  log-limit N                      persist display count, 0 stops recording
  wheel hp|mosart [MILLISECONDS]   filter a mouse via uinput until Ctrl-C
  status | show | save | reload | stop | tui
  profile|group|dial list | next | previous | activate NAME | create NAME
  profile|group|dial rename OLD NEW | delete NAME
  bind K1..K10|DIAL_PRESS|+|- ACTION    e.g. bind K1 F13
  unbind CONTROL | dial-ms MS | dial-confirmations COUNT | wheel-ms MS
  tap|press|release CONTROL        simulated daemon only
  disconnect                       simulate release and reset
  report 06 01 1d 00 00 00 00 00  simulate a hex HID report
Use AFSUN_CONFIG to override the user config path. Bindings and edits
save immediately. Use save to persist runtime selections. Live modes
grab the selected device and need read access plus /dev/uinput."#;
pub fn home() -> Result<PathBuf> {
    Ok(env::var_os("HOME").ok_or("missing HOME")?.into())
}
fn path() -> Result<PathBuf> {
    if let Some(p) = env::var_os("AFSUN_CONFIG") {
        return Ok(p.into());
    }
    Ok(env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or(home()?.join(".config"))
        .join("afsun/config.toml"))
}
fn tui() -> Result<()> {
    let mut message = String::new();
    loop {
        let config = Config::parse(&daemon::client("show")?)?;
        let e = Engine::new(config);
        let (i, g, m) = e.indices();
        let p = &e.cfg.profiles[i];
        let group = &p.groups[g];
        let mode = &p.modes[m];
        print!("\x1b[2J\x1b[H");
        println!("AFSUN   {}\n", daemon::client("status")?);
        for n in 1..=10 {
            let k = format!("K{n}");
            println!(
                "{k:<5} {}",
                group.buttons.get(&k).map_or("disabled", String::as_str)
            );
        }
        println!(
            "\n+ {}    - {}    center {}\n",
            mode.clockwise, mode.counterclockwise, p.center
        );
        println!("[p] next profile   [g] next group   [d] next dial   [s] save   [q] quit");
        println!("Or enter a command such as bind K1 F13, dial create brush, reload\n{message}");
        print!("afsun > ");
        io::stdout().flush()?;
        let mut s = String::new();
        if io::stdin().read_line(&mut s)? == 0 {
            break;
        }
        let cmd = match s.trim() {
            "q" => break,
            "p" => "profile next",
            "g" => "group next",
            "d" => "dial next",
            "s" => "save",
            "" => continue,
            x => x,
        };
        message = daemon::client(cmd).unwrap_or_else(|e| e.to_string());
        if cmd == "stop" {
            break;
        }
    }
    Ok(())
}
pub fn run(args: &[String]) -> Result<()> {
    let parts: Vec<_> = args.iter().map(String::as_str).collect();
    match parts.as_slice() {
        [] | ["--help" | "-h" | "help"] => println!("{HELP}"),
        ["--version"] => println!("afsun {}", env!("CARGO_PKG_VERSION")),
        ["test"] => crate::control_test::run()?,
        ["check", "--replay", log] => crate::check::replay(Config::load(&path()?)?, log)?,
        ["check"] | ["check", "hp" | "mosart"] => {
            let config = if env::var_os("AFSUN_CONFIG").is_none()
                && let Ok(uid) = env::var("SUDO_UID")
            {
                // sudo resets HOME. Resolve the original account for the preview only.
                let accounts = fs::read_to_string("/etc/passwd")?;
                let dir = accounts
                    .lines()
                    .find_map(|line| {
                        let fields: Vec<_> = line.split(':').collect();
                        if fields.get(2) == Some(&uid.as_str()) {
                            fields.get(5).copied()
                        } else {
                            None
                        }
                    })
                    .ok_or("cannot find original account; set AFSUN_CONFIG")?;
                PathBuf::from(dir).join(".config/afsun/config.toml")
            } else {
                path()?
            };
            let cfg = Config::load(&config)?;
            println!("Previewing {}", config.display());
            crate::check::run(cfg, parts.get(1).copied())?;
        }
        ["check", ..] => return Err("usage: afsun check [mosart|hp]".into()),
        ["doctor"] => {
            let nodes = afsun::hardware::remote_nodes()?;
            if nodes.len() != 1 {
                return Err("expected one matching remote".into());
            }
            let (event, hid) = &nodes[0];
            let mut ok = true;
            for (file, mode) in [
                (event.clone(), libc::R_OK),
                (afsun::hardware::raw_node(hid)?, libc::R_OK),
                (PathBuf::from("/dev/uinput"), libc::R_OK | libc::W_OK),
            ] {
                let name = std::ffi::CString::new(file.as_os_str().as_encoded_bytes())?;
                // SAFETY: name is a live NUL-terminated path. No device is opened.
                let allowed = unsafe { libc::access(name.as_ptr(), mode) } == 0;
                println!(
                    "{} {} {}",
                    file.display(),
                    if mode == libc::R_OK {
                        "read"
                    } else {
                        "read/write"
                    },
                    if allowed { "available" } else { "unavailable" }
                );
                ok &= allowed;
            }
            if !ok {
                return Err("live access unavailable; simulation remains available".into());
            }
        }
        ["inspect"] => {
            let nodes = afsun::hardware::remote_nodes()?;
            if nodes.is_empty() {
                return Err("no matching USB keyboard interface".into());
            }
            for (event, hid) in nodes {
                println!("{} {}", event.display(), hid.display())
            }
        }
        ["init"] => {
            let path = path()?;
            Config::parse(DEFAULT)?;
            fs::create_dir_all(path.parent().unwrap())?;
            let mut f = fs::File::create_new(&path)?;
            f.write_all(DEFAULT.as_bytes())?;
            println!("{}", path.display())
        }
        ["validate"] => println!("{}", Engine::new(Config::load(&path()?)?).status()),
        ["daemon"] => daemon::run(&path()?, false, false)?,
        ["daemon", "--simulate"] => daemon::run(&path()?, true, false)?,
        ["daemon", "--allow-bash"] => daemon::run(&path()?, false, true)?,
        ["start"] => daemon::start(None)?,
        ["start", flag @ ("--allow-bash" | "--simulate")] => daemon::start(Some(flag))?,
        ["command", "set", name, body] => {
            crate::activity::define(name, body)?;
            println!("Saved bash:{name}")
        }
        ["command", "run", name] => crate::activity::Commands::run_once(name)?,
        ["command", ..] => return Err("usage: afsun command set NAME 'SCRIPT'".into()),
        ["--log"] | ["--log", _] => {
            let count = if parts.len() == 2 {
                parts[1].parse()?
            } else {
                let file = path()?;
                if file.exists() {
                    Config::load(&file)?.log_limit
                } else {
                    afsun::config::default_log_limit()
                }
            };
            let text = crate::activity::show(count)?;
            if !text.is_empty() {
                println!("{text}")
            }
        }
        ["wheel", model] => crate::wheel::run(model, Config::load(&path()?)?.wheel_reversal_ms)?,
        ["wheel", model, ms] => crate::wheel::run(model, ms.parse()?)?,
        ["tui"] => tui()?,
        _ => {
            let mut cmd = parts;
            cmd[0] = match cmd[0] {
                "profiles" => "profile",
                "groups" => "group",
                other => other,
            };
            println!("{}", daemon::client(&cmd.join(" "))?)
        }
    }
    Ok(())
}
