use crate::daemon;
use afsun::{Result, config::Config, engine::Engine};
use std::{
    env, fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};
const HELP: &str = r#"afsun • Linux input remapper
  setup                           detect devices and preview rootless permission setup
  permissions status|add|repair|remove [DEVICE_ID ...]|remove --all
  bluetooth-test [--grab] [--seconds N]   remote HID diagnostic, passive by default (30s, 1..120)
  vendor-test usb [--seconds N] [--activate]   experimental USB vendor report diagnostic
  vendor-test bluetooth                     read-only ACK05 BLE GATT discovery
  vendor-test bluetooth activate [--seconds N] [--write-type command|request] [--ready heartbeat|immediate]
  test                            raw remote test, Enter advances, q exits
  check [mosart|hp]               preview saved bindings and filtering, Enter exits
  check --replay LOG              preview a saved raw dial trace offline
  inspect | doctor                 verify interface or check current access
  discover [--raw]                 input inventory or original USB remote paths
  stream [ID] [--layout us|fa] [--start-delay SEC] [--demo]  type UTF-8 stdin or demo
  external streaming ID default|stop-on-press|newline|tab on|off
  external streaming ID layout us|fa
  external streaming ID native | fixed CPS | natural CPS VAR_PERCENT WORD_MS SENTENCE_MS
  external enable ID [--allow-location-identity]   allow keyboard approval without a grab
  external disable ID              disable external access and end the session
  external status [ID]             inspect presence, requests and virtual keyboard
  external approve ID CODE         approve one pending global keyboard session
  external revoke ID               end a pending or active authorization
  devices [inspect|preview|enable|disable|forget ID]   saved device management
  devices profile|group|dial ID VALUE                  device selection override
  devices profiles ID list|add NAME|remove NAME|move FROM TO  device profile sequence
  devices profile-bind ID PROFILE CONTROL ACTION       profile-specific device binding
  devices macro ID CONTROL list|replace INTERVAL STEPS...|inherit sequential macro
  devices profile-macro ID PROFILE CONTROL list|replace INTERVAL STEPS...|inherit profile macro
  devices shared-macro PROFILE GROUP CONTROL list|replace INTERVAL STEPS...|inherit shared macro
  devices profile-repeat ID PROFILE CONTROL POLICY     set/inherit profile repeat policy
  devices profile-cycle ID PROFILE CONTROL OPERATION    profile-specific device cycle
  devices profile-cycle-repeat ID PROFILE CONTROL MODE  profile-specific cycle repeat
  devices profile-setting ID PROFILE group|dial|reversal-ms VALUE
                                                       profile-specific device setting
  devices profile-unbind ID PROFILE CONTROL            restore lower-scope binding
  devices profile-disable-binding ID PROFILE CONTROL   disable at device-profile scope
  devices shared-bind PROFILE GROUP CONTROL ACTION     shared profile/group binding
  devices shared-unbind PROFILE GROUP CONTROL          restore profile default behavior
  devices driver-mode ID standard-hid|vendor           explicit ACK05 transport mode
  devices bind ID CONTROL ACTION | unbind ID CONTROL   device binding override
  devices disable-binding ID CONTROL                   explicitly disable a control
  devices repeat ID CONTROL enable|disable|inherit     hold-to-repeat policy
  devices repeat ID CONTROL DELAY_MS INTERVAL_MS        configure repeat timing
  devices cycle ID CONTROL list|add|set|move|remove|replace|inherit|disable   device cycle
  devices cycle-repeat ID CONTROL native|none|inherit OR cycle [DELAY_MS INTERVAL_MS]
  devices reversal-ms ID VALUE|inherit                 device filter override
  wizard                         interactively bind a control on a saved active device
  devices enable ID --allow-location-identity   accept model and port matching
  monitor SECONDS                  USB remote diagnostics (shortcuts stay active)
  init [--legacy] | validate       create or check the user TOML configuration
  daemon | start [--simulate | --allow-bash]   foreground or detached service
  command list|show NAME|set NAME 'SCRIPT'|create NAME KIND|edit NAME
  command rename OLD NEW|duplicate OLD NEW|delete NAME|references NAME|run NAME
                                  manage/test private named commands; KIND is bash|shell|python|program
  notifications status|test|enable|disable|set EVENT on|off|duration MS
  --log [N]                        newest button actions first (default 33)
  log-limit N                      persist display count, 0 stops recording
  wheel hp|mosart [MILLISECONDS]   filter a mouse via uinput until Ctrl-C
  status [--verbose|--json]        readable status, technical details, or JSON
  show | save | reload | stop | tui
  profile|group|dial list | next | previous | activate NAME | create NAME
  profile|group|dial rename OLD NEW | delete NAME
  bind BTN_SIDE|WHEEL_UP|KEY_A|K1..K10|DIAL_PRESS|+|- ACTION    e.g. bind K1 F13
  cycle PROFILE GROUP CONTROL list|add|set|move|remove|replace|clear   shared cycle
  cycle-repeat PROFILE GROUP CONTROL native|none|inherit OR cycle [DELAY_MS INTERVAL_MS]
  unbind CONTROL | dial-ms MS | dial-confirmations COUNT | wheel-ms MS
  tap|press|release CONTROL        simulated daemon only
  disconnect                       simulate release and reset
  report 06 01 1d 00 00 00 00 00  simulate a hex HID report
Use AFSUN_CONFIG to override the user config path. Bindings and edits
save immediately. Use save to persist runtime selections. Live modes
grab the selected device and need read access plus /dev/uinput."#;

fn help_text() -> String {
    format!(
        "{HELP}\nInternal actions: {}",
        afsun::engine::internal_action_names(true).join(", ")
    )
}
pub fn home() -> Result<PathBuf> {
    Ok(env::var_os("HOME").ok_or("missing HOME")?.into())
}
pub(crate) fn path() -> Result<PathBuf> {
    if let Some(p) = env::var_os("AFSUN_CONFIG") {
        let path = PathBuf::from(p);
        if path.is_file() || env::var_os("SUDO_UID").is_none() {
            return Ok(path);
        }
        eprintln!(
            "AFSUN_CONFIG={} is missing under sudo. Using the invoking user's standard config location.",
            path.display()
        );
    }
    let base = if let Ok(uid) = env::var("SUDO_UID") {
        let accounts = fs::read_to_string("/etc/passwd")?;
        PathBuf::from(
            accounts
                .lines()
                .find_map(|line| {
                    let f: Vec<_> = line.split(':').collect();
                    (f.get(2) == Some(&uid.as_str()))
                        .then(|| f.get(5).copied())
                        .flatten()
                })
                .ok_or("cannot find invoking user's home; set AFSUN_CONFIG")?,
        )
    } else {
        env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or(home()?.join(".config"))
    };
    Ok(base.join("afsun/config.toml"))
}

fn access(path: &Path, mode: i32) -> bool {
    let Ok(name) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) else {
        return false;
    };
    // SAFETY: name is a live NUL-terminated path. access does not open the target.
    unsafe { libc::access(name.as_ptr(), mode) == 0 }
}

fn configuration_check(path: &Path, uid: u32) -> (String, bool) {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return (
                format!("Configuration: {} (not created)", path.display()),
                true,
            );
        }
        Err(error) => {
            return (
                format!(
                    "Configuration: {} (metadata error: {error})",
                    path.display()
                ),
                false,
            );
        }
    };
    let safe_type = metadata.is_file();
    let owner_ok = metadata.uid() == uid;
    let private = metadata.mode() & 0o077 == 0;
    let readable = access(path, libc::R_OK);
    let writable = access(path, libc::W_OK);
    let ok = safe_type && owner_ok && private && readable && writable;
    let details = format!(
        "Configuration: {} · {} · owner uid={}{}{} · mode {:04o}{}",
        path.display(),
        if safe_type {
            "regular file"
        } else {
            "unsafe file type"
        },
        metadata.uid(),
        if owner_ok {
            ""
        } else {
            " (expected current user)"
        },
        if readable && writable {
            " · read/write available"
        } else {
            " · read/write unavailable"
        },
        metadata.mode() & 0o7777,
        if private {
            " · private"
        } else {
            " · group/other access is too broad"
        },
    );
    (details, ok)
}

pub(crate) fn doctor() -> Result<()> {
    // SAFETY: geteuid has no preconditions.
    let uid = unsafe { libc::geteuid() };
    let config = path()?;
    println!("Afsun doctor (read-only; no devices opened or changed)");
    println!("Running user uid={uid}");

    let (config_line, mut ok) = configuration_check(&config, uid);
    println!("{config_line}");
    if !ok {
        println!(
            "  Fix: restore ownership to the invoking user and keep the file mode 0600; see docs/usage.md."
        );
    }

    let socket = daemon::socket_location()?;
    let runtime = socket.parent().ok_or("invalid runtime socket path")?;
    let runtime_state = match fs::symlink_metadata(runtime) {
        Ok(metadata) => {
            let private =
                metadata.is_dir() && metadata.uid() == uid && metadata.mode() & 0o077 == 0;
            let usable = access(runtime, libc::W_OK | libc::X_OK);
            println!(
                "Runtime directory: {} · owner uid={} · mode {:04o} · {}",
                runtime.display(),
                metadata.uid(),
                metadata.mode() & 0o7777,
                if private && usable {
                    "private and writable"
                } else {
                    "permission or ownership problem"
                }
            );
            private && usable
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            println!(
                "Runtime directory: {} · not created; daemon will create a private directory",
                runtime.display()
            );
            true
        }
        Err(error) => {
            println!(
                "Runtime directory: {} · metadata error: {error}",
                runtime.display()
            );
            false
        }
    };
    ok &= runtime_state;

    let lock = socket.with_extension("lock");
    match fs::symlink_metadata(&lock) {
        Ok(metadata) => {
            let safe =
                metadata.is_file() && metadata.uid() == uid && metadata.mode() & 0o7777 == 0o600;
            println!(
                "Daemon lock: {} · owner uid={} · mode {:04o} · {}",
                lock.display(),
                metadata.uid(),
                metadata.mode() & 0o7777,
                if safe {
                    "safe"
                } else {
                    "ownership or mode problem"
                }
            );
            ok &= safe;
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            println!("Daemon lock: not created")
        }
        Err(error) => {
            println!("Daemon lock: metadata error ({error})");
            ok = false;
        }
    }
    let daemon_state = match daemon::status_readonly() {
        Ok(_) => {
            println!("Daemon: running");
            true
        }
        Err(error) => {
            println!("Daemon: not connected ({error})");
            true
        }
    };
    ok &= daemon_state;
    match external_status(None) {
        Ok(rows) => println!("{}", daemon::external::summary(&rows)),
        Err(error) => println!("External access unavailable · {error}"),
    }

    let uinput = Path::new("/dev/uinput");
    let uinput_access = access(uinput, libc::R_OK | libc::W_OK);
    println!(
        "uinput: {} · {}",
        uinput.display(),
        if uinput_access {
            "read/write available"
        } else {
            "read/write unavailable"
        }
    );
    if !uinput_access {
        println!(
            "  Fix: install the documented udev rule for the dedicated afsun-input group, then log in again. No permission changes were made."
        );
    }
    ok &= uinput_access;

    let rule = Path::new("/etc/udev/rules.d/70-afsun-input.rules");
    println!(
        "Permission rule: {} · {} (presence is not proof of correct rule contents)",
        rule.display(),
        if rule.is_file() {
            "present"
        } else {
            "not detected"
        }
    );
    println!(
        "Afsun permission group: {}",
        crate::permissions::doctor_group_summary()
    );
    let managed_rule = crate::permissions::doctor_rule_summary();
    println!("Afsun managed permission rule: {managed_rule}");
    if managed_rule.contains("unsafe or unmanaged") {
        ok = false;
        println!(
            "  Fix: ask an administrator to inspect the Afsun-specific rule path; it was not changed."
        );
    }

    match crate::permissions::selectable() {
        Ok(items) => {
            for item in &items {
                let mode_label = item.remote_mode.map(|mode| match mode {
                    afsun::devices::RemoteMode::StandardHid => "Standard HID",
                    afsun::devices::RemoteMode::Vendor => "Vendor Mode",
                });
                if let Some(mode) = mode_label {
                    println!(
                        "Configured remote mode: {} · controls {}",
                        mode,
                        afsun::devices::remote_controls(item.remote_mode.unwrap())
                    );
                }
                for target in &item.plan.input {
                    println!(
                        "Input candidate: {} · {} · {}",
                        item.plan.driver,
                        target.node.display(),
                        if access(&target.node, libc::R_OK) {
                            "read available"
                        } else {
                            ok = false;
                            "read unavailable"
                        }
                    );
                }
                if item.plan.hid.is_some() {
                    let hid_nodes = item
                        .plan
                        .trigger_paths
                        .iter()
                        .filter(|path| {
                            path.file_name()
                                .is_some_and(|name| name.to_string_lossy().starts_with("hidraw"))
                        })
                        .map(|path| Path::new("/dev").join(path.file_name().unwrap()))
                        .collect::<Vec<_>>();
                    let write_required = item.hid_write_required;
                    for hid in hid_nodes {
                        let readable = access(&hid, libc::R_OK);
                        let writable = !write_required || access(&hid, libc::W_OK);
                        println!(
                            "HID interface ({}): {} · read {}{}",
                            mode_label.unwrap_or("required"),
                            hid.display(),
                            if readable { "available" } else { "unavailable" },
                            if write_required {
                                format!(
                                    ", write {}",
                                    if writable { "available" } else { "unavailable" }
                                )
                            } else {
                                String::new()
                            }
                        );
                        if !readable || !writable {
                            ok = false;
                        }
                    }
                }
            }
            println!(
                "Input inventory: {} supported configured interface candidate(s); metadata-only",
                items.len()
            );
        }
        Err(error) => {
            println!("Input inventory: unavailable ({error})");
            ok = false;
        }
    }
    if ok {
        println!("Permission diagnostics completed.");
        Ok(())
    } else {
        Err("one or more rootless access checks failed; follow the permission setup in docs/usage.md".into())
    }
}

fn interactive_terminal() -> bool {
    // SAFETY: isatty only inspects the open standard descriptor numbers.
    should_open_tui(unsafe { libc::isatty(libc::STDIN_FILENO) == 1 }, unsafe {
        libc::isatty(libc::STDOUT_FILENO) == 1
    })
}

fn should_open_tui(stdin_is_terminal: bool, stdout_is_terminal: bool) -> bool {
    stdin_is_terminal && stdout_is_terminal
}

fn command_reference_config(path: &Path) -> Result<Config> {
    match daemon::lifecycle()? {
        daemon::Lifecycle::Running => Config::parse(&daemon::client("show")?),
        daemon::Lifecycle::Stopped => {
            if path.exists() {
                Config::load(path)
            } else {
                Config::initial()
            }
        }
        daemon::Lifecycle::Starting | daemon::Lifecycle::ShuttingDown => Err(
            "cannot safely inspect command references while the daemon is starting or shutting down".into(),
        ),
        daemon::Lifecycle::Unresponsive { pid } => Err(format!(
            "cannot safely inspect command references: daemon process {pid} holds the lifecycle lock but does not answer IPC"
        ).into()),
    }
}

pub(crate) fn notification_config_change(
    key: &str,
    value: Option<bool>,
    duration: Option<u32>,
) -> Result<String> {
    let path = path()?;
    let request = if key == "duration" {
        format!(
            "notifications duration {}",
            duration.ok_or("missing duration")?
        )
    } else {
        format!(
            "notifications set {key} {}",
            if value.unwrap_or(false) { "on" } else { "off" }
        )
    };
    match daemon::lifecycle()? {
        daemon::Lifecycle::Running => daemon::client(&request),
        daemon::Lifecycle::Stopped => {
            let mut cfg = if path.exists() {
                Config::load(&path)?
            } else {
                Config::initial()?
            };
            if key == "duration" {
                cfg.notifications.duration_ms = duration.ok_or("missing duration")?;
            } else {
                let enabled = value.ok_or("missing notification value")?;
                match key {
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
            }
            cfg.validate()?;
            cfg.save(&path)?;
            Ok("Notification preferences saved; they apply when the daemon starts.".into())
        }
        _ => {
            Err("cannot change notification preferences while daemon lifecycle is changing".into())
        }
    }
}

pub(crate) fn external_status(id: Option<&str>) -> Result<Vec<daemon::external::Status>> {
    let path = path()?;
    let cfg = if path.exists() {
        Config::load(&path)?
    } else {
        Config::initial()?
    };
    let live = match daemon::lifecycle()? {
        daemon::Lifecycle::Running => true,
        daemon::Lifecycle::Stopped => false,
        _ => return Err("daemon status unavailable".into()),
    };
    daemon::external::inspect(&cfg, live, id)
}

pub(crate) fn external(args: &[&str]) -> Result<String> {
    if args
        .iter()
        .any(|a| a.is_empty() || a.chars().any(char::is_whitespace))
    {
        return Err("invalid external access argument".into());
    }
    match args {
        ["streaming", _, ..] => daemon::device_command(&path()?, args),
        ["enable", id] => daemon::device_command(&path()?, &["external-enable", id]),
        ["enable", id, "--allow-location-identity"] => {
            eprintln!("{}", afsun::devices::LOCATION_WARNING);
            daemon::device_command(&path()?, &["external-enable", id, "--allow-location-identity"])
        }
        ["disable", id] => daemon::device_command(&path()?, &["external-disable", id]),
        ["status"] | ["status", _] => Ok(daemon::external::summary(&external_status(args.get(1).copied())?)),
        ["approve", _, _] | ["revoke", _] => daemon::client(&format!("external {}",args.join(" "))),
        _ => Err("usage: afsun external status [ID] | streaming ID SETTING ... | enable ID [--allow-location-identity] | disable ID | approve ID CODE | revoke ID".into()),
    }
}

pub fn run(args: &[String]) -> Result<()> {
    let parts: Vec<_> = args.iter().map(String::as_str).collect();
    match parts.as_slice() {
        [] if interactive_terminal() => crate::tui::run()?,
        [] | ["--help" | "-h" | "help"] => println!("{}", help_text()),
        ["--version"] => println!("afsun {}", env!("CARGO_PKG_VERSION")),
        ["setup"] => crate::permissions::setup(&path()?)?,
        ["permissions", rest @ ..] => crate::permissions::command(
            &rest
                .iter()
                .map(|part| (*part).to_owned())
                .collect::<Vec<_>>(),
        )?,
        ["stream", rest @ ..] => crate::stream::run(rest)?,
        ["external", rest @ ..] => println!("{}", external(rest)?),
        ["devices", rest @ ..] => {
            if matches!(rest, ["enable", _, "--allow-location-identity"]) {
                eprintln!("{}", afsun::devices::LOCATION_WARNING);
            }
            println!("{}", daemon::device_command(&path()?, rest)?)
        }
        ["wizard", options @ ..] => crate::wizard::run(options)?,
        ["bluetooth-test", options @ ..] => {
            if options.contains(&"--grab") {
                daemon::signals();
            }
            afsun::hardware::bluetooth::capture(options, daemon::stopping)?
        }
        ["vendor-test", options @ ..] => {
            let activation = options.contains(&"--activate") || options.get(1) == Some(&"activate");
            let check_sessions = || {
                refuse_active_remote_vendor_session()
                    .map_err(|error| io::Error::other(error.to_string()))
            };
            if activation {
                check_sessions()?;
                daemon::signals();
            }
            afsun::hardware::vendor::command(options, daemon::stopping, check_sessions)?;
        }
        ["test"] => crate::control_test::run()?,
        ["check", "--replay", log] => crate::check::replay(Config::load(&path()?)?, log)?,
        ["check"] | ["check", "hp" | "mosart"] => {
            let config = path()?;
            let cfg = Config::load(&config)?;
            println!("Previewing {}", config.display());
            crate::check::run(cfg, parts.get(1).copied())?;
        }
        ["check", ..] => return Err("usage: afsun check [mosart|hp]".into()),
        ["doctor"] => doctor()?,
        ["status", options @ ..] => crate::status::run(options)?,
        ["inspect"] => {
            let nodes = afsun::hardware::remote_nodes()?;
            if nodes.is_empty() {
                return Err("no matching USB keyboard interface".into());
            }
            for (event, hid) in nodes {
                println!("{} {}", event.display(), hid.display())
            }
        }
        ["init"] | ["init", "--legacy"] => {
            let path = path()?;
            let config = if parts.len() == 1 {
                Config::initial()?
            } else {
                Config::parse(afsun::config::DEFAULT)?
            };
            config.create(&path)?;
            println!("{}", path.display())
        }
        ["validate"] => println!("{}", Engine::new(Config::load(&path()?)?).status()),
        ["daemon"] => daemon::run(&path()?, false, false)?,
        ["daemon", "--simulate"] => daemon::run(&path()?, true, false)?,
        ["daemon", "--allow-bash"] => daemon::run(&path()?, false, true)?,
        ["stop"] => println!("{}", daemon::stop()?),
        ["start"] => daemon::start(None)?,
        ["start", flag @ ("--allow-bash" | "--simulate")] => daemon::start(Some(flag))?,
        ["command", "set", name, body] => {
            crate::activity::define(name, body)?;
            println!("Saved bash:{name}")
        }
        ["command", "create", name, kind] => {
            let kind = crate::activity::CommandKind::parse(kind)?;
            crate::activity::edit(name, kind, None)?;
            println!("Saved {kind:?} command {name}; it was not executed")
        }
        ["command", "edit", name] => {
            let definition = crate::activity::definition(name)?;
            crate::activity::edit(name, definition.kind, Some(&definition.body))?;
            println!("Saved command {name}; it was not executed")
        }
        ["command", "list"] => {
            for definition in crate::activity::list()? {
                println!("{}\t{:?}", definition.name, definition.kind);
            }
        }
        ["command", "show", name] => {
            let definition = crate::activity::definition(name)?;
            println!("{} ({:?})\n{}", definition.name, definition.kind, definition.body);
        }
        ["command", "references", name] => {
            let config_path = path()?;
            let config = command_reference_config(&config_path)?;
            let references = crate::activity::references(&config, name);
            if references.is_empty() { println!("No binding references command {name}"); }
            for reference in references {
                println!("{}\t{}\t{}\t{}\t{}", reference.device, reference.profile, reference.group, reference.control, reference.scope);
            }
        }
        ["command", "rename", old, new] => {
            let config_path = path()?;
            let config = command_reference_config(&config_path)?;
            crate::activity::ensure_unreferenced(&config, old)?;
            crate::activity::rename(old, new)?;
            println!("Renamed command {old} to {new}");
        }
        ["command", "duplicate", old, new] => {
            crate::activity::duplicate(old, new)?;
            println!("Duplicated command {old} as {new}");
        }
        ["command", "delete", name] => {
            let config_path = path()?;
            let config = command_reference_config(&config_path)?;
            crate::activity::ensure_unreferenced(&config, name)?;
            crate::activity::delete(name)?;
            println!("Deleted command {name}");
        }
        ["command", "run" | "test", name] => crate::activity::Commands::run_once(name)?,
        ["command", "status"] => match daemon::client("command status") {
            Ok(fields) => {
                let mut fields = fields.trim().split('\t');
                let enabled = fields.next().unwrap_or("unknown");
                let running = fields.next().unwrap_or("?");
                let simulated = fields.next() == Some("simulation");
                println!(
                    "Command execution: {} for this session\nRunning commands: {running}{}",
                    if enabled == "enabled" { "enabled" } else { "disabled" },
                    if simulated { " · simulation mode" } else { "" }
                );
            }
            Err(_) => println!("Command execution: unavailable (daemon stopped or IPC unavailable)"),
        },
        ["command", ..] => return Err("usage: afsun command list|show NAME|set NAME SCRIPT|create NAME KIND|edit NAME|rename OLD NEW|duplicate OLD NEW|delete NAME|references NAME|run NAME|status".into()),
        ["notifications", "status"] => {
            let config_path = path()?;
            match daemon::lifecycle()? {
                daemon::Lifecycle::Running => {
                    let cfg = Config::parse(&daemon::client("show")?)?;
                    println!("{}", crate::notifications::settings_status(&cfg.notifications));
                }
                daemon::Lifecycle::Stopped => {
                    let cfg = if config_path.exists() { Config::load(&config_path)? } else { Config::initial()? };
                    println!("{}", crate::notifications::settings_status(&cfg.notifications));
                }
                _ => return Err("notification status unavailable while daemon lifecycle is changing".into()),
            }
        }
        ["notifications", "test"] => match daemon::lifecycle()? {
            daemon::Lifecycle::Running => println!("{}", daemon::client("notifications test")?),
            daemon::Lifecycle::Stopped => {
                let config_path = path()?;
                let cfg = if config_path.exists() { Config::load(&config_path)? } else { Config::initial()? };
                crate::notifications::Notifier::new(cfg.notifications).test();
                println!("test notification queued for the current user's system service");
            }
            _ => return Err("cannot test notifications while daemon lifecycle is changing".into()),
        },
        ["notifications", "enable"] => println!("{}", notification_config_change("enabled", Some(true), None)?),
        ["notifications", "disable"] => println!("{}", notification_config_change("enabled", Some(false), None)?),
        ["notifications", "set", key, value @ ("on" | "off")] => println!("{}", notification_config_change(key, Some(*value == "on"), None)?),
        ["notifications", "duration", value] => println!("{}", notification_config_change("duration", None, Some(value.parse()?))?),
        ["notifications", ..] => return Err("usage: afsun notifications status|test|enable|disable|set EVENT on|off|duration MS".into()),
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
        ["tui"] => crate::tui::run()?,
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

fn refuse_active_remote_vendor_session() -> Result<()> {
    let socket = daemon::socket_location()?;
    if !socket.exists() {
        return Ok(());
    }
    let states = daemon::managed_device_states().map_err(|error| {
        format!(
            "cannot verify Afsun daemon sessions before vendor-mode activation: {error}; stop the daemon or resolve its IPC issue first"
        )
    })?;
    if let Some(remote) = states.iter().find(|state| {
        state.name.to_ascii_lowercase().contains("shortcut remote")
            && !matches!(state.state.as_str(), "disabled" | "disconnected")
    }) {
        return Err(format!(
            "refusing vendor-mode activation while Afsun has a {} remote session ({}) · {}; disable or stop only that remote session first",
            remote.transport, remote.state, remote.name
        )
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod permission_tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    fn temp_dir(label: &str) -> PathBuf {
        let path = env::temp_dir().join(format!("afsun-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir(&path).unwrap();
        path
    }

    #[test]
    fn no_argument_default_uses_tui_only_when_both_standard_streams_are_terminals() {
        assert!(super::should_open_tui(true, true));
        assert!(!super::should_open_tui(false, true));
        assert!(!super::should_open_tui(true, false));
        assert!(!super::should_open_tui(false, false));
    }

    #[test]
    fn cli_help_uses_only_canonical_internal_action_names() {
        let help = help_text();
        for action in afsun::engine::internal_action_names(true) {
            assert!(help.contains(action), "missing {action} from help");
            afsun::engine::action(action).expect("help action must be accepted");
        }
        assert!(!help.contains("dial.next,"));
    }

    #[test]
    fn doctor_accepts_private_user_owned_configuration() {
        let dir = temp_dir("doctor-config");
        let path = dir.join("config.toml");
        fs::write(&path, "version = 1\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        // SAFETY: geteuid has no preconditions.
        let uid = unsafe { libc::geteuid() };
        let (report, okay) = configuration_check(&path, uid);
        assert!(okay, "{report}");
        assert!(report.contains("private"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn doctor_rejects_broad_or_symlink_configuration_targets() {
        let dir = temp_dir("doctor-unsafe");
        let target = dir.join("target.toml");
        fs::write(&target, "version = 1\n").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
        // SAFETY: geteuid has no preconditions.
        let uid = unsafe { libc::geteuid() };
        let (report, okay) = configuration_check(&target, uid);
        assert!(!okay);
        assert!(report.contains("too broad"));
        let link = dir.join("config.toml");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let (_, okay) = configuration_check(&link, uid);
        assert!(!okay);
        let (_, okay) = configuration_check(&target, uid.wrapping_add(1));
        assert!(!okay);
        fs::remove_dir_all(dir).unwrap();
    }
}
