use std::{
    fs,
    path::PathBuf,
    process::{Child, Command, Output},
    thread::sleep,
    time::Duration,
};

struct TestService {
    dir: PathBuf,
    child: Option<Child>,
}
impl Drop for TestService {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}
impl TestService {
    fn command(&self, args: &str) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_afsun"));
        c.args(args.split_whitespace())
            .env_remove("SUDO_UID")
            .env("AFSUN_CONFIG", self.dir.join("config.toml"))
            .env("XDG_RUNTIME_DIR", &self.dir)
            .env("XDG_CONFIG_HOME", &self.dir)
            .env("XDG_STATE_HOME", &self.dir);
        c
    }
    fn call(&self, args: &str) -> Output {
        self.command(args).output().unwrap()
    }
    fn ok(&self, args: &str) -> String {
        let out = self.call(args);
        assert!(
            out.status.success(),
            "{args} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }
}
#[test]
fn simulated_service_maps_reports_persists_edits_and_rejects_bad_reload() {
    let dir = std::env::temp_dir().join(format!("afsun-test-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut s = TestService { dir, child: None };
    s.ok("init");
    assert!(!s.call("init").status.success());
    s.child = Some(s.command("daemon --simulate").spawn().unwrap());
    for _ in 0..100 {
        if s.dir.join("afsun/control.sock").exists() {
            break;
        }
        sleep(Duration::from_millis(10));
    }
    assert!(s.ok("status").contains("Service: Running"));
    assert!(
        s.ok("report 06 01 1d 00 00 00 00 00")
            .contains("KEY_F13, true")
    );
    assert!(
        s.ok("report 06 00 00 00 00 00 00 00")
            .contains("KEY_F13, false")
    );
    for _ in 0..2 {
        assert!(
            s.ok("report 06 01 00 00 00 00 00 00")
                .contains("KEY_LEFTCTRL, true")
        );
        assert!(s.ok("disconnect").contains("KEY_LEFTCTRL, false"));
    }
    assert!(s.ok("tap DIAL_PRESS").contains("dial=scroll"));
    s.ok("bind DIAL_PRESS Enter");
    assert!(s.ok("tap DIAL_PRESS").contains("KEY_ENTER"));
    assert!(s.ok("tap +").contains("Scroll(0, -1)"));
    s.ok("dial create other");
    s.ok("dial rename other new");
    assert!(s.ok("dial list").contains("new"));
    s.ok("dial delete new");
    assert!(!s.call("dial delete scroll").status.success());
    s.ok("group create extra");
    s.ok("group activate extra");
    s.ok("profile create second");
    s.ok("profile next");
    s.ok("save");
    assert!(
        s.ok("reload")
            .contains("profile=second group=extra dial=scroll")
    );
    assert!(!s.call("bind K1 unknown").status.success());
    s.ok("validate");
    fs::write(s.dir.join("config.toml"), "bad TOML").unwrap();
    assert!(!s.call("reload").status.success());
    let status = s.ok("status");
    assert!(status.contains("second"), "{status}");
    assert!(status.contains("extra"), "{status}");
    assert!(status.contains("Saved configuration could not be read"));
    assert!(!status.contains("\n  |"));
    s.ok("stop");
    assert!(s.child.as_mut().unwrap().wait().unwrap().success());
    assert!(!s.dir.join("afsun/control.sock").exists());
}

#[test]
fn command_bindings_and_private_history_with_configurable_tail() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("afsun-log-test-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut s = TestService { dir, child: None };
    s.ok("init");
    let script = "printf '%s' safe-marker > \"$XDG_STATE_HOME/marker\"";
    assert!(
        s.command("command set check")
            .arg(script)
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(!s.call("command set ../outside nope").status.success());
    s.child = Some(s.command("daemon --simulate").spawn().unwrap());
    for _ in 0..100 {
        if s.dir.join("afsun/control.sock").exists() {
            break;
        }
        sleep(Duration::from_millis(10));
    }
    assert!(!s.call("bind K1 bash:../outside").status.success());
    s.ok("bind K1 bash:check");
    s.ok("press K1");
    s.ok("press K1");
    s.ok("release K1");
    let log = s.ok("--log");
    assert_eq!(log.lines().count(), 1);
    assert!(log.contains("personal/drawing/zoom K1 bash:check simulated"));
    assert!(!log.contains("safe-marker"));
    assert!(!s.dir.join("marker").exists());
    for _ in 0..34 {
        s.ok("tap K2");
    }
    s.ok("tap K1");
    assert_eq!(s.ok("--log").lines().count(), 33);
    assert_eq!(s.ok("--log 40").lines().count(), 36);
    assert!(s.ok("--log 1").contains("K1 bash:check"));
    s.ok("log-limit 2");
    assert_eq!(s.ok("--log").lines().count(), 2);
    assert!(!s.call("log-limit 1001").status.success());
    s.ok("log-limit 0");
    s.ok("tap K3");
    assert_eq!(s.ok("--log 99").lines().count(), 36);
    s.ok("log-limit 3");
    s.ok("stop");
    assert!(s.child.as_mut().unwrap().wait().unwrap().success());
    assert_eq!(s.ok("--log").lines().count(), 3);
    for name in ["afsun/commands/check", "afsun/history/buttons.log"] {
        assert_eq!(
            s.dir.join(name).metadata().unwrap().permissions().mode() & 0o077,
            0
        );
    }
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        assert!(!s.call("command run check").status.success());
    } else {
        s.ok("command run check");
        assert_eq!(
            fs::read_to_string(s.dir.join("marker")).unwrap(),
            "safe-marker"
        );
    }
}

#[test]
fn check_replays_saved_window_and_resets_each_phase_without_logging() {
    let dir = std::env::temp_dir().join(format!("afsun-replay-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let s = TestService { dir, child: None };
    let mut cfg = afsun::config::Config::parse(afsun::config::DEFAULT).unwrap();
    cfg.profiles[0].dial_reversal_ms = 10;
    cfg.save(&s.dir.join("config.toml")).unwrap();
    let trace = s.dir.join("trace.log");
    fs::write(&trace,"trace phase=+ read_us=100 /dev/hidraw3 report=0601570000000000\ntrace phase=+ read_us=8100 /dev/hidraw3 report=0601560000000000\ntrace phase=- read_us=9100 /dev/hidraw3 report=0601560000000000\n").unwrap();
    let output = s.ok(&format!("check --replay {}", trace.display()));
    assert_eq!(output.matches("FILTERED").count(), 1);
    assert_eq!(output.matches("ACCEPTED").count(), 2);
    assert!(s.ok("--log").is_empty());
}

#[test]
fn device_profile_cli_persists_associations_and_scoped_bindings() {
    use afsun::{config::Config, devices::SavedDevice};
    let dir = std::env::temp_dir().join(format!("afsun-profile-cli-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut service = TestService { dir, child: None };
    service.ok("init");
    let file = service.dir.join("config.toml");
    let mut cfg = Config::load(&file).unwrap();
    let mut profile = cfg.profiles[0].clone();
    profile.name = "Firefox".into();
    cfg.profiles.push(profile);
    let id = "0005-28bd-0202-b66393a63323a66333a66353a64333a6332";
    cfg.devices = Some(vec![SavedDevice {
        id: id.into(),
        identity_policy: afsun::devices::IdentityPolicy::Bluetooth,
        driver: "bluetooth-28bd-0202".into(),
        remote_mode: Default::default(),
        name: "Fixture remote".into(),
        enabled: false,
        profile: "personal".into(),
        profile_order: vec!["personal".into()],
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
    cfg.save(&file).unwrap();
    service.ok(&format!("devices profiles {id} add Firefox"));
    service.ok(&format!("devices profile-bind {id} Firefox K1 Ctrl+L"));
    service.ok(&format!("devices profile-disable-binding {id} Firefox K2"));
    service.ok(&format!("devices profile-unbind {id} Firefox K1"));
    service.ok(&format!("devices profile-setting {id} Firefox dial scroll"));
    service.ok(&format!(
        "devices profile-setting {id} Firefox reversal-ms 200"
    ));
    service.ok(&format!(
        "devices profile-cycle {id} Firefox K3 replace KEY_A KEY_B"
    ));
    service.ok(&format!(
        "devices profile-cycle-repeat {id} Firefox K3 cycle 400 150"
    ));
    assert!(
        service
            .ok(&format!("devices profile-cycle {id} Firefox K3 list"))
            .contains("KEY_A")
    );
    let loaded = Config::load(&file).unwrap();
    let saved = loaded
        .devices
        .as_ref()
        .unwrap()
        .iter()
        .find(|device| device.id == id)
        .unwrap();
    assert_eq!(saved.profile_order, ["personal", "Firefox"]);
    assert!(
        !saved.profile_overrides["Firefox"]
            .bindings
            .contains_key("K1")
    );
    assert_eq!(
        saved.profile_overrides["Firefox"].bindings["K2"],
        "disabled"
    );
    assert_eq!(
        saved.profile_overrides["Firefox"].dial.as_deref(),
        Some("scroll")
    );
    assert_eq!(saved.profile_overrides["Firefox"].reversal_ms, Some(200));
    assert_eq!(
        saved.profile_overrides["Firefox"].cycles["K3"],
        ["KEY_A", "KEY_B"]
    );
    assert_eq!(
        saved.profile_overrides["Firefox"].cycle_repeat["K3"].repeat_interval_ms,
        150
    );
    service.ok(&format!("devices profile-cycle {id} Firefox K3 inherit"));
    service.ok(&format!(
        "devices profile-cycle-repeat {id} Firefox K3 inherit"
    ));
    service.ok(&format!(
        "devices profile-setting {id} Firefox dial inherit"
    ));
    service.ok(&format!(
        "devices profile-setting {id} Firefox reversal-ms inherit"
    ));
    let restored = Config::load(&file).unwrap();
    let scoped = &restored.devices.as_ref().unwrap()[0].profile_overrides["Firefox"];
    assert!(!scoped.cycles.contains_key("K3"));
    assert!(!scoped.cycle_repeat.contains_key("K3"));
    assert_eq!(scoped.dial, None);
    assert_eq!(scoped.reversal_ms, None);
    service.child = Some(service.command("daemon --simulate").spawn().unwrap());
    for _ in 0..100 {
        if service.dir.join("afsun/control.sock").exists() {
            break;
        }
        sleep(Duration::from_millis(10));
    }
    service.ok("profile duplicate Firefox WorkCopy");
    let duplicated = Config::load(&file).unwrap();
    assert!(
        duplicated
            .profiles
            .iter()
            .any(|profile| profile.name == "WorkCopy")
    );
    assert!(
        !duplicated.devices.as_ref().unwrap()[0]
            .profile_order
            .contains(&"WorkCopy".into())
    );
    assert!(
        !service.call("profile delete Firefox").status.success(),
        "a profile referenced by a saved device cannot be deleted"
    );
}

#[test]
fn managed_ipc_retains_disconnected_entries_and_rejects_bad_reload_across_restarts() {
    use afsun::{config::Config, devices::SavedDevice};
    let dir = std::env::temp_dir().join(format!("afsun-managed-test-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut service = TestService { dir, child: None };
    service.ok("init");
    let file = service.dir.join("config.toml");
    let mut cfg = Config::load(&file).unwrap();
    assert!(cfg.devices.as_ref().unwrap().is_empty());
    let id = "0003-28bd-0202-s74657374";
    cfg.devices = Some(vec![SavedDevice {
        identity_policy: Default::default(),
        id: id.into(),
        driver: "usb-28bd-0202".into(),
        remote_mode: Default::default(),
        name: "Fixture".into(),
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
        reversal_ms: Some(19),
    }]);
    let location_id = "0003-28bd-0202-p7573622d31";
    let entries = cfg.devices.as_mut().unwrap();
    let mut location = entries[0].clone();
    location.identity_policy = afsun::devices::IdentityPolicy::Location;
    location.id = location_id.into();
    entries.push(location);
    cfg.save(&file).unwrap();
    for round in 0..2 {
        service.child = Some(service.command("daemon --simulate").spawn().unwrap());
        for _ in 0..100 {
            if service.dir.join("afsun/control.sock").exists() {
                break;
            }
            sleep(Duration::from_millis(10));
        }
        let status = service.ok("status");
        assert!(status.contains("Service: Running"));
        assert!(status.contains("Devices: 2 enrolled · 0 active"));
        let shown = Config::parse(&service.ok("show")).unwrap();
        let entry = &shown.devices.as_ref().unwrap()[0];
        let location = &shown.devices.as_ref().unwrap()[1];
        assert_eq!(location.id, location_id);
        assert!(location.enabled);
        assert_eq!(
            location.identity_policy,
            afsun::devices::IdentityPolicy::Location
        );
        assert_eq!(entry.enabled, round == 0);
        assert_eq!(entry.reversal_ms, Some(if round == 0 { 19 } else { 200 }));
        if round == 1 {
            assert_eq!(entry.profile, "work");
            assert_eq!(entry.group.as_deref(), Some("navigation"));
            assert_eq!(entry.dial.as_deref(), Some("scroll"));
            assert_eq!(entry.bindings.get("K1").map(String::as_str), Some("KEY_B"));
        }
        if round == 0 {
            service.ok(&format!("devices disable {id}"));
            service.ok("profile create work");
            let frozen = Config::load(&file).unwrap();
            assert_eq!(
                frozen.devices.as_ref().unwrap()[0].profile_order,
                ["personal"]
            );
            service.ok(&format!("devices profiles {id} add work"));
            service.ok(&format!("devices profile {id} work"));
            service.ok(&format!("devices group {id} navigation"));
            service.ok(&format!("devices dial {id} scroll"));
            service.ok(&format!("devices reversal-ms {id} 200"));
            service.ok(&format!("devices bind {id} K1 KEY_B"));
            let valid = service.ok("show");
            assert!(service.ok("press K5").contains("KEY_LEFTCTRL, true"));
            fs::write(&file, valid.replace("usb-28bd-0202", "unknown-driver")).unwrap();
            assert!(!service.call("reload").status.success());
            assert_eq!(service.ok("show"), valid);
            assert!(service.ok("release K5").contains("KEY_LEFTCTRL, false"));
            fs::write(&file, afsun::config::DEFAULT).unwrap();
            assert!(!service.call("reload").status.success());
            assert_eq!(service.ok("show"), valid);
            fs::write(&file, valid).unwrap();
        } else {
            service.ok(&format!("devices disable-binding {id} K1"));
            assert_eq!(
                Config::load(&file).unwrap().devices.unwrap()[0]
                    .bindings
                    .get("K1")
                    .map(String::as_str),
                Some("disabled")
            );
            service.ok(&format!("devices unbind {id} K1"));
            assert!(
                Config::load(&file).unwrap().devices.unwrap()[0]
                    .bindings
                    .is_empty()
            );
            service.ok(&format!("devices forget {id}"));
            service.ok(&format!("devices forget {location_id}"));
            assert!(
                Config::parse(&service.ok("show"))
                    .unwrap()
                    .devices
                    .unwrap()
                    .is_empty()
            );
        }
        service.ok("stop");
        assert!(service.child.take().unwrap().wait().unwrap().success());
    }
    assert!(Config::load(&file).unwrap().devices.unwrap().is_empty());
}

#[test]
fn stop_waits_for_cleanup_and_allows_immediate_daemon_restart() {
    let dir = std::env::temp_dir().join(format!("afsun-stop-race-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut service = TestService { dir, child: None };
    service.ok("init");
    let config_before_stop = fs::read(service.dir.join("config.toml")).unwrap();
    service.child = Some(service.command("daemon --simulate").spawn().unwrap());
    for _ in 0..100 {
        if service.dir.join("afsun/control.sock").exists() {
            break;
        }
        sleep(Duration::from_millis(10));
    }
    let stopped = service.call("stop");
    assert!(stopped.status.success());
    assert_eq!(String::from_utf8(stopped.stdout).unwrap(), "stopped\n");
    assert_eq!(
        String::from_utf8(stopped.stderr).unwrap(),
        "Stopping Afsun; waiting for device sessions and synthetic input cleanup.\n"
    );
    assert!(service.child.as_mut().unwrap().wait().unwrap().success());
    assert!(!service.dir.join("afsun/control.sock").exists());
    assert_eq!(
        fs::read(service.dir.join("config.toml")).unwrap(),
        config_before_stop
    );

    service.child = Some(service.command("daemon --simulate").spawn().unwrap());
    for _ in 0..100 {
        if service.dir.join("afsun/control.sock").exists()
            && service.ok("status").contains("Service: Running")
        {
            break;
        }
        sleep(Duration::from_millis(10));
    }
    assert!(service.dir.join("afsun/control.sock").exists());
    assert!(service.ok("status").contains("Service: Running"));
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        fs::metadata(service.dir.join("afsun/control.lock"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(service.ok("stop").trim(), "stopped");
    assert!(service.child.as_mut().unwrap().wait().unwrap().success());
    assert!(!service.dir.join("afsun/control.sock").exists());
}

#[test]
fn start_waits_for_shutdown_lock_release_instead_of_racing_old_sessions() {
    use std::{fs::OpenOptions, os::fd::AsRawFd, thread};

    let dir = std::env::temp_dir().join(format!("afsun-start-race-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let service = TestService { dir, child: None };
    service.ok("init");
    fs::create_dir_all(service.dir.join("afsun")).unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(service.dir.join("afsun"), fs::Permissions::from_mode(0o700)).unwrap();
    let lock_path = service.dir.join("afsun/control.lock");
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)
        .unwrap();
    // Hold the same advisory lock used while an old daemon is finishing
    // cleanup. Startup should wait instead of spawning a competing session.
    assert_eq!(
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    let release = thread::spawn(move || {
        thread::sleep(Duration::from_millis(150));
        assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_UN) }, 0);
    });
    let started = service.call("start --simulate");
    release.join().unwrap();
    assert!(
        started.status.success(),
        "{}",
        String::from_utf8_lossy(&started.stderr)
    );
    assert!(service.ok("status").contains("Service: Running"));
    assert_eq!(service.ok("stop").trim(), "stopped");
}

#[test]
fn daemon_signal_shutdown_releases_socket_and_lock_for_restart() {
    let dir = std::env::temp_dir().join(format!("afsun-signal-stop-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut service = TestService { dir, child: None };
    service.ok("init");
    service.child = Some(service.command("daemon --simulate").spawn().unwrap());
    for _ in 0..100 {
        if service.dir.join("afsun/control.sock").exists()
            && service.ok("status").contains("Service: Running")
        {
            break;
        }
        sleep(Duration::from_millis(10));
    }
    assert!(service.dir.join("afsun/control.sock").exists());
    let daemon_pid = service.child.as_ref().unwrap().id() as libc::pid_t;
    assert_eq!(unsafe { libc::kill(daemon_pid, libc::SIGINT) }, 0);
    assert!(service.child.as_mut().unwrap().wait().unwrap().success());
    assert!(!service.dir.join("afsun/control.sock").exists());
    let restarted = service.call("start --simulate");
    assert!(
        restarted.status.success(),
        "{}",
        String::from_utf8_lossy(&restarted.stderr)
    );
    assert_eq!(service.ok("stop").trim(), "stopped");
}

#[test]
fn interrupting_stop_wait_reports_uncertain_ack_and_daemon_can_finish_cleanup() {
    let dir = std::env::temp_dir().join(format!("afsun-stop-interrupt-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut service = TestService { dir, child: None };
    service.ok("init");
    service.child = Some(service.command("daemon --simulate").spawn().unwrap());
    for _ in 0..100 {
        if service.dir.join("afsun/control.sock").exists()
            && service.ok("status").contains("Service: Running")
        {
            break;
        }
        sleep(Duration::from_millis(10));
    }
    assert!(service.dir.join("afsun/control.sock").exists());
    let daemon_pid = service.child.as_ref().unwrap().id() as libc::pid_t;
    assert_eq!(unsafe { libc::kill(daemon_pid, libc::SIGSTOP) }, 0);
    for _ in 0..100 {
        let state = fs::read_to_string(format!("/proc/{daemon_pid}/stat"))
            .ok()
            .and_then(|stat| {
                stat.rsplit_once(')')
                    .map(|(_, rest)| rest.trim_start().chars().next())
            });
        if state == Some(Some('T')) {
            break;
        }
        sleep(Duration::from_millis(5));
    }
    assert!(service.dir.join("afsun/control.sock").exists());
    let stop_client = service
        .command("stop")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let stop_pid = stop_client.id();
    let mut connected = false;
    for _ in 0..100 {
        if fs::read_dir(format!("/proc/{stop_pid}/fd"))
            .ok()
            .into_iter()
            .flatten()
            .filter_map(std::result::Result::ok)
            .filter_map(|entry| fs::read_link(entry.path()).ok())
            .any(|target| target.to_string_lossy().starts_with("socket:["))
        {
            connected = true;
            break;
        }
        sleep(Duration::from_millis(5));
    }
    assert!(connected, "stop client did not connect before interruption");
    assert_eq!(
        unsafe { libc::kill(stop_client.id() as libc::pid_t, libc::SIGINT) },
        0
    );
    let output = stop_client.wait_with_output().unwrap();
    assert!(!output.status.success());
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(
        diagnostic.contains("interrupted") || diagnostic.contains("timed out"),
        "{diagnostic}"
    );

    assert_eq!(unsafe { libc::kill(daemon_pid, libc::SIGCONT) }, 0);
    assert!(service.child.as_mut().unwrap().wait().unwrap().success());
    assert!(!service.dir.join("afsun/control.sock").exists());
    let restarted = service.call("start --simulate");
    assert!(
        restarted.status.success(),
        "{}",
        String::from_utf8_lossy(&restarted.stderr)
    );
    assert_eq!(service.ok("stop").trim(), "stopped");
}
