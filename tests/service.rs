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
    assert!(s.ok("status").contains("simulation"));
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
    assert!(s.ok("status").contains("profile=second"));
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
