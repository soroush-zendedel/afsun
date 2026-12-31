use super::*;
#[path = "native_text.rs"]
mod native_text;
use fixtures::{Tree, bluetooth_remote, keyboard as usb};
use std::{
    cell::RefCell,
    io::{BufRead, BufReader},
    rc::Rc,
};

#[derive(Default)]
struct Trace {
    created: usize,
    destroyed: usize,
    events: Vec<Event>,
}
struct Mock(Rc<RefCell<Trace>>);
impl Drop for Mock {
    fn drop(&mut self) {
        self.0.borrow_mut().destroyed += 1;
    }
}
impl Mock {
    fn send(&self, events: &[Event]) -> io::Result<()> {
        self.0.borrow_mut().events.extend_from_slice(events);
        Ok(())
    }
}

struct Harness {
    server: Server,
    trace: Rc<RefCell<Trace>>,
    cfg: Config,
    id: String,
    socket: BufReader<UnixStream>,
    tree: Tree,
}

impl Harness {
    fn new(bt: bool) -> Self {
        let tree = Tree::new();
        if bt {
            bluetooth_remote(&tree, "hid", "event1", "01:23:45:67:89:ab");
        } else {
            usb(&tree, "usb", "event1", "first");
        }
        let id = devices::id(&tree.scan().devices[0]).unwrap();
        let path = tree.0.join("config.toml");
        let initial = Config::initial().unwrap();
        initial.create(&path).unwrap();
        devices::command_at(&initial, &["external-enable", &id], &path, &tree.0).unwrap();
        let cfg = Config::load(&path).unwrap();
        assert!(!cfg.devices.as_ref().unwrap()[0].enabled);
        let trace = Rc::new(RefCell::new(Trace::default()));
        let log = trace.clone();
        let mut server = Server {
            root: tree.0.clone(),
            endpoint: Some(Endpoint::bind(tree.0.join("external.sock")).unwrap()),
            monitor: |_, tx| {
                while tx.try_send(Instant::now()).is_ok() {
                    thread::sleep(Duration::from_millis(100));
                }
            },
            create: Box::new(move || {
                let mock = Mock(log.clone());
                log.borrow_mut().created += 1;
                Ok(Box::new(move |events| mock.send(events)))
            }),
            ..Default::default()
        };
        let socket = Self::connect(&tree);
        Self::pump(&mut server, &cfg);
        Self {
            server,
            trace,
            cfg,
            id,
            socket,
            tree,
        }
    }

    fn connect(tree: &Tree) -> BufReader<UnixStream> {
        let stream = UnixStream::connect(tree.0.join("external.sock")).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        BufReader::new(stream)
    }

    fn pump(server: &mut Server, cfg: &Config) {
        let mut fds = server.polls();
        // SAFETY: the polled descriptors are live throughout the call.
        assert!(unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, 1000) } > 0);
        server.service(cfg, &fds);
    }

    fn read(&mut self) -> Value {
        let mut line = String::new();
        self.socket.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }
    fn request(&mut self, data: Value) -> Value {
        self.socket
            .get_mut()
            .write_all(format!("{data}\n").as_bytes())
            .unwrap();
        Self::pump(&mut self.server, &self.cfg);
        self.read()
    }
    fn open(&mut self) -> String {
        let response =
            self.request(json!({"v":1,"op":"open","capability":"keyboard","device":self.id}));
        response["pending"].as_str().unwrap().into()
    }
    fn authorize(&mut self) -> String {
        let code = self.open();
        if let Some(link) = self
            .server
            .client
            .as_mut()
            .unwrap()
            .binding
            .as_mut()
            .unwrap()
            .link
            .as_mut()
        {
            link.confirmed = Some(link.updates.recv_timeout(Duration::from_secs(1)).unwrap());
        }
        self.server.approve(&self.cfg, &self.id, &code).unwrap();
        let reply = self.read();
        assert_eq!(reply["capabilities"], json!(["keyboard"]));
        reply["session"].as_str().unwrap().into()
    }
    fn hold(&mut self) -> String {
        let session = self.authorize();
        for key in ["Ctrl", "A"] {
            assert_eq!(
                self.request(json!({"v":1,"op":"press","session":session,"key":key}))["ok"],
                true
            );
        }
        session
    }
    fn cleaned(&self) {
        let log = self.trace.borrow();
        assert_eq!((log.created, log.destroyed), (1, 1));
        assert_eq!(
            log.events,
            [
                Event::Key(KeyCode::KEY_LEFTCTRL, true),
                Event::Key(KeyCode::KEY_A, true),
                Event::Key(KeyCode::KEY_A, false),
                Event::Key(KeyCode::KEY_LEFTCTRL, false)
            ]
        );
    }
}

#[test]
fn legacy_config_has_no_endpoint_and_unknown_authorizers_are_rejected() {
    for mut cfg in [
        Config::parse(afsun::config::DEFAULT).unwrap(),
        Config::initial().unwrap(),
    ] {
        assert!(cfg.external_keyboard.is_empty());
        assert!(!toml::to_string(&cfg).unwrap().contains("external_keyboard"));
        let mut server = Server::default();
        server.configure(&cfg, true);
        assert!(server.endpoint.is_none());
        cfg.external_keyboard.insert("event4".into());
        assert!(cfg.validate().is_err());
    }
}

#[test]
fn location_requires_explicit_consent_and_forget_clears_policy() {
    let tree = Tree::new();
    usb(&tree, "port", "event2", "");
    let id = devices::id(&tree.scan().devices[0]).unwrap();
    let path = tree.0.join("settings");
    let cfg = Config::initial().unwrap();
    cfg.create(&path).unwrap();
    assert!(devices::command_at(&cfg, &["external-enable", &id], &path, &tree.0).is_err());
    devices::command_at(
        &cfg,
        &["external-enable", &id, "--allow-location-identity"],
        &path,
        &tree.0,
    )
    .unwrap();
    let cfg = Config::load(&path).unwrap();
    let both = devices::command_at(
        &cfg,
        &["enable", &id, "--allow-location-identity"],
        &path,
        &tree.0,
    )
    .unwrap()
    .1
    .unwrap();
    assert!(both.external_keyboard.contains(&id) && both.devices.as_ref().unwrap()[0].enabled);
    let forgotten = devices::edit(&both, &tree.scan(), "forget", &id).unwrap();
    assert!(forgotten.external_keyboard.is_empty());
}

#[test]
fn approval_is_device_and_connection_specific_and_cannot_be_self_granted() {
    let mut h = Harness::new(false);
    let code = h.open();
    assert!(h.server.approve(&h.cfg, &h.id, "wrong").is_err());
    assert!(h.server.approve(&h.cfg, "other", &code).is_err());
    assert_eq!(
        h.request(json!({"v":1,"op":"tap","session":code,"key":"A"}))["error"],
        "unauthorized"
    );
    assert!(h.server.approve(&h.cfg, &h.id, &code).is_err());
    assert_eq!(h.trace.borrow().created, 0);
}

#[test]
fn rejects_administration_physical_reading_and_ungranted_capabilities() {
    for op in ["stop", "approve", "bash", "read", "pointer", "reload"] {
        let mut h = Harness::new(false);
        assert_eq!(
            h.request(json!({"v":1,"op":op}))["error"],
            "invalid_request"
        );
    }
    let mut h = Harness::new(false);
    assert_eq!(
        h.request(json!({"v":1,"op":"open","device":h.id,"capability":"pointer"}))["error"],
        "capability_denied"
    );
}

#[test]
fn shortcuts_and_releases_are_confined_to_the_granted_keyboard() {
    let mut h = Harness::new(false);
    let session = h.authorize();
    let mut ordinary = devices::runtime::Owners::default();
    let ctrl = Event::Key(KeyCode::KEY_LEFTCTRL, true);
    assert_eq!(
        ordinary.merge("mouse", vec![ctrl.clone()]),
        vec![ctrl.clone()]
    );
    assert_eq!(
        h.request(json!({"v":1,"op":"capabilities","session":session}))["capabilities"],
        json!(["keyboard"])
    );
    for op in ["press", "release", "tap"] {
        assert_eq!(
            h.request(json!({"v":1,"op":op,"session":session,"key":"A"}))["ok"],
            true
        );
    }
    assert_eq!(
        h.request(json!({"v":1,"op":"shortcut","session":session,"keys":"A+Ctrl"}))["ok"],
        true
    );
    assert_eq!(
        h.trace.borrow().events[4..],
        [
            ctrl,
            Event::Key(KeyCode::KEY_A, true),
            Event::Key(KeyCode::KEY_A, false),
            Event::Key(KeyCode::KEY_LEFTCTRL, false)
        ]
    );
    assert_eq!(
        h.request(json!({"v":1,"op":"press","session":session,"key":"Ctrl"}))["ok"],
        true
    );
    assert_eq!(
        h.request(json!({"v":1,"op":"release_all","session":session}))["ok"],
        true
    );
    assert_eq!(h.request(json!({"v":1,"op":"close"}))["closed"], true);
    let up = Event::Key(KeyCode::KEY_LEFTCTRL, false);
    assert_eq!(ordinary.merge("mouse", vec![up.clone()]), vec![up]);
    assert_eq!(h.trace.borrow().destroyed, 1);
}

#[test]
fn invalid_shortcuts_never_reach_output() {
    for keys in [
        "Mouse.LeftClick+A",
        "Ctrl+Ctrl",
        "bash:name",
        "macro:A,B",
        "A",
        "A+B+C+D+E+F+G+H+I",
    ] {
        let mut h = Harness::new(false);
        let session = h.authorize();
        assert_eq!(
            h.request(json!({"v":1,"op":"shortcut","session":session,"keys":keys}))["error"],
            "invalid_key"
        );
        assert!(h.trace.borrow().events.is_empty());
    }
}

#[test]
fn usb_and_bluetooth_disconnect_preempt_ready_input_and_release_held_keys() {
    for bt in [false, true] {
        let mut h = Harness::new(bt);
        let session = h.hold();
        fs::remove_dir_all(h.tree.0.join("class/input/event1")).unwrap();
        assert_eq!(
            h.request(json!({"v":1,"op":"tap","session":session,"key":"B"}))["error"],
            REVOKED
        );
        h.cleaned();
    }
}

#[test]
fn rapid_reconnect_retires_old_connection_and_requires_another_approval() {
    for bt in [false, true] {
        let mut h = Harness::new(bt);
        let old = h.hold();
        fs::remove_dir_all(h.tree.0.join("class/input/event1")).unwrap();
        if bt {
            fs::remove_dir_all(h.tree.0.join("hid")).unwrap();
            bluetooth_remote(&h.tree, "hid", "event7", "01:23:45:67:89:ab");
        } else {
            usb(&h.tree, "usb", "event7", "first");
        }
        h.server.check(&h.cfg, Some(&h.tree.scan()));
        assert_eq!(h.read()["error"], REVOKED);
        h.cleaned();
        if let Some(worker) = h.server.observer.take() {
            worker.join().unwrap();
        }
        h.socket = Harness::connect(&h.tree);
        Harness::pump(&mut h.server, &h.cfg);
        assert_ne!(h.authorize(), old);
        assert_eq!(
            h.request(json!({"v":1,"op":"tap","session":old,"key":"B"}))["error"],
            "stale_session"
        );
        assert_eq!(h.trace.borrow().events.len(), 4);
    }
}

#[test]
fn ambiguity_and_loss_of_verification_revoke_only_the_bound_session() {
    for change in ["duplicate", "driver", "identity", "scan"] {
        let mut h = Harness::new(false);
        h.hold();
        usb(&h.tree, "other", "event3", "second");
        h.server.check(&h.cfg, Some(&h.tree.scan()));
        h.server.lost("other");
        assert_eq!(h.trace.borrow().destroyed, 0);
        match change {
            "duplicate" => {
                usb(&h.tree, "third", "event4", "first");
            }
            "driver" => {
                fs::remove_file(h.tree.0.join("usb/usb-interface/bInterfaceProtocol")).unwrap()
            }
            "identity" => fs::write(h.tree.0.join("usb/serial"), "changed").unwrap(),
            _ => fs::remove_dir_all(h.tree.0.join("class")).unwrap(),
        }
        h.server
            .check(&h.cfg, inventory::scan_sysfs(&h.tree.0).ok().as_ref());
        h.cleaned();
    }
}

#[test]
fn cancellation_client_exit_policy_removal_and_shutdown_destroy_keyboard() {
    for cause in ["cancel", "exit", "policy", "shutdown", "control"] {
        let mut h = Harness::new(false);
        let session = h.hold();
        match cause {
            "cancel" => assert_eq!(h.request(json!({"v":1,"op":"cancel"}))["closed"], true),
            "exit" => {
                h.socket
                    .get_mut()
                    .shutdown(std::net::Shutdown::Both)
                    .unwrap();
                Harness::pump(&mut h.server, &h.cfg);
            }
            "policy" => {
                h.cfg.external_keyboard.clear();
                h.server.configure(&h.cfg, true);
            }
            "shutdown" => h.server.shutdown(),
            _ => {
                h.socket
                    .get_mut()
                    .write_all(
                        format!(
                            "{}\n",
                            json!({"v":1,"op":"tap","session":session,"key":"B"})
                        )
                        .as_bytes(),
                    )
                    .unwrap();
                h.server.revoke(&h.id).unwrap();
            }
        }
        h.cleaned();
    }
}

#[test]
fn malformed_oversized_pipelined_and_unknown_messages_fail_closed() {
    for (bytes, expected) in [
        ("!\n", "invalid_request"),
        ("{}\n{}\n", "queue_full"),
        ("{\"v\":2,\"op\":\"close\"}\n", "unsupported_version"),
        (
            "{\"v\":1,\"op\":\"cancel\",\"extra\":1}\n",
            "invalid_request",
        ),
        (&"x".repeat(MAX_LINE + 1), "message_too_large"),
    ] {
        let mut h = Harness::new(false);
        h.socket.get_mut().write_all(bytes.as_bytes()).unwrap();
        Harness::pump(&mut h.server, &h.cfg);
        assert_eq!(h.read()["error"], expected);
    }
}

#[test]
fn rate_limit_releases_keys_and_never_queues_work() {
    let mut h = Harness::new(false);
    let session = h.hold();
    h.server.window = Instant::now();
    h.server.remaining = 0;
    assert_eq!(
        h.request(json!({"v":1,"op":"tap","key":"B","session":session}))["error"],
        "rate_limit"
    );
    h.cleaned();
}

#[test]
fn failed_creation_and_expired_approval_leave_no_session() {
    for expired in [true, false] {
        let mut h = Harness::new(false);
        let code = h.open();
        if expired {
            h.server.client.as_mut().unwrap().since -= WAIT;
        }
        h.server.create = Box::new(|| Err("no uinput".into()));
        assert!(h.server.approve(&h.cfg, &h.id, &code).is_err());
        assert_eq!(
            h.read()["error"],
            if expired {
                "approval_timeout"
            } else {
                UNAVAILABLE
            }
        );
        assert!(h.server.client.is_none());
    }
}

#[test]
fn bluez_loss_revokes_even_while_hid_still_exists() {
    let mut h = Harness::new(true);
    h.hold();
    let (tx, updates) = mpsc::sync_channel(1);
    h.server
        .client
        .as_mut()
        .unwrap()
        .binding
        .as_mut()
        .unwrap()
        .link
        .as_mut()
        .unwrap()
        .updates = updates;
    drop(tx);
    h.server.expire();
    h.cleaned();
    assert_eq!(h.read()["error"], REVOKED);
}

#[test]
fn bounded_socket_round_trips_with_inventory_revalidation() {
    let mut h = Harness::new(false);
    let session = h.authorize();
    let mut times = Vec::new();
    for _ in 0..30 {
        let start = Instant::now();
        assert_eq!(
            h.request(json!({"v":1,"op":"tap","session":session,"key":"A"}))["ok"],
            true
        );
        times.push(start.elapsed());
    }
    times.sort();
    println!(
        "mock USB socket tap (30 samples) median {:?}, p95 {:?}",
        times[15], times[28]
    );
    h.server.revoke(&h.id).unwrap();
    assert_eq!(h.trace.borrow().events.len(), 60);
    assert_eq!(h.trace.borrow().destroyed, 1);
    let state = h.server.status(&h.cfg, None);
    assert!(state[0].last_cleanup.is_some());
    assert_eq!(state[0].virtual_keyboard, "absent");
}

#[test]
fn pending_approval_cannot_be_replayed_on_a_new_connection() {
    let mut h = Harness::new(false);
    let old = h.open();
    h.server.revoke(&h.id).unwrap();
    h.socket = Harness::connect(&h.tree);
    Harness::pump(&mut h.server, &h.cfg);
    let fresh = h.open();
    assert_ne!(old, fresh);
    assert!(h.server.approve(&h.cfg, &h.id, &old).is_err());
    assert_eq!(h.trace.borrow().created, 0);
    h.server.approve(&h.cfg, &h.id, &fresh).unwrap();
    assert_eq!(h.read()["ok"], true);
}
