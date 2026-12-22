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
            .env("AFSUN_CONFIG", self.dir.join("config.toml"))
            .env("XDG_RUNTIME_DIR", &self.dir);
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
            .contains("KEY_Z, true")
    );
    assert!(
        s.ok("report 06 00 00 00 00 00 00 00")
            .contains("KEY_LEFTCTRL, false")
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
