#[path = "support/inventory.rs"]
mod fixtures;
use afsun::hardware::inventory::{Control, Evidence, Identification, Input, Inventory, scan_sysfs};
use fixtures::{Tree, bluetooth_remote, descriptor, keyboard};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

#[test]
fn enumerates_only_event_nodes_and_decodes_multiword_capabilities() {
    let tree = Tree::new();
    let dir = tree.add("a", "event1", "one", "");
    let keys = format!(
        "10000 {}40000000",
        "0 ".repeat(272 / usize::BITS as usize - 1)
    );
    fs::write(dir.join("capabilities/key"), keys).unwrap();
    for other in ["event", "eventX", "mouse0", "input1"] {
        tree.add("b", other, "", "");
    }
    let scan = tree.scan();
    assert!(scan.issues.is_empty());
    assert_eq!(scan.devices.len(), 1);
    let interface = &scan.devices[0].interfaces[0];
    assert_eq!(interface.name.as_deref(), Some("Test input"));
    let caps = &interface.capabilities;
    assert_eq!(
        caps.keys_and_buttons,
        Some([Control::Button(272), Control::Key(30)].into())
    );
    assert_eq!(
        caps.wheels(),
        Some([Control::Wheel, Control::HorizontalWheel, Control::Dial].into())
    );
    assert_eq!(caps.absolute_axes, Some([].into()));
    assert_eq!(caps.event_types, Some([0, 1, 2].into()));
}

#[test]
fn serial_distinguishes_instances_and_survives_node_and_port_changes() {
    let tree = Tree::new();
    let dir = tree.add("a", "event9", "one", "port1");
    tree.add("b", "event2", "two", "port2");
    let before = tree.scan();
    let first = &before.devices[0].identification;
    assert_ne!(first, &before.devices[1].identification);
    fs::rename(
        tree.0.join("class/input/event9"),
        tree.0.join("class/input/event42"),
    )
    .unwrap();
    fs::write(dir.join("phys"), "port3").unwrap();
    let after = tree.scan();
    assert_eq!(first, &after.devices[0].identification);
    assert!(after.devices[0].interfaces[0].node.ends_with("event42"));
}

#[test]
fn same_model_on_two_ports_has_distinct_location_candidates() {
    let tree = Tree::new();
    tree.add("a", "event0", "", "usb-1/input0");
    tree.add("b", "event1", "", "usb-2/input0");
    let scan = tree.scan();
    for (device, port) in scan.devices.iter().zip(["usb-1", "usb-2"]) {
        let Identification::Candidate(id) = &device.identification else {
            panic!()
        };
        assert_eq!(id.evidence, Evidence::Location(port.into()));
    }
    assert_eq!(scan.devices.len(), 2);
}

#[test]
fn duplicate_or_missing_identifiers_never_pick_a_winner() {
    let tree = Tree::new();
    for (i, (serial, path)) in [
        ("same", "a"),
        ("same", "b"),
        ("same", "c"),
        ("", ""),
        ("", "d"),
        ("", "d"),
    ]
    .into_iter()
    .enumerate()
    {
        tree.add(&i.to_string(), &format!("event{i}"), serial, path);
    }
    let scan = tree.scan();
    assert_eq!(scan.devices.len(), 6);
    assert!(
        scan.devices
            .iter()
            .all(|d| d.identification == Identification::Ambiguous)
    );
}

#[test]
fn usb_composite_retains_each_interface_and_parent_serial() {
    let tree = Tree::new();
    tree.add("usb/a", "event1", "", "usb-1/input1");
    let dir = tree.add("usb/b", "event2", "", "usb-1/input0");
    fs::write(dir.join("capabilities/rel"), "0").unwrap();
    for (name, value) in [
        ("uevent", "DEVTYPE=usb_device\n"),
        ("serial", "unit"),
        ("idVendor", "28bd"),
        ("idProduct", "0202"),
    ] {
        fs::write(tree.0.join("usb").join(name), value).unwrap();
    }
    let scan = tree.scan();
    assert_eq!(scan.devices.len(), 1);
    let device = &scan.devices[0];
    assert_eq!(device.interfaces.len(), 2);
    assert_eq!(device.identity.serial.as_deref(), Some("unit"));
    assert_eq!(device.identity.physical_path.as_deref(), Some("usb-1"));
    assert_ne!(
        device.interfaces[0].capabilities.wheels(),
        device.interfaces[1].capabilities.wheels()
    );
}

#[test]
fn bluetooth_hid_siblings_do_not_merge_at_usb_adapter() {
    let tree = Tree::new();
    for (id, event) in [("a", "event0"), ("a", "event1"), ("b", "event2")] {
        let dir = tree.add(&format!("usb/{id}"), event, id, "");
        fs::write(dir.join("id/bustype"), "0005").unwrap();
        fs::write(
            tree.0.join("usb").join(id).join("uevent"),
            "HID_ID=0005:000028BD:00000202",
        )
        .unwrap();
    }
    fs::write(tree.0.join("usb/uevent"), "DEVTYPE=usb_device").unwrap();
    let scan = tree.scan();
    assert_eq!(scan.devices.len(), 2);
    assert_eq!(scan.devices[0].interfaces.len(), 2);
}

#[test]
fn incomplete_and_malformed_attributes_do_not_hide_other_devices() {
    let tree = Tree::new();
    let dir = tree.add("a", "event0", "unit", "");
    tree.add("b", "event1", "good", "");
    fs::remove_file(dir.join("id/vendor")).unwrap();
    fs::write(dir.join("id/product"), "10000").unwrap();
    fs::write(dir.join("capabilities/rel"), "xyz 1").unwrap();
    fs::write(dir.join("name"), [255]).unwrap();
    let scan = tree.scan();
    assert_eq!(scan.devices.len(), 2);
    assert_eq!(scan.issues.len(), 4);
    assert_eq!(scan.devices[0].identification, Identification::Ambiguous);
    assert_eq!(scan.devices[0].interfaces[0].capabilities.wheels(), None);
    assert!(matches!(
        scan.devices[1].identification,
        Identification::Candidate(_)
    ));
}

#[test]
fn vanished_interface_is_skipped_and_unreadable_metadata_is_reported() {
    let tree = Tree::new();
    let dir = tree.add("a", "event0", "unit", "");
    fs::remove_dir_all(dir).unwrap();
    let dir = tree.add("b", "event1", "good", "");
    fs::set_permissions(dir.join("name"), fs::Permissions::from_mode(0o000)).unwrap();
    let scan = tree.scan();
    assert_eq!(scan.devices.len(), 1);
    assert!(
        scan.issues
            .iter()
            .any(|(_, kind)| *kind == io::ErrorKind::NotFound)
    );
    if fs::read(dir.join("name")).is_err() {
        assert!(
            scan.issues
                .iter()
                .any(|(_, kind)| *kind == io::ErrorKind::PermissionDenied)
        );
    }
    assert_eq!(
        scan_sysfs(&tree.0.join("missing")).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
}

#[test]
fn incomplete_usb_records_do_not_merge_devices_at_a_hub() {
    let tree = Tree::new();
    for (port, event) in [("a", "event0"), ("b", "event1")] {
        let interface = format!("hub/{port}/interface");
        tree.add(&interface, event, "", port);
        fs::write(
            tree.0.join(interface).join("uevent"),
            "DEVTYPE=usb_interface",
        )
        .unwrap();
    }
    fs::write(tree.0.join("hub/uevent"), "DEVTYPE=usb_device").unwrap();
    let scan = tree.scan();
    assert_eq!(scan.devices.len(), 2);
    assert!(
        scan.devices
            .iter()
            .all(|d| d.identification == Identification::Ambiguous)
    );
}

fn remote_fixture(tree: &Tree, hid: &str, event: &str, serial: &str) -> PathBuf {
    let dir = tree.add(hid, event, serial, "");
    let parent = tree.0.join(hid);
    fs::write(parent.join("uevent"), "HID_ID=0003:000028BD:00000202\n").unwrap();
    let bytes: Vec<_> = include_str!("../docs/hardware/descriptors/usb-0.hex")
        .split_whitespace()
        .map(|x| u8::from_str_radix(x, 16).unwrap())
        .collect();
    fs::write(parent.join("report_descriptor"), bytes).unwrap();
    let z = if usize::BITS == 64 {
        "100000000000"
    } else {
        "1000 0"
    };
    fs::write(dir.join("capabilities/key"), z).unwrap();
    dir
}

#[test]
fn remote_verifies_descriptor_and_key_after_event_renumbering() {
    use afsun::hardware::{RemoteDriver, inventory::Driver};
    let tree = Tree::new();
    let dir = remote_fixture(&tree, "hid", "event3", "unit");
    let before = tree.scan();
    let (device, _) = RemoteDriver::select(&before).unwrap().unwrap();
    assert!(RemoteDriver::supports(device));
    fs::rename(
        tree.0.join("class/input/event3"),
        tree.0.join("class/input/event77"),
    )
    .unwrap();
    let after = tree.scan();
    let (current, (node, hid)) = RemoteDriver::select(&after).unwrap().unwrap();
    assert_eq!(current.identification, device.identification);
    assert!(node.ends_with("event77"));
    assert_eq!(RemoteDriver::resolve(device, &after).unwrap().0.node, node);
    fs::write(dir.join("uniq"), "replacement").unwrap();
    assert!(RemoteDriver::resolve(device, &tree.scan()).is_err());
    fs::write(dir.join("capabilities/key"), "0").unwrap();
    assert!(RemoteDriver::select(&tree.scan()).unwrap().is_none());
    fs::write(hid.join("report_descriptor"), [0]).unwrap();
    assert!(!RemoteDriver::supports(current));
}

#[test]
fn remote_rejects_missing_identity_duplicate_interfaces_and_multiple_candidates() {
    use afsun::hardware::RemoteDriver;
    let tree = Tree::new();
    let dir = remote_fixture(&tree, "a", "event1", "");
    assert!(RemoteDriver::select(&tree.scan()).is_err());
    fs::write(dir.join("uniq"), "first").unwrap();
    remote_fixture(&tree, "b", "event2", "second");
    assert!(RemoteDriver::select(&tree.scan()).is_err());
    fs::write(tree.0.join("b/report_descriptor"), [0]).unwrap();
    remote_fixture(&tree, "a", "event3", "first");
    assert!(RemoteDriver::select(&tree.scan()).is_err());
}

use afsun::{
    config::{Config, DEFAULT},
    devices::{self, runtime::Fleet},
    engine::Event,
};
use evdev::KeyCode;

#[test]
fn shutdown_releases_enter_and_keypad_enter_before_slow_session_drop() {
    use std::{sync::Arc, thread, time::Duration};

    struct SlowDrop(Arc<AtomicUsize>);
    impl Drop for SlowDrop {
        fn drop(&mut self) {
            thread::sleep(Duration::from_millis(50));
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    let tree = Tree::new();
    managed_remote(&tree, "a", "event1", "hidraw5", "first");
    let snapshot = tree.scan();
    let id = devices::id(&snapshot.devices[0]).unwrap();
    let cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &id).unwrap();
    let dropped = Arc::new(AtomicUsize::new(0));
    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &snapshot, |_| Ok(SlowDrop(Arc::clone(&dropped))));

    for (code, key) in [(28, KeyCode::KEY_ENTER), (96, KeyCode::KEY_KPENTER)] {
        let (_, press) = fleet
            .active
            .get_mut(&id)
            .unwrap()
            .engine
            .keyboard(Input::Press(Control::Key(code)), 1)
            .unwrap();
        assert_eq!(fleet.owners.merge(&id, press), [Event::Key(key, true)]);
    }

    // Shutdown releases both controls and cancels engine state before any
    // hardware session destructor is allowed to block on worker teardown.
    assert_eq!(
        fleet.release_outputs(),
        [
            Event::Key(KeyCode::KEY_KPENTER, false),
            Event::Key(KeyCode::KEY_ENTER, false),
        ]
    );
    assert_eq!(dropped.load(Ordering::SeqCst), 0);
    assert_eq!(fleet.active.len(), 1);

    // A physical release delivered during teardown is now harmless, and no
    // stale repeat state can generate another key event.
    for code in [28, 96] {
        let (_, release) = fleet
            .active
            .get_mut(&id)
            .unwrap()
            .engine
            .keyboard(Input::Release(Control::Key(code)), 2)
            .unwrap();
        assert!(fleet.owners.merge(&id, release).is_empty());
    }
    assert!(fleet.advance_time(u64::MAX).unwrap().is_empty());
    assert!(fleet.stop().is_empty());
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
}

#[test]
fn shutdown_cancels_repeat_deadline_before_transport_cleanup() {
    let tree = Tree::new();
    managed_remote(&tree, "a", "event1", "hidraw5", "first");
    let snapshot = tree.scan();
    let id = devices::id(&snapshot.devices[0]).unwrap();
    let mut cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &id).unwrap();
    cfg.profiles[0].groups[0]
        .buttons
        .insert("KEY_A".into(), "KEY_B".into());
    cfg.profiles[0].groups[0].repeat.insert(
        "KEY_A".into(),
        afsun::config::RepeatPolicy::enabled(300, 100),
    );
    cfg.validate().unwrap();
    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &snapshot, |_| Ok("mock transport"));

    let (_, first) = fleet
        .active
        .get_mut(&id)
        .unwrap()
        .engine
        .keyboard(Input::Press(Control::Key(30)), 0)
        .unwrap();
    assert!(!fleet.owners.merge(&id, first).is_empty());
    assert!(fleet.next_repeat_us().is_some());
    let repeated = fleet.advance_time(300_000).unwrap();
    assert_eq!(
        repeated,
        [
            Event::Key(KeyCode::KEY_B, true),
            Event::Key(KeyCode::KEY_B, false)
        ]
    );
    assert!(!fleet.next_repeat_us().is_none());

    let releases = fleet.release_outputs();
    assert!(releases.is_empty(), "repeat taps must already be released");
    assert_eq!(fleet.active.len(), 1);
    assert_eq!(fleet.next_repeat_us(), None);
    let (_, native_repeat) = fleet
        .active
        .get_mut(&id)
        .unwrap()
        .engine
        .keyboard(Input::Repeat(Control::Key(30)), 400_000)
        .unwrap();
    assert!(native_repeat.is_empty());
    assert!(fleet.advance_time(u64::MAX).unwrap().is_empty());
    assert!(fleet.stop().is_empty());
}

fn managed_remote(tree: &Tree, hid: &str, event: &str, raw: &str, serial: &str) -> PathBuf {
    let dir = remote_fixture(tree, hid, event, serial);
    let parent = tree.0.join(hid);
    let link = tree.0.join("class/hidraw").join(raw);
    fs::create_dir_all(parent.join("hidraw").join(raw)).unwrap();
    fs::create_dir_all(&link).unwrap();
    symlink(parent, link.join("device")).unwrap();
    dir
}

#[test]
fn discovery_groups_verified_siblings_preserves_unknown_roles_and_reports_access() {
    let tree = Tree::new();
    managed_remote(&tree, "hid", "event999991", "hidraw999991", "unit");
    tree.add("hid", "event999992", "unit", "");
    tree.add("other", "event999993", "other", "");
    let scan = tree.scan();
    assert_eq!(
        afsun::hardware::discover_at(&tree.0).unwrap(),
        [
            PathBuf::from("/dev/hidraw999991"),
            PathBuf::from("/dev/input/event999991"),
            PathBuf::from("/dev/input/event999992")
        ]
    );
    let text = devices::discovery(&scan, &tree.0);
    assert_eq!(text.matches("driver=usb-28bd-0202").count(), 1);
    let (remote, other) = text.split_once("unsupported").unwrap();
    for field in [
        "Test input",
        "USB",
        "Keyboard (live grab target)",
        "hidraw999991",
        "Remote reports",
        "event999992  evdev · Unknown",
        "read=unavailable",
    ] {
        assert!(remote.contains(field), "{field}: {text}");
    }
    assert!(other.contains("event999993"));
    assert!(!other.contains("Remote reports"));
    fs::write(tree.0.join("hid/report_descriptor"), [1]).unwrap();
    let text = devices::discovery(&tree.scan(), &tree.0);
    assert!(!text.contains("Keyboard (live grab target)"));
    assert!(text.contains("hidraw999991  hidraw · Unknown"));
}

#[test]
fn commands_are_read_only_until_selection_and_keep_preferences_across_restarts() {
    let tree = Tree::new();
    let path = tree.0.join("config.toml");
    let cfg = Config::parse(
        &DEFAULT
            .replace("wheel_reversal_ms = 10", "wheel_reversal_ms = 23")
            .replace("dial_reversal_ms = 10", "dial_reversal_ms = 18"),
    )
    .unwrap();
    assert!(cfg.devices.is_none());
    cfg.save(&path).unwrap();
    let before = fs::read(&path).unwrap();
    managed_remote(&tree, "hid", "event3", "hidraw7", "unit");
    let key = devices::id(&tree.scan().devices[0]).unwrap();
    let command =
        |args: &[&str]| devices::command_at(&Config::load(&path).unwrap(), args, &path, &tree.0);
    assert!(command(&[]).unwrap().0.contains("disabled"));
    assert!(command(&["inspect", &key]).unwrap().0.contains("connected"));
    assert_eq!(fs::read(&path).unwrap(), before);
    command(&["enable", &key]).unwrap();
    let mut saved = Config::load(&path).unwrap();
    assert!(saved.devices.as_ref().unwrap()[0].enabled);
    saved.devices.as_mut().unwrap()[0].reversal_ms = Some(27);
    saved.save(&path).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(!text.contains("event3") && !text.contains("hidraw7"));
    command(&["disable", &key]).unwrap();
    command(&["enable", &key]).unwrap();
    fs::remove_dir_all(tree.0.join("class/input/event3")).unwrap();
    let info = command(&["inspect", &key]).unwrap().0;
    assert!(
        info.contains("disconnected")
            && info.contains("enabled")
            && info.contains("reversal_ms=27")
    );
    command(&["disable", &key]).unwrap();
    let saved = Config::load(&path).unwrap();
    let entry = &saved.devices.as_ref().unwrap()[0];
    assert!(!entry.enabled);
    assert_eq!(entry.configuration(&saved).profiles[0].dial_reversal_ms, 27);
    assert_eq!(saved.profiles[0].dial_reversal_ms, 18);
    assert_eq!(saved.wheel_reversal_ms, 23);
    command(&["forget", &key]).unwrap();
    let mut after = Config::load(&path).unwrap();
    assert!(after.devices.take().unwrap().is_empty());
    assert!(after == cfg);
}

#[test]
fn invalid_preferences_and_failed_atomic_writes_preserve_previous_file() {
    let tree = Tree::new();
    let path = tree.0.join("config.toml");
    managed_remote(&tree, "hid", "event3", "hidraw7", "unit");
    let snapshot = tree.scan();
    let id = devices::id(&snapshot.devices[0]).unwrap();
    let cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &id).unwrap();
    cfg.create(&path).unwrap();
    let before = fs::read(&path).unwrap();
    assert!(Config::initial().unwrap().create(&path).is_err());
    for bad in [
        "event3",
        "hidraw1",
        "0003-28bd-0202-p31",
        "0003-28bd-0202-s00",
        "0003-28bd-0202-szz",
    ] {
        let mut next = cfg.clone();
        next.devices.as_mut().unwrap()[0].id = bad.into();
        assert!(next.save(&path).is_err());
    }
    let mut next = cfg.clone();
    let entries = next.devices.as_mut().unwrap();
    entries.push(entries[0].clone());
    assert!(next.save(&path).is_err());
    let mut next = cfg.clone();
    next.devices.as_mut().unwrap()[0].profile = "missing".into();
    assert!(next.save(&path).is_err());
    fs::write(
        path.with_extension(format!("tmp-{}", std::process::id())),
        "busy",
    )
    .unwrap();
    assert!(Config::initial().unwrap().save(&path).is_err());
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(Config::load(&path).unwrap() == cfg);
}

#[test]
fn managed_reconnect_follows_identity_not_event_or_model_and_pauses_duplicates() {
    let tree = Tree::new();
    let dir = managed_remote(&tree, "a", "event1", "hidraw5", "first");
    let scan = tree.scan();
    let id = devices::id(&scan.devices[0]).unwrap();
    let cfg = devices::edit(&Config::initial().unwrap(), &scan, "enable", &id).unwrap();
    let mut fleet = Fleet::new();
    let open = |d: &afsun::hardware::inventory::Device| Ok(d.interfaces[0].node.clone());
    fleet.reconcile(&cfg, &scan, open);
    let events = fleet
        .active
        .get_mut(&id)
        .unwrap()
        .engine
        .press("K5", 1)
        .unwrap();
    assert_eq!(
        fleet.owners.merge(&id, events),
        [Event::Key(KeyCode::KEY_LEFTCTRL, true)]
    );
    assert_eq!(
        fleet.reconcile(&cfg, &Inventory::default(), open),
        [Event::Key(KeyCode::KEY_LEFTCTRL, false)]
    );
    fs::rename(
        tree.0.join("class/input/event1"),
        tree.0.join("class/input/event88"),
    )
    .unwrap();
    fs::write(dir.join("uniq"), "second").unwrap();
    fleet.reconcile(&cfg, &tree.scan(), |_| panic!("replacement opened"));
    assert!(fleet.active.is_empty());
    fs::write(dir.join("uniq"), "first").unwrap();
    fleet.reconcile(&cfg, &tree.scan(), open);
    assert!(fleet.active[&id].source.ends_with("event88"));
    managed_remote(&tree, "b", "event2", "hidraw6", "first");
    let duplicate = tree.scan();
    fleet.reconcile(&cfg, &duplicate, |_| panic!("ambiguous open"));
    assert!(fleet.active.is_empty());
    assert!(fleet.waiting[&id].contains("ambiguous"));
    assert!(devices::edit(&cfg, &duplicate, "enable", &id).is_err());
}

#[test]
fn unreliable_identities_never_open_and_permission_errors_are_per_device() {
    let tree = Tree::new();
    let dir = managed_remote(&tree, "a", "event1", "hidraw5", "");
    fs::write(dir.join("phys"), "usb-1/input0").unwrap();
    let cfg = Config::initial().unwrap();
    for serial in ["", "000000", "unknown"] {
        fs::write(dir.join("uniq"), serial).unwrap();
        let snapshot = tree.scan();
        let id = devices::id(&snapshot.devices[0]).unwrap_or_default();
        assert!(devices::edit(&cfg, &snapshot, "enable", &id).is_err());
    }
    fs::write(dir.join("uniq"), "first").unwrap();
    managed_remote(&tree, "b", "event2", "hidraw6", "second");
    let snapshot = tree.scan();
    let key = devices::id(&snapshot.devices[0]).unwrap();
    let cfg = devices::edit(&cfg, &snapshot, "enable", &key).unwrap();
    let mut fleet = Fleet::<()>::new();
    fleet.reconcile(&cfg, &snapshot, |d| {
        assert_eq!(devices::id(d).unwrap(), key);
        Err(io::ErrorKind::PermissionDenied.into())
    });
    assert!(fleet.waiting[&key].to_lowercase().contains("permission"));
    assert!(fleet.active.is_empty());
}

#[test]
fn device_disable_and_reconfigure_do_not_release_another_owners_outputs() {
    let tree = Tree::new();
    managed_remote(&tree, "a", "event1", "hidraw5", "first");
    managed_remote(&tree, "b", "event2", "hidraw6", "second");
    let snapshot = tree.scan();
    let a = devices::id(&snapshot.devices[0]).unwrap();
    let b = devices::id(&snapshot.devices[1]).unwrap();
    let mut cfg = Config::initial().unwrap();
    cfg.profiles[0].groups[0]
        .buttons
        .insert("K4".into(), "Mouse.LeftClick".into());
    let mut cfg = devices::edit(&cfg, &snapshot, "enable", &a).unwrap();
    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &snapshot, |_| Ok(1));
    let hold = |fleet: &mut Fleet<i32>, id: &str, key: &str| {
        let events = fleet
            .active
            .get_mut(id)
            .unwrap()
            .engine
            .press(key, 0)
            .unwrap();
        fleet.owners.merge(id, events)
    };
    assert_eq!(
        hold(&mut fleet, &a, "K5"),
        [Event::Key(KeyCode::KEY_LEFTCTRL, true)]
    );
    cfg = devices::edit(&cfg, &snapshot, "enable", &b).unwrap();
    assert!(fleet.configure(&cfg).is_empty());
    fleet.reconcile(&cfg, &snapshot, |_| Ok(2));
    assert_eq!(fleet.active[&a].source, 1);
    assert!(hold(&mut fleet, &b, "K5").is_empty());
    assert_eq!(
        hold(&mut fleet, &a, "K4"),
        [Event::Key(KeyCode::BTN_LEFT, true)]
    );
    cfg = devices::edit(&cfg, &snapshot, "disable", &a).unwrap();
    assert_eq!(
        fleet.configure(&cfg),
        [Event::Key(KeyCode::BTN_LEFT, false)]
    );
    assert_eq!(fleet.active[&b].source, 2);
    cfg.devices.as_mut().unwrap()[1].reversal_ms = Some(15);
    assert!(fleet.configure(&cfg).is_empty());
    assert_eq!(fleet.stop(), [Event::Key(KeyCode::KEY_LEFTCTRL, false)]);
}

#[test]
fn separate_profiles_and_windows_survive_unrelated_profile_edits() {
    let tree = Tree::new();
    managed_remote(&tree, "a", "event1", "hidraw5", "first");
    managed_remote(&tree, "b", "event2", "hidraw6", "second");
    let snapshot = tree.scan();
    let a = devices::id(&snapshot.devices[0]).unwrap();
    let b = devices::id(&snapshot.devices[1]).unwrap();
    let cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &a).unwrap();
    let mut cfg = devices::edit(&cfg, &snapshot, "enable", &b).unwrap();
    let mut work = cfg.profiles[0].clone();
    work.name = "work".into();
    cfg.profiles.push(work);
    cfg.devices.as_mut().unwrap()[1]
        .profile_order
        .push("work".into());
    let prefs = cfg.devices.as_mut().unwrap();
    prefs[1].profile = "work".into();
    prefs[1].reversal_ms = Some(20);
    cfg.validate().unwrap();
    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &snapshot, |_| Ok(41));
    let source_a = fleet.active[&a].source;
    for (id, accepted) in [(&a, true), (&b, false)] {
        let engine = &mut fleet.active.get_mut(id).unwrap().engine;
        assert!(engine.activate("+", 1).unwrap().is_some());
        assert_eq!(engine.activate("-", 15001).unwrap().is_some(), accepted);
    }
    let engine = &mut fleet.active.get_mut(&b).unwrap().engine;
    engine.select("group", "navigation").unwrap();
    let events = engine.press("K1", 16000).unwrap();
    assert_eq!(
        fleet.owners.merge(&b, events),
        [Event::Key(KeyCode::KEY_HOME, true)]
    );
    cfg.profiles[0].groups[0]
        .buttons
        .insert("K1".into(), "Enter".into());
    assert!(fleet.configure(&cfg).is_empty());
    assert_eq!(fleet.active[&a].source, source_a);
    assert_eq!(
        fleet.active[&a].engine.cfg.profiles[0].groups[0].buttons["K1"],
        "Enter"
    );
    assert_eq!(
        fleet.active[&b].engine.cfg.profiles[1].groups[0].buttons["K1"],
        "F13"
    );
    assert!(
        fleet.active[&b]
            .engine
            .status()
            .contains("profile=work group=navigation")
    );
    assert_eq!(fleet.stop(), [Event::Key(KeyCode::KEY_HOME, false)]);
}

#[test]
fn device_binding_overrides_are_independent_and_unbind_restores_profile() {
    let tree = Tree::new();
    managed_remote(&tree, "a", "event1", "hidraw5", "first");
    managed_remote(&tree, "b", "event2", "hidraw6", "second");
    let snapshot = tree.scan();
    let a = devices::id(&snapshot.devices[0]).unwrap();
    let b = devices::id(&snapshot.devices[1]).unwrap();
    let cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &a).unwrap();
    let mut cfg = devices::edit(&cfg, &snapshot, "enable", &b).unwrap();
    let entry = cfg
        .devices
        .as_mut()
        .unwrap()
        .iter_mut()
        .find(|d| d.id == a)
        .unwrap();
    entry.bindings.insert("K1".into(), "KEY_B".into());
    cfg.validate().unwrap();

    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &snapshot, |_| Ok(()));
    let events = fleet
        .active
        .get_mut(&a)
        .unwrap()
        .engine
        .press("K1", 1)
        .unwrap();
    assert_eq!(
        fleet.owners.merge(&a, events),
        [Event::Key(KeyCode::KEY_B, true)]
    );
    let events = fleet
        .active
        .get_mut(&b)
        .unwrap()
        .engine
        .press("K1", 1)
        .unwrap();
    assert_eq!(
        fleet.owners.merge(&b, events),
        [Event::Key(KeyCode::KEY_F13, true)]
    );
    let events = fleet.active.get_mut(&b).unwrap().engine.up("K1");
    assert_eq!(
        fleet.owners.merge(&b, events),
        [Event::Key(KeyCode::KEY_F13, false)]
    );

    let updated = devices::target_binding_edit(&cfg, &a, "K1", Some("KEY_C")).unwrap();
    assert!(fleet.configure(&updated).is_empty());
    let events = fleet.active.get_mut(&a).unwrap().engine.up("K1");
    assert_eq!(
        fleet.owners.merge(&a, events),
        [Event::Key(KeyCode::KEY_B, false)]
    );
    let mut cfg = updated;
    cfg.profiles[0].groups[0]
        .buttons
        .insert("K1".into(), "Enter".into());
    assert!(fleet.configure(&cfg).is_empty());
    let events = fleet
        .active
        .get_mut(&a)
        .unwrap()
        .engine
        .press("K1", 2)
        .unwrap();
    assert_eq!(
        fleet.owners.merge(&a, events),
        [Event::Key(KeyCode::KEY_C, true)]
    );
    let events = fleet.active.get_mut(&a).unwrap().engine.up("K1");
    assert_eq!(
        fleet.owners.merge(&a, events),
        [Event::Key(KeyCode::KEY_C, false)]
    );
    let events = fleet
        .active
        .get_mut(&b)
        .unwrap()
        .engine
        .press("K1", 2)
        .unwrap();
    assert_eq!(
        fleet.owners.merge(&b, events),
        [Event::Key(KeyCode::KEY_ENTER, true)]
    );
    let events = fleet.active.get_mut(&b).unwrap().engine.up("K1");
    assert_eq!(
        fleet.owners.merge(&b, events),
        [Event::Key(KeyCode::KEY_ENTER, false)]
    );

    let cfg = devices::target_binding_edit(&cfg, &a, "K1", Some("disabled")).unwrap();
    assert!(fleet.configure(&cfg).is_empty());
    let events = fleet.active.get_mut(&a).unwrap().engine.up("K1");
    assert!(fleet.owners.merge(&a, events).is_empty());
    assert!(
        fleet
            .active
            .get_mut(&a)
            .unwrap()
            .engine
            .press("K1", 2)
            .unwrap()
            .is_empty()
    );
    assert!(fleet.active.get_mut(&a).unwrap().engine.up("K1").is_empty());
    let cfg = devices::target_binding_edit(&cfg, &a, "K1", None).unwrap();
    assert!(fleet.configure(&cfg).is_empty());
    let events = fleet
        .active
        .get_mut(&a)
        .unwrap()
        .engine
        .press("K1", 3)
        .unwrap();
    assert_eq!(
        fleet.owners.merge(&a, events),
        [Event::Key(KeyCode::KEY_ENTER, true)]
    );
    assert_eq!(
        fleet.active[&b].engine.cfg.profiles[0].groups[0].buttons["K1"],
        "Enter"
    );
}

#[test]
fn wheel_click_output_respects_shared_mouse_button_ownership() {
    use afsun::engine::Event;
    use evdev::KeyCode;

    let mut owners = Fleet::<()>::new().owners;
    assert_eq!(
        owners.merge("device-a", vec![Event::Key(KeyCode::BTN_LEFT, true)]),
        [Event::Key(KeyCode::BTN_LEFT, true)]
    );

    // A wheel click from another managed device cannot steal or prematurely
    // release BTN_LEFT while device A still owns a physical hold.
    assert_eq!(
        owners.merge(
            "device-b",
            vec![
                Event::Key(KeyCode::BTN_LEFT, true),
                Event::FrameEnd,
                Event::Key(KeyCode::BTN_LEFT, false),
                Event::FrameEnd,
            ]
        ),
        [Event::FrameEnd, Event::FrameEnd]
    );
    assert_eq!(
        owners.merge("device-c", vec![Event::Key(KeyCode::BTN_RIGHT, true)]),
        [Event::Key(KeyCode::BTN_RIGHT, true)]
    );
    assert_eq!(
        owners.merge("device-a", vec![Event::Key(KeyCode::BTN_LEFT, false)]),
        [Event::Key(KeyCode::BTN_LEFT, false)]
    );
}

#[test]
fn managed_device_repeat_is_scoped_to_its_saved_device_override() {
    let tree = Tree::new();
    managed_remote(&tree, "a", "event1", "hidraw5", "first");
    managed_remote(&tree, "b", "event2", "hidraw6", "second");
    let snapshot = tree.scan();
    let mut ids = snapshot
        .devices
        .iter()
        .map(|device| devices::id(device).unwrap())
        .collect::<Vec<_>>();
    ids.sort();
    let mut cfg = Config::initial().unwrap();
    cfg.profiles[0].groups[0]
        .buttons
        .insert("K1".into(), "Mouse.ScrollUp".into());
    for id in &ids {
        cfg = devices::edit(&cfg, &snapshot, "enable", id).unwrap();
    }
    let path =
        std::env::temp_dir().join(format!("afsun-repeat-command-{}.toml", std::process::id()));
    let _ = fs::remove_file(&path);
    cfg.create(&path).unwrap();
    let (_, updated) = devices::command_at(
        &cfg,
        &["repeat", ids[0].as_str(), "K1", "300", "100"],
        &path,
        &tree.0,
    )
    .unwrap();
    fs::remove_file(path).unwrap();
    let cfg = updated.unwrap();
    cfg.validate().unwrap();

    let serialized = toml::to_string(&cfg).unwrap();
    let reloaded = Config::parse(&serialized).unwrap();
    assert_eq!(
        reloaded
            .devices
            .as_ref()
            .unwrap()
            .iter()
            .find(|device| device.id == ids[0])
            .unwrap()
            .repeat["K1"]
            .repeat_interval_ms,
        100
    );

    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &snapshot, |_| Ok("mock session"));
    for id in &ids {
        let engine = &mut fleet.active.get_mut(id).unwrap().engine;
        assert_eq!(engine.press("K1", 0).unwrap(), [Event::Scroll(0, 1)]);
    }
    assert_eq!(fleet.advance_time(299_999).unwrap(), []);
    assert_eq!(fleet.advance_time(300_000).unwrap(), [Event::Scroll(0, 1)]);
    assert_eq!(fleet.advance_time(400_000).unwrap(), [Event::Scroll(0, 1)]);
    for id in &ids {
        fleet.active.get_mut(id).unwrap().engine.up("K1");
    }
    assert!(fleet.advance_time(500_000).unwrap().is_empty());
}

#[test]
fn device_repeat_disable_and_inherit_override_shared_profile_policy() {
    let tree = Tree::new();
    managed_remote(&tree, "a", "event1", "hidraw5", "first");
    let snapshot = tree.scan();
    let id = devices::id(&snapshot.devices[0]).unwrap();
    let mut cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &id).unwrap();
    cfg.profiles[0].groups[0]
        .buttons
        .insert("K1".into(), "Mouse.ScrollUp".into());
    cfg.profiles[0].groups[0]
        .repeat
        .insert("K1".into(), afsun::config::RepeatPolicy::enabled(300, 100));
    let inherited = cfg.devices.as_ref().unwrap()[0].configuration(&cfg);
    assert!(inherited.profiles[0].groups[0].repeat["K1"].repeat_enabled);

    let disabled = devices::target_repeat_edit(
        &cfg,
        &id,
        "K1",
        Some(afsun::config::RepeatPolicy {
            repeat_enabled: false,
            repeat_delay_ms: 300,
            repeat_interval_ms: 100,
        }),
    )
    .unwrap();
    let effective = disabled.devices.as_ref().unwrap()[0].configuration(&disabled);
    assert!(!effective.profiles[0].groups[0].repeat["K1"].repeat_enabled);

    let inherited = devices::target_repeat_edit(&disabled, &id, "K1", None).unwrap();
    let effective = inherited.devices.as_ref().unwrap()[0].configuration(&inherited);
    assert!(effective.profiles[0].groups[0].repeat["K1"].repeat_enabled);
}

#[test]
fn binding_and_repeat_policy_are_committed_together_and_match_wizard_operation() {
    let tree = Tree::new();
    managed_remote(&tree, "a", "event1", "hidraw5", "first");
    managed_remote(&tree, "b", "event2", "hidraw6", "second");
    let snapshot = tree.scan();
    let id = devices::id(&snapshot.devices[0]).unwrap();
    let other_id = devices::id(&snapshot.devices[1]).unwrap();
    let mut cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &id).unwrap();
    cfg = devices::edit(&cfg, &snapshot, "enable", &other_id).unwrap();
    cfg.profiles[0].groups[0]
        .buttons
        .insert("K1".into(), "Mouse.ScrollUp".into());

    let mut fleet = Fleet::new();
    let mut opened = 0;
    fleet.reconcile(&cfg, &snapshot, |_| {
        opened += 1;
        Ok(opened)
    });
    let source_before = fleet.active[&id].source;
    let unrelated_source_before = fleet.active[&other_id].source;

    let expected = devices::target_binding_repeat_edit(
        &cfg,
        &id,
        "K1",
        "Mouse.ScrollUp",
        Some(Some(afsun::config::RepeatPolicy::enabled(300, 100))),
    )
    .unwrap();
    let path =
        std::env::temp_dir().join(format!("afsun-wizard-repeat-{}.toml", std::process::id()));
    cfg.save(&path).unwrap();
    let (_, cli_update) = devices::command_at(
        &cfg,
        &[
            "bind",
            &id,
            "K1",
            "Mouse.ScrollUp",
            "repeat",
            "enable",
            "300",
            "100",
        ],
        &path,
        Path::new("/sys"),
    )
    .unwrap();
    assert_eq!(
        toml::to_string(&cli_update.unwrap()).unwrap(),
        toml::to_string(&expected).unwrap()
    );
    let effective = expected.devices.as_ref().unwrap()[0].configuration(&expected);
    assert_eq!(
        effective.profiles[0].groups[0].buttons["K1"],
        "Mouse.ScrollUp"
    );
    assert_eq!(
        effective.profiles[0].groups[0].repeat["K1"],
        afsun::config::RepeatPolicy::enabled(300, 100)
    );

    assert!(fleet.configure(&expected).is_empty());
    assert_eq!(
        opened, 2,
        "configuration must not reopen an existing device session"
    );
    assert_eq!(fleet.active[&id].source, source_before);
    assert_eq!(fleet.active[&other_id].source, unrelated_source_before);
    assert_eq!(
        fleet
            .active
            .get_mut(&id)
            .unwrap()
            .engine
            .press("K1", 0)
            .unwrap(),
        [afsun::engine::Event::Scroll(0, 1)]
    );
    assert_eq!(
        fleet
            .active
            .get_mut(&other_id)
            .unwrap()
            .engine
            .press("K1", 0)
            .unwrap(),
        [afsun::engine::Event::Scroll(0, 1)]
    );
    assert_eq!(fleet.advance_time(299_999).unwrap(), []);
    assert_eq!(
        fleet.advance_time(300_000).unwrap(),
        [afsun::engine::Event::Scroll(0, 1)]
    );
    assert_eq!(
        fleet.advance_time(400_000).unwrap(),
        [afsun::engine::Event::Scroll(0, 1)]
    );

    let before_invalid = fs::read(&path).unwrap();
    assert!(
        devices::command_at(
            &cfg,
            &[
                "bind",
                &id,
                "K1",
                "profile.next",
                "repeat",
                "enable",
                "300",
                "100"
            ],
            &path,
            Path::new("/sys"),
        )
        .is_err()
    );
    assert_eq!(
        fs::read(&path).unwrap(),
        before_invalid,
        "failed combined validation must not persist a partial binding"
    );

    let inherited =
        devices::target_binding_repeat_edit(&expected, &id, "K1", "inherit", Some(None)).unwrap();
    assert!(
        !inherited.devices.as_ref().unwrap()[0]
            .repeat
            .contains_key("K1")
    );
    let disabled = devices::target_binding_repeat_edit(
        &inherited,
        &id,
        "K1",
        "Mouse.ScrollUp",
        Some(Some(afsun::config::RepeatPolicy {
            repeat_enabled: false,
            repeat_delay_ms: 300,
            repeat_interval_ms: 100,
        })),
    )
    .unwrap();
    assert!(
        !disabled.devices.as_ref().unwrap()[0]
            .configuration(&disabled)
            .profiles[0]
            .groups[0]
            .repeat["K1"]
            .repeat_enabled
    );
    let _ = fs::remove_file(path);
}

#[test]
fn device_cycles_are_independent_editable_persistent_and_inherit_profile_definitions() {
    let tree = Tree::new();
    managed_remote(&tree, "cycle-a", "event1", "hidraw5", "first");
    managed_remote(&tree, "cycle-b", "event2", "hidraw6", "second");
    let snapshot = tree.scan();
    let ids = snapshot
        .devices
        .iter()
        .map(|device| devices::id(device).unwrap())
        .collect::<Vec<_>>();
    let mut cfg = Config::initial().unwrap();
    for id in &ids {
        cfg = devices::edit(&cfg, &snapshot, "enable", id).unwrap();
    }
    let control = "K1";
    let profile = cfg.active_profile.clone();
    let group = cfg.profiles[0].group.clone();
    let (shared, _) =
        devices::profile_cycle_edit(&cfg, &profile, &group, control, &["add", "KEY_A"]).unwrap();
    let shared = devices::profile_cycle_edit(&shared, &profile, &group, control, &["add", "KEY_B"])
        .unwrap()
        .0;
    assert_eq!(
        shared.profiles[0].groups[0].cycles[control],
        ["F13", "KEY_A", "KEY_B"]
    );

    let (device_override, _) =
        devices::target_cycle_edit(&shared, &ids[0], control, &["add", "KEY_C"]).unwrap();
    assert_eq!(
        device_override.devices.as_ref().unwrap()[0].cycles[control],
        ["F13", "KEY_A", "KEY_B", "KEY_C"]
    );
    assert_eq!(
        device_override.devices.as_ref().unwrap()[1]
            .cycles
            .get(control),
        None
    );
    let effective_a = device_override.devices.as_ref().unwrap()[0].configuration(&device_override);
    let effective_b = device_override.devices.as_ref().unwrap()[1].configuration(&device_override);
    assert_eq!(effective_a.profiles[0].groups[0].cycles[control].len(), 4);
    assert_eq!(effective_b.profiles[0].groups[0].cycles[control].len(), 3);
    let mut engine_a = afsun::engine::Engine::new(effective_a);
    let mut engine_b = afsun::engine::Engine::new(effective_b);
    assert_eq!(
        engine_a.press(control, 0).unwrap(),
        [afsun::engine::Event::Key(evdev::KeyCode::KEY_F13, true)]
    );
    engine_a.up(control);
    assert_eq!(
        engine_a.press(control, 1).unwrap(),
        [afsun::engine::Event::Key(evdev::KeyCode::KEY_A, true)]
    );
    assert_eq!(
        engine_b.press(control, 2).unwrap(),
        [afsun::engine::Event::Key(evdev::KeyCode::KEY_F13, true)]
    );

    let path = std::env::temp_dir().join(format!("afsun-cycle-{}.toml", std::process::id()));
    device_override.save(&path).unwrap();
    let serialized = Config::load(&path).unwrap();
    let (moved, _) =
        devices::target_cycle_edit(&serialized, &ids[0], control, &["move", "4", "2"]).unwrap();
    assert_eq!(
        moved.devices.as_ref().unwrap()[0].cycles[control],
        ["F13", "KEY_C", "KEY_A", "KEY_B"]
    );
    let (_, command_update) = devices::command_at(
        &serialized,
        &[
            "cycle", &ids[0], control, "replace", "F13", "KEY_C", "KEY_A", "KEY_B",
        ],
        &path,
        &tree.0,
    )
    .unwrap();
    assert_eq!(
        toml::to_string(&command_update.unwrap()).unwrap(),
        toml::to_string(&moved).unwrap()
    );
    let collapsed = devices::target_cycle_edit(&moved, &ids[0], control, &["remove", "4"])
        .unwrap()
        .0;
    let collapsed = devices::target_cycle_edit(&collapsed, &ids[0], control, &["remove", "3"])
        .unwrap()
        .0;
    let before_invalid_remove = toml::to_string(&collapsed).unwrap();
    let error = match devices::target_cycle_edit(&collapsed, &ids[0], control, &["remove", "2"]) {
        Ok(_) => panic!("a one-action cycle must not be persisted"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("fewer than two cycle actions"));
    assert_eq!(toml::to_string(&collapsed).unwrap(), before_invalid_remove);
    let disabled = devices::target_cycle_edit(&shared, &ids[0], control, &["disable"])
        .unwrap()
        .0;
    let disabled_entry = &disabled.devices.as_ref().unwrap()[0];
    assert!(!disabled_entry.cycles.contains_key(control));
    assert!(disabled_entry.disabled_cycles.contains(control));
    let disabled_round_trip: Config = toml::from_str(&toml::to_string(&disabled).unwrap()).unwrap();
    assert!(
        disabled_round_trip.devices.as_ref().unwrap()[0]
            .disabled_cycles
            .contains(control)
    );
    let effective_disabled = disabled_entry.configuration(&disabled);
    assert!(
        !effective_disabled.profiles[0].groups[0]
            .cycles
            .contains_key(control)
    );
    assert_eq!(
        effective_disabled.profiles[0].groups[0].buttons[control],
        "F13"
    );
    let inherited_again = devices::target_cycle_edit(&disabled, &ids[0], control, &["inherit"])
        .unwrap()
        .0;
    let inherited_entry = &inherited_again.devices.as_ref().unwrap()[0];
    assert!(!inherited_entry.disabled_cycles.contains(control));
    assert_eq!(
        inherited_entry.configuration(&inherited_again).profiles[0].groups[0].cycles[control].len(),
        3
    );
    let inherited = devices::target_cycle_edit(&moved, &ids[0], control, &["inherit"])
        .unwrap()
        .0;
    assert!(
        !inherited.devices.as_ref().unwrap()[0]
            .cycles
            .contains_key(control)
    );
    assert_eq!(
        inherited.devices.as_ref().unwrap()[0]
            .configuration(&inherited)
            .profiles[0]
            .groups[0]
            .cycles[control]
            .len(),
        3
    );
    let _ = fs::remove_file(path);
}

#[test]
fn cycles_reject_hold_to_repeat_and_invalid_action_lists() {
    let mut cfg = Config::parse(afsun::config::DEFAULT).unwrap();
    cfg.profiles[0].groups[0]
        .buttons
        .insert("K1".into(), "KEY_A".into());
    cfg.profiles[0].groups[0]
        .repeat
        .insert("K1".into(), afsun::config::RepeatPolicy::enabled(300, 100));
    cfg.validate().unwrap();
    cfg.profiles[0].groups[0]
        .cycles
        .insert("K1".into(), vec!["KEY_A".into(), "KEY_B".into()]);
    assert!(
        cfg.validate()
            .unwrap_err()
            .to_string()
            .contains("cannot combine")
    );
    assert!(afsun::config::validate_cycle(&["KEY_A".into()]).is_err());
    assert!(afsun::config::validate_cycle(&["KEY_A".into(), "not-an-action".into()]).is_err());
}

#[test]
fn cycle_repeat_modes_inherit_override_and_persist_per_device() {
    let tree = Tree::new();
    managed_remote(
        &tree,
        "cycle-repeat-a",
        "event1",
        "hidraw1",
        "serial-cycle-a",
    );
    managed_remote(
        &tree,
        "cycle-repeat-b",
        "event2",
        "hidraw2",
        "serial-cycle-b",
    );
    let inventory = tree.scan();
    let device_id = devices::id(&inventory.devices[0]).unwrap();
    let other_id = devices::id(&inventory.devices[1]).unwrap();
    let mut cfg = Config::initial().unwrap();
    cfg = devices::edit(&cfg, &inventory, "enable", &device_id).unwrap();
    cfg = devices::edit(&cfg, &inventory, "enable", &other_id).unwrap();
    let group = &mut cfg.profiles[0].groups[0];
    group
        .cycles
        .insert("K1".into(), vec!["KEY_A".into(), "KEY_B".into()]);
    group.cycle_repeat.insert(
        "K1".into(),
        afsun::config::CycleRepeatPolicy::cycle(450, 125),
    );
    cfg.validate().unwrap();
    let inherited = cfg.devices.as_ref().unwrap()[0].configuration(&cfg);
    assert_eq!(
        inherited.profiles[0].groups[0].cycle_repeat["K1"].mode,
        afsun::config::CycleRepeatMode::Cycle
    );
    let other_effective = cfg.devices.as_ref().unwrap()[1].configuration(&cfg);
    assert_eq!(
        other_effective.profiles[0].groups[0].cycle_repeat["K1"].mode,
        afsun::config::CycleRepeatMode::Cycle
    );

    let overridden = devices::target_cycle_repeat_edit(
        &cfg,
        &device_id,
        "K1",
        Some(afsun::config::CycleRepeatPolicy {
            mode: afsun::config::CycleRepeatMode::None,
            ..Default::default()
        }),
    )
    .unwrap();
    let path = std::env::temp_dir().join(format!("afsun-cycle-repeat-{}.toml", std::process::id()));
    overridden.save(&path).unwrap();
    let reloaded = Config::load(&path).unwrap();
    let effective = reloaded.devices.as_ref().unwrap()[0].configuration(&reloaded);
    assert_eq!(
        effective.profiles[0].groups[0].cycle_repeat["K1"].mode,
        afsun::config::CycleRepeatMode::None
    );
    assert_eq!(
        reloaded.devices.as_ref().unwrap()[1]
            .configuration(&reloaded)
            .profiles[0]
            .groups[0]
            .cycle_repeat["K1"]
            .mode,
        afsun::config::CycleRepeatMode::Cycle
    );
    let inherited_again =
        devices::target_cycle_repeat_edit(&reloaded, &device_id, "K1", None).unwrap();
    assert_eq!(
        inherited_again.devices.as_ref().unwrap()[0]
            .configuration(&inherited_again)
            .profiles[0]
            .groups[0]
            .cycle_repeat["K1"]
            .mode,
        afsun::config::CycleRepeatMode::Cycle
    );
    let (_, wizard_update) = devices::command_at(
        &inherited_again,
        &[
            "cycle-config",
            &device_id,
            "K1",
            "cycle",
            "500",
            "90",
            "replace",
            "KEY_C",
            "KEY_D",
        ],
        &path,
        &tree.0,
    )
    .unwrap();
    let wizard_update = wizard_update.unwrap();
    let entry = &wizard_update.devices.as_ref().unwrap()[0];
    assert_eq!(entry.cycles["K1"], ["KEY_C", "KEY_D"]);
    assert_eq!(entry.cycle_repeat["K1"].repeat_delay_ms, 500);
    assert_eq!(entry.cycle_repeat["K1"].repeat_interval_ms, 90);
    let (_, command_config) = devices::command_at(
        &wizard_update,
        &["cycle-repeat", &device_id, "K1", "none"],
        &path,
        &tree.0,
    )
    .unwrap();
    let command_config = command_config.unwrap();
    assert_eq!(
        command_config.devices.as_ref().unwrap()[0].cycle_repeat["K1"].mode,
        afsun::config::CycleRepeatMode::None
    );
    let (_, default_cycle) = devices::command_at(
        &command_config,
        &["cycle-repeat", &device_id, "K1", "cycle"],
        &path,
        &tree.0,
    )
    .unwrap();
    let default_cycle = default_cycle.unwrap();
    let policy = default_cycle.devices.as_ref().unwrap()[0].cycle_repeat["K1"];
    assert_eq!(policy.mode, afsun::config::CycleRepeatMode::Cycle);
    assert_eq!(
        (policy.repeat_delay_ms, policy.repeat_interval_ms),
        (300, 100)
    );
    let _ = fs::remove_file(path);
}

#[test]
fn device_dial_and_filter_overrides_are_immediate_and_isolated() {
    let tree = Tree::new();
    managed_remote(&tree, "a", "event1", "hidraw5", "first");
    managed_remote(&tree, "b", "event2", "hidraw6", "second");
    let snapshot = tree.scan();
    let a = devices::id(&snapshot.devices[0]).unwrap();
    let b = devices::id(&snapshot.devices[1]).unwrap();
    let cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &a).unwrap();
    let mut cfg = devices::edit(&cfg, &snapshot, "enable", &b).unwrap();
    let first = cfg
        .devices
        .as_mut()
        .unwrap()
        .iter_mut()
        .find(|d| d.id == a)
        .unwrap();
    first.dial = Some("scroll".into());
    first.reversal_ms = Some(200);
    cfg.validate().unwrap();

    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &snapshot, |_| Ok(1));
    assert!(fleet.active[&a].engine.status().contains("dial=scroll"));
    assert!(fleet.active[&a].engine.status().contains("dial_ms=200"));
    assert!(fleet.active[&b].engine.status().contains("dial=zoom"));
    assert!(fleet.active[&b].engine.status().contains("dial_ms=10"));
    let source_a = fleet.active[&a].source;

    let mut changed = devices::target_edit(&cfg, &a, "dial", "inherit").unwrap();
    changed = devices::target_edit(&changed, &a, "reversal-ms", "50").unwrap();
    assert!(fleet.configure(&changed).is_empty());
    assert_eq!(fleet.active[&a].source, source_a);
    assert!(fleet.active[&a].engine.status().contains("dial=zoom"));
    assert!(fleet.active[&a].engine.status().contains("dial_ms=50"));
    assert!(fleet.active[&b].engine.status().contains("dial_ms=10"));

    let same_as_inherited = devices::target_edit(&changed, &a, "dial", "zoom").unwrap();
    assert!(fleet.configure(&same_as_inherited).is_empty());
    fleet.select(&a, "dial", "scroll").unwrap();
    let inherited = devices::target_edit(&same_as_inherited, &a, "dial", "inherit").unwrap();
    assert!(fleet.configure(&inherited).is_empty());
    assert!(fleet.active[&a].engine.status().contains("dial=zoom"));

    assert_eq!(
        fleet
            .active
            .get_mut(&a)
            .unwrap()
            .engine
            .press("+", 100_000)
            .unwrap(),
        [
            Event::Key(KeyCode::KEY_LEFTCTRL, true),
            Event::Key(KeyCode::KEY_KPPLUS, true),
            Event::Key(KeyCode::KEY_KPPLUS, false),
            Event::Key(KeyCode::KEY_LEFTCTRL, false)
        ]
    );
    assert!(
        fleet
            .active
            .get_mut(&a)
            .unwrap()
            .engine
            .press("-", 149_999)
            .unwrap()
            .is_empty()
    );
    assert!(
        !fleet
            .active
            .get_mut(&a)
            .unwrap()
            .engine
            .press("-", 150_000)
            .unwrap()
            .is_empty()
    );

    assert!(
        fleet
            .reconcile(&inherited, &Inventory::default(), |_| Ok(2))
            .is_empty()
    );
    assert!(!fleet.active.contains_key(&a));
    let disconnected = devices::target_edit(&inherited, &a, "dial", "scroll").unwrap();
    let disconnected = devices::target_edit(&disconnected, &a, "reversal-ms", "75").unwrap();
    assert!(fleet.configure(&disconnected).is_empty());
    assert!(
        fleet
            .reconcile(&disconnected, &snapshot, |_| Ok(3))
            .is_empty()
    );
    assert!(fleet.active[&a].engine.status().contains("dial=scroll"));
    assert!(fleet.active[&a].engine.status().contains("dial_ms=75"));
    assert_eq!(fleet.active[&a].source, 3);
}

#[test]
fn device_profile_override_updates_only_its_active_session() {
    let tree = Tree::new();
    managed_remote(&tree, "a", "event1", "hidraw5", "first");
    managed_remote(&tree, "b", "event2", "hidraw6", "second");
    let snapshot = tree.scan();
    let a = devices::id(&snapshot.devices[0]).unwrap();
    let b = devices::id(&snapshot.devices[1]).unwrap();
    let cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &a).unwrap();
    let mut cfg = devices::edit(&cfg, &snapshot, "enable", &b).unwrap();
    let mut work = cfg.profiles[0].clone();
    work.name = "work".into();
    work.mode = "scroll".into();
    cfg.profiles.push(work);
    cfg.devices.as_mut().unwrap()[0]
        .profile_order
        .push("work".into());
    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &snapshot, |_| Ok(1));
    let source_a = fleet.active[&a].source;
    let source_b = fleet.active[&b].source;
    let changed = devices::target_edit(&cfg, &a, "profile", "work").unwrap();
    assert!(fleet.configure(&changed).is_empty());
    assert_eq!(fleet.active[&a].source, source_a);
    assert_eq!(fleet.active[&b].source, source_b);
    assert!(fleet.active[&a].engine.status().contains("profile=work"));
    assert!(fleet.active[&a].engine.status().contains("dial=scroll"));
    assert!(
        fleet.active[&b]
            .engine
            .status()
            .contains("profile=personal")
    );
    assert!(fleet.active[&b].engine.status().contains("dial=zoom"));
}

#[test]
fn device_bindings_and_runtime_profile_changes_remain_consistent() {
    let tree = Tree::new();
    managed_remote(&tree, "a", "event1", "hidraw5", "first");
    managed_remote(&tree, "b", "event2", "hidraw6", "second");
    let snapshot = tree.scan();
    let a = devices::id(&snapshot.devices[0]).unwrap();
    let b = devices::id(&snapshot.devices[1]).unwrap();
    let cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &a).unwrap();
    let mut cfg = devices::edit(&cfg, &snapshot, "enable", &b).unwrap();

    let mut work = cfg.profiles[0].clone();
    work.name = "work".into();
    work.groups[0].buttons.insert("K2".into(), "KEY_A".into());
    work.groups[0].buttons.insert("K7".into(), "KEY_B".into());
    work.groups[0].buttons.insert("K9".into(), "KEY_C".into());
    cfg.profiles.push(work);
    cfg.devices.as_mut().unwrap()[0]
        .profile_order
        .push("work".into());
    for profile in &mut cfg.profiles {
        for group in &mut profile.groups {
            group
                .cycles
                .insert("K10".into(), vec!["KEY_A".into(), "KEY_B".into()]);
        }
    }
    let saved = cfg
        .devices
        .as_mut()
        .unwrap()
        .iter_mut()
        .find(|d| d.id == a)
        .unwrap();
    saved.group = Some("navigation".into());
    saved.dial = Some("scroll".into());
    saved.reversal_ms = Some(200);
    saved.remote_mode = devices::RemoteMode::Vendor;
    saved.bindings.insert("K2".into(), "Ctrl+Shift+V".into());
    saved.bindings.insert("K7".into(), "profile.next".into());
    saved
        .bindings
        .insert("K9".into(), "profile.previous".into());
    saved.bindings.insert("K4".into(), "disabled".into());
    saved
        .repeat
        .insert("K2".into(), afsun::config::RepeatPolicy::enabled(300, 100));
    saved
        .cycles
        .insert("K8".into(), vec!["KEY_X".into(), "KEY_Y".into()]);
    saved.cycle_repeat.insert(
        "K8".into(),
        afsun::config::CycleRepeatPolicy::cycle(450, 125),
    );
    saved.disabled_cycles.insert("K10".into());
    cfg.validate().unwrap();

    // Both profile definitions resolve the same per-device settings, while
    // the other saved remote still has only its shared profile behavior.
    let effective = cfg.devices.as_ref().unwrap()[0].configuration(&cfg);
    for profile in &effective.profiles {
        assert_eq!(profile.group, "navigation");
        assert_eq!(profile.mode, "scroll");
        for group in &profile.groups {
            assert_eq!(group.buttons["K2"], "Ctrl+Shift+V");
            assert_eq!(group.buttons["K7"], "profile.next");
            assert_eq!(group.buttons["K9"], "profile.previous");
            assert_eq!(group.buttons["K4"], "disabled");
            assert_eq!(group.repeat["K2"].repeat_interval_ms, 100);
            assert_eq!(group.cycles["K8"], ["KEY_X", "KEY_Y"]);
            assert_eq!(
                group.cycle_repeat["K8"].mode,
                afsun::config::CycleRepeatMode::Cycle
            );
            assert!(!group.cycles.contains_key("K10"));
        }
        assert_eq!(profile.dial_reversal_ms, 200);
    }
    assert_eq!(
        cfg.devices.as_ref().unwrap()[1]
            .configuration(&cfg)
            .profiles[1]
            .groups[0]
            .buttons["K2"],
        "KEY_A"
    );

    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &snapshot, |_| Ok("session"));
    assert!(fleet.status(Some(&a)).contains("driver_mode=vendor"));
    assert!(
        fleet.active[&a]
            .engine
            .status()
            .contains("profile=personal")
    );
    assert!(
        fleet.active[&a]
            .engine
            .status()
            .contains("group=navigation")
    );
    assert!(fleet.active[&a].engine.status().contains("dial=scroll"));
    assert!(fleet.active[&a].engine.status().contains("dial_ms=200"));
    assert!(
        fleet.active[&b]
            .engine
            .status()
            .contains("profile=personal")
    );

    for (control, expected_profile) in [
        ("K7", "work"),
        ("K7", "personal"),
        ("K9", "work"),
        ("K9", "personal"),
    ] {
        let (_, events) = fleet
            .active
            .get_mut(&a)
            .unwrap()
            .engine
            .activate(control, 1)
            .unwrap()
            .unwrap();
        assert!(events.is_empty());
        assert!(
            fleet.active[&a]
                .engine
                .status()
                .contains(&format!("profile={expected_profile}"))
        );
        assert!(
            fleet.active[&b]
                .engine
                .status()
                .contains("profile=personal")
        );
        assert_eq!(
            fleet.active[&a].engine.cfg.profiles[fleet.active[&a].engine.indices().0].groups[0]
                .buttons["K2"],
            "Ctrl+Shift+V"
        );
        assert!(
            fleet.active[&a]
                .engine
                .status()
                .contains("group=navigation")
        );
        assert!(fleet.active[&a].engine.status().contains("dial=scroll"));
        assert!(
            fleet
                .active
                .get_mut(&a)
                .unwrap()
                .engine
                .up(control)
                .is_empty()
        );
    }

    let (_, first_repeat_action) = fleet
        .active
        .get_mut(&a)
        .unwrap()
        .engine
        .activate("K2", 2)
        .unwrap()
        .unwrap();
    assert_eq!(
        first_repeat_action,
        [
            Event::Key(KeyCode::KEY_LEFTCTRL, true),
            Event::Key(KeyCode::KEY_LEFTSHIFT, true),
            Event::Key(KeyCode::KEY_V, true),
            Event::Key(KeyCode::KEY_V, false),
            Event::Key(KeyCode::KEY_LEFTSHIFT, false),
            Event::Key(KeyCode::KEY_LEFTCTRL, false),
        ]
    );
    assert_eq!(
        fleet
            .active
            .get_mut(&a)
            .unwrap()
            .engine
            .advance_time(300_002)
            .unwrap(),
        first_repeat_action
    );
    assert!(fleet.active.get_mut(&a).unwrap().engine.up("K2").is_empty());
    let (_, shared) = fleet
        .active
        .get_mut(&b)
        .unwrap()
        .engine
        .activate("K2", 2)
        .unwrap()
        .unwrap();
    assert_eq!(shared, [Event::Key(KeyCode::KEY_LEFTSHIFT, true)]);
    fleet.active.get_mut(&b).unwrap().engine.up("K2");

    // The device cycle and its Cycle Repeat timer remain effective in the
    // profile reached by profile.next.
    let (_, first_cycle_step) = fleet
        .active
        .get_mut(&a)
        .unwrap()
        .engine
        .activate("K8", 0)
        .unwrap()
        .unwrap();
    assert_eq!(
        first_cycle_step,
        [
            Event::Key(KeyCode::KEY_X, true),
            Event::Key(KeyCode::KEY_X, false)
        ]
    );
    assert_eq!(
        fleet
            .active
            .get_mut(&a)
            .unwrap()
            .engine
            .advance_time(450_000)
            .unwrap(),
        [
            Event::Key(KeyCode::KEY_Y, true),
            Event::Key(KeyCode::KEY_Y, false)
        ]
    );
    assert!(fleet.active.get_mut(&a).unwrap().engine.up("K8").is_empty());
    assert!(
        fleet
            .active
            .get_mut(&a)
            .unwrap()
            .engine
            .activate("K4", 500_000)
            .unwrap()
            .unwrap()
            .1
            .is_empty()
    );
    assert!(fleet.active.get_mut(&a).unwrap().engine.up("K4").is_empty());

    // Internal switching is runtime-only. An explicit device-targeted profile
    // selection must still restore the saved profile even if it is already
    // the saved value, and must preserve valid group/dial overrides.
    assert_eq!(cfg.devices.as_ref().unwrap()[0].profile, "personal");
    let (_, switch_back) = fleet
        .active
        .get_mut(&a)
        .unwrap()
        .engine
        .activate("K7", 600_000)
        .unwrap()
        .unwrap();
    assert!(switch_back.is_empty());
    assert!(fleet.active[&a].engine.status().contains("profile=work"));
    let selected_same = devices::target_edit(&cfg, &a, "profile", "personal").unwrap();
    assert_eq!(
        selected_same.devices.as_ref().unwrap()[0].group.as_deref(),
        Some("navigation")
    );
    assert_eq!(
        selected_same.devices.as_ref().unwrap()[0].dial.as_deref(),
        Some("scroll")
    );
    assert!(fleet.configure(&selected_same).is_empty());
    fleet.select(&a, "profile", "personal").unwrap();
    assert!(
        fleet.active[&a]
            .engine
            .status()
            .contains("profile=personal")
    );

    let selected_work = devices::target_edit(&selected_same, &a, "profile", "work").unwrap();
    assert_eq!(
        selected_work.devices.as_ref().unwrap()[0].group.as_deref(),
        Some("navigation")
    );
    assert_eq!(
        selected_work.devices.as_ref().unwrap()[0].dial.as_deref(),
        Some("scroll")
    );
    assert!(fleet.configure(&selected_work).is_empty());
    assert!(fleet.active[&a].engine.status().contains("profile=work"));
    assert!(
        fleet.active[&a]
            .engine
            .status()
            .contains("group=navigation")
    );
    assert!(fleet.active[&a].engine.status().contains("dial=scroll"));

    // Save/reload/reconnect initializes the saved selection and every device
    // override identically without changing the other active remote.
    let round_trip = Config::parse(&toml::to_string(&selected_work).unwrap()).unwrap();
    assert_eq!(
        fleet.reconcile(&round_trip, &snapshot, |_| Ok("replacement")),
        []
    );
    assert!(fleet.active[&a].engine.status().contains("profile=work"));
    assert_eq!(
        fleet.active[&a].engine.cfg.profiles[1].groups[0].buttons["K7"],
        "profile.next"
    );
    assert!(
        fleet.active[&a].engine.cfg.profiles[1].groups[0]
            .cycles
            .contains_key("K8")
    );
    assert_eq!(
        fleet.active[&a].engine.cfg.profiles[1].dial_reversal_ms,
        200
    );
    let source_b = fleet.active[&b].source;
    fleet.remove(&a);
    fleet.reconcile(&round_trip, &snapshot, |_| Ok("reconnected"));
    assert!(fleet.active[&a].engine.status().contains("profile=work"));
    assert!(fleet.active[&a].engine.status().contains("dial_ms=200"));
    assert_eq!(fleet.active[&b].source, source_b);
    assert!(
        fleet.active[&b]
            .engine
            .status()
            .contains("profile=personal")
    );
}

#[test]
fn device_profile_scopes_switch_independently_with_three_level_precedence() {
    let tree = Tree::new();
    managed_remote(&tree, "profile-a", "event1", "hidraw5", "profile-a");
    managed_remote(&tree, "profile-b", "event2", "hidraw6", "profile-b");
    let snapshot = tree.scan();
    let first = devices::id(&snapshot.devices[0]).unwrap();
    let second = devices::id(&snapshot.devices[1]).unwrap();
    let mut cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &first).unwrap();
    cfg = devices::edit(&cfg, &snapshot, "enable", &second).unwrap();
    let mut firefox = cfg.profiles[0].clone();
    firefox.name = "Firefox".into();
    firefox.groups[0]
        .buttons
        .insert("K1".into(), "KEY_A".into());
    cfg.profiles.push(firefox);
    let a = cfg
        .devices
        .as_mut()
        .unwrap()
        .iter_mut()
        .find(|device| device.id == first)
        .unwrap();
    a.profile_order = vec!["personal".into(), "Firefox".into()];
    a.bindings.insert("K1".into(), "KEY_Z".into());
    a.bindings.insert("K9".into(), "profile.next".into());
    a.bindings.insert("K10".into(), "profile.previous".into());
    let scoped = a.profile_overrides.entry("Firefox".into()).or_default();
    scoped.bindings.insert("K1".into(), "Ctrl+L".into());
    scoped.bindings.insert("K2".into(), "disabled".into());
    scoped
        .repeat
        .insert("K3".into(), afsun::config::RepeatPolicy::enabled(300, 100));
    scoped
        .cycles
        .insert("K4".into(), vec!["KEY_A".into(), "KEY_B".into()]);
    scoped.cycle_repeat.insert(
        "K4".into(),
        afsun::config::CycleRepeatPolicy::cycle(450, 125),
    );
    scoped.dial = Some("scroll".into());
    scoped.reversal_ms = Some(75);
    cfg.devices
        .as_mut()
        .unwrap()
        .iter_mut()
        .find(|device| device.id == second)
        .unwrap()
        .profile_order = vec!["personal".into()];
    cfg.validate().unwrap();

    let saved = cfg
        .devices
        .as_ref()
        .unwrap()
        .iter()
        .find(|device| device.id == first)
        .unwrap();
    let effective = saved.configuration(&cfg);
    assert_eq!(
        effective.device_profile_order.as_deref(),
        Some(["personal".into(), "Firefox".into()].as_slice())
    );
    let firefox = effective
        .profiles
        .iter()
        .find(|profile| profile.name == "Firefox")
        .unwrap();
    assert_eq!(firefox.groups[0].buttons["K1"], "Ctrl+L");
    assert_eq!(firefox.groups[0].buttons["K2"], "disabled");
    assert_eq!(firefox.groups[0].repeat["K3"].repeat_interval_ms, 100);
    assert_eq!(firefox.groups[0].cycles["K4"], ["KEY_A", "KEY_B"]);
    assert_eq!(
        firefox.groups[0].cycle_repeat["K4"].mode,
        afsun::config::CycleRepeatMode::Cycle
    );
    assert_eq!(firefox.mode, "scroll");
    assert_eq!(firefox.dial_reversal_ms, 75);
    let updated =
        devices::target_profile_setting_edit(&cfg, &first, "Firefox", "dial", "zoom").unwrap();
    assert_eq!(
        updated
            .devices
            .as_ref()
            .unwrap()
            .iter()
            .find(|device| device.id == first)
            .unwrap()
            .configuration(&updated)
            .profiles
            .iter()
            .find(|profile| profile.name == "Firefox")
            .unwrap()
            .mode,
        "zoom"
    );
    let updated =
        devices::target_profile_setting_edit(&updated, &first, "Firefox", "dial", "inherit")
            .unwrap();
    assert_eq!(
        updated
            .devices
            .as_ref()
            .unwrap()
            .iter()
            .find(|device| device.id == first)
            .unwrap()
            .configuration(&updated)
            .profiles
            .iter()
            .find(|profile| profile.name == "Firefox")
            .unwrap()
            .mode,
        "zoom"
    );

    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &snapshot, |_| Ok("session"));
    let source_a = fleet.active[&first].source;
    let source_b = fleet.active[&second].source;
    assert!(
        fleet
            .active
            .get_mut(&first)
            .unwrap()
            .engine
            .activate("K9", 1)
            .unwrap()
            .unwrap()
            .1
            .is_empty()
    );
    fleet.active.get_mut(&first).unwrap().engine.up("K9");
    assert!(
        fleet.active[&first]
            .engine
            .status()
            .contains("profile=Firefox")
    );
    assert_eq!(
        fleet.active[&second].engine.names("profile").unwrap(),
        ["personal"]
    );
    assert!(
        fleet.active[&second]
            .engine
            .status()
            .contains("profile=personal")
    );
    let (_, binding) = fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K1", 2)
        .unwrap()
        .unwrap();
    assert_eq!(
        binding,
        [
            Event::Key(KeyCode::KEY_LEFTCTRL, true),
            Event::Key(KeyCode::KEY_L, true)
        ]
    );
    fleet.active.get_mut(&first).unwrap().engine.up("K1");
    assert!(
        fleet
            .active
            .get_mut(&first)
            .unwrap()
            .engine
            .activate("K2", 3)
            .unwrap()
            .unwrap()
            .1
            .is_empty()
    );
    fleet.active.get_mut(&first).unwrap().engine.up("K2");
    let (_, first_cycle_action) = fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K4", 4)
        .unwrap()
        .unwrap();
    assert_eq!(
        first_cycle_action,
        [
            Event::Key(KeyCode::KEY_A, true),
            Event::Key(KeyCode::KEY_A, false)
        ]
    );
    fleet.active.get_mut(&first).unwrap().engine.up("K4");
    let (_, second_cycle_action) = fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K4", 5)
        .unwrap()
        .unwrap();
    assert_eq!(
        second_cycle_action,
        [
            Event::Key(KeyCode::KEY_B, true),
            Event::Key(KeyCode::KEY_B, false)
        ]
    );
    fleet.active.get_mut(&first).unwrap().engine.up("K4");
    let (_, held_action) = fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K1", 6)
        .unwrap()
        .unwrap();
    assert_eq!(
        held_action,
        [
            Event::Key(KeyCode::KEY_LEFTCTRL, true),
            Event::Key(KeyCode::KEY_L, true)
        ]
    );
    let (_, profile_switch_release) = fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K10", 7)
        .unwrap()
        .unwrap();
    assert_eq!(
        profile_switch_release,
        [
            Event::Key(KeyCode::KEY_L, false),
            Event::Key(KeyCode::KEY_LEFTCTRL, false)
        ]
    );
    fleet.active.get_mut(&first).unwrap().engine.up("K1");
    assert!(
        fleet.active[&first]
            .engine
            .status()
            .contains("profile=personal")
    );
    fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K9", 8)
        .unwrap();
    assert!(
        fleet.active[&first]
            .engine
            .status()
            .contains("profile=Firefox")
    );
    assert!(
        fleet
            .active
            .get_mut(&first)
            .unwrap()
            .engine
            .activate("K10", 9)
            .unwrap()
            .unwrap()
            .1
            .is_empty()
    );
    fleet.active.get_mut(&first).unwrap().engine.up("K10");
    assert!(
        fleet.active[&first]
            .engine
            .status()
            .contains("profile=personal")
    );
    let (_, personal_binding) = fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K1", 5)
        .unwrap()
        .unwrap();
    assert_eq!(personal_binding, [Event::Key(KeyCode::KEY_Z, true)]);
    fleet.active.get_mut(&first).unwrap().engine.up("K1");
    assert_eq!(fleet.active[&first].source, source_a);
    assert_eq!(fleet.active[&second].source, source_b);
    assert!(
        fleet.active[&second]
            .engine
            .status()
            .contains("profile=personal")
    );

    let path =
        std::env::temp_dir().join(format!("afsun-profile-scopes-{}.toml", std::process::id()));
    cfg.save(&path).unwrap();
    let loaded = Config::load(&path).unwrap();
    assert_eq!(
        loaded
            .devices
            .as_ref()
            .unwrap()
            .iter()
            .find(|device| device.id == first)
            .unwrap()
            .profile_order,
        ["personal", "Firefox"]
    );
    assert_eq!(
        loaded
            .devices
            .as_ref()
            .unwrap()
            .iter()
            .find(|device| device.id == first)
            .unwrap()
            .profile_overrides["Firefox"]
            .bindings["K1"],
        "Ctrl+L"
    );
    let inherited =
        devices::target_profile_binding_edit(&loaded, &first, "Firefox", "K1", None).unwrap();
    let effective = inherited
        .devices
        .as_ref()
        .unwrap()
        .iter()
        .find(|device| device.id == first)
        .unwrap()
        .configuration(&inherited);
    assert_eq!(
        effective
            .profiles
            .iter()
            .find(|profile| profile.name == "Firefox")
            .unwrap()
            .groups[0]
            .buttons["K1"],
        "KEY_Z"
    );
    let _ = std::fs::remove_file(path);
}

#[test]
fn dial_device_profile_bindings_persist_and_follow_the_selected_mode() {
    let tree = Tree::new();
    managed_remote(&tree, "dial-bind", "event1", "hidraw5", "dial-bind");
    let snapshot = tree.scan();
    let id = devices::id(&snapshot.devices[0]).unwrap();
    let mut cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &id).unwrap();
    let mut test = cfg.profiles[0].clone();
    test.name = "test".into();
    cfg.profiles.push(test);
    let saved = cfg
        .devices
        .as_mut()
        .unwrap()
        .iter_mut()
        .find(|device| device.id == id)
        .unwrap();
    saved.profile_order = vec!["personal".into(), "test".into()];

    cfg = devices::target_binding_repeat_edit(&cfg, &id, "+", "KEY_C", None)
        .expect("global clockwise binding should validate");
    cfg = devices::target_binding_repeat_edit(&cfg, &id, "-", "KEY_D", None)
        .expect("global counterclockwise binding should validate");
    cfg = devices::target_profile_binding_edit(&cfg, &id, "test", "+", Some("KEY_A"))
        .expect("clockwise device-profile binding should validate");
    cfg = devices::target_profile_binding_edit(&cfg, &id, "test", "-", Some("KEY_B"))
        .expect("counterclockwise device-profile binding should validate");

    let path = std::env::temp_dir().join(format!(
        "afsun-dial-profile-binding-{}-{}.toml",
        std::process::id(),
        id
    ));
    cfg.save(&path).unwrap();
    let cfg = Config::load(&path).unwrap();
    let _ = std::fs::remove_file(path);
    let saved = cfg
        .devices
        .as_ref()
        .unwrap()
        .iter()
        .find(|device| device.id == id)
        .unwrap();
    assert_eq!(saved.profile_overrides["test"].bindings["+"], "KEY_A");
    assert_eq!(saved.profile_overrides["test"].bindings["-"], "KEY_B");
    assert_eq!(saved.bindings["+"], "KEY_C");
    assert_eq!(saved.bindings["-"], "KEY_D");

    let effective = saved.configuration(&cfg);
    effective.validate().unwrap();
    let mut engine = afsun::engine::Engine::new(effective);
    engine.select("profile", "test").unwrap();
    assert_eq!(
        engine.press("+", 10_000).unwrap(),
        [
            Event::Key(KeyCode::KEY_A, true),
            Event::Key(KeyCode::KEY_A, false)
        ]
    );
    assert_eq!(
        engine.press("-", 30_000).unwrap(),
        [
            Event::Key(KeyCode::KEY_B, true),
            Event::Key(KeyCode::KEY_B, false)
        ]
    );

    engine.select("dial", "zoom").unwrap();
    assert_eq!(
        engine.press("+", 50_000).unwrap(),
        [
            Event::Key(KeyCode::KEY_A, true),
            Event::Key(KeyCode::KEY_A, false)
        ]
    );
    assert_eq!(
        engine.press("-", 70_000).unwrap(),
        [
            Event::Key(KeyCode::KEY_B, true),
            Event::Key(KeyCode::KEY_B, false)
        ]
    );
    engine.select("profile", "personal").unwrap();
    assert_eq!(
        engine.press("+", 90_000).unwrap(),
        [
            Event::Key(KeyCode::KEY_C, true),
            Event::Key(KeyCode::KEY_C, false)
        ]
    );
    assert_eq!(
        engine.press("-", 110_000).unwrap(),
        [
            Event::Key(KeyCode::KEY_D, true),
            Event::Key(KeyCode::KEY_D, false)
        ]
    );
}

fn typing_speed_fixture() -> (Tree, String, afsun::config::Config) {
    let tree = Tree::new();
    managed_remote(&tree, "typing-speed", "event1", "hidraw5", "typing-speed");
    let id = afsun::devices::id(&tree.scan().devices[0]).unwrap();
    let mut cfg = afsun::devices::edit(
        &afsun::config::Config::initial().unwrap(),
        &tree.scan(),
        "enable",
        &id,
    )
    .unwrap();
    let mut work = cfg.profiles[0].clone();
    work.name = "work".into();
    cfg.profiles.push(work);
    let saved = cfg
        .devices
        .as_mut()
        .unwrap()
        .iter_mut()
        .find(|device| device.id == id)
        .unwrap();
    saved.profile_order = vec!["personal".into(), "work".into()];
    (tree, id, cfg)
}

#[test]
fn typing_speed_mode_creation_is_profile_scoped_idempotent_and_preserves_bindings() {
    let (_tree, id, mut cfg) = typing_speed_fixture();
    let original_personal = cfg.profiles[0].modes.clone();
    let saved = cfg
        .devices
        .as_mut()
        .unwrap()
        .iter_mut()
        .find(|d| d.id == id)
        .unwrap();
    saved.bindings.insert("+".into(), "KEY_A".into());
    saved.bindings.insert("K1".into(), "KEY_X".into());
    saved
        .profile_overrides
        .entry("work".into())
        .or_default()
        .bindings
        .insert("-".into(), "KEY_B".into());

    let (created, changed) =
        afsun::devices::target_profile_typing_speed_mode(&cfg, &id, "work").unwrap();
    assert!(changed);
    assert!(created.profiles[0].modes == original_personal);
    let work = created
        .profiles
        .iter()
        .find(|profile| profile.name == "work")
        .unwrap();
    let mode = work
        .modes
        .iter()
        .find(|mode| mode.name == "typing-speed")
        .unwrap();
    assert_eq!(mode.clockwise, "stream.speed_up");
    assert_eq!(mode.counterclockwise, "stream.speed_down");
    let saved = created
        .devices
        .as_ref()
        .unwrap()
        .iter()
        .find(|d| d.id == id)
        .unwrap();
    assert_eq!(saved.bindings["+"], "KEY_A");
    assert_eq!(saved.bindings["K1"], "KEY_X");
    assert_eq!(saved.profile_overrides["work"].bindings["-"], "KEY_B");

    let (again, changed) =
        afsun::devices::target_profile_typing_speed_mode(&created, &id, "work").unwrap();
    assert!(!changed);
    assert!(again == created);
}

#[test]
fn customized_typing_speed_mode_is_never_overwritten() {
    let (_tree, id, mut cfg) = typing_speed_fixture();
    let work = cfg
        .profiles
        .iter_mut()
        .find(|profile| profile.name == "work")
        .unwrap();
    work.modes.push(afsun::config::Mode {
        name: "typing-speed".into(),
        clockwise: "KEY_Q".into(),
        counterclockwise: "KEY_W".into(),
    });
    let before = cfg.clone();
    let error = afsun::devices::target_profile_typing_speed_mode(&cfg, &id, "work")
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("customized actions"));
    assert!(cfg == before);
    let mode = cfg
        .profiles
        .iter()
        .find(|profile| profile.name == "work")
        .unwrap()
        .modes
        .iter()
        .find(|mode| mode.name == "typing-speed")
        .unwrap();
    assert_eq!(mode.clockwise, "KEY_Q");
    assert_eq!(mode.counterclockwise, "KEY_W");
}

#[test]
fn inference_tolerance_mode_is_profile_scoped_and_preserves_typing_speed() {
    let (tree, id, cfg) = typing_speed_fixture();
    let (speed_cfg, _) =
        afsun::devices::target_profile_typing_speed_mode(&cfg, &id, "work").unwrap();
    let (created, changed) =
        afsun::devices::target_profile_inference_tolerance_mode(&speed_cfg, &id, "work").unwrap();
    assert!(changed);
    let work = created
        .profiles
        .iter()
        .find(|profile| profile.name == "work")
        .unwrap();
    let tolerance = work
        .modes
        .iter()
        .find(|mode| mode.name == "inference-tolerance")
        .unwrap();
    assert_eq!(tolerance.clockwise, "stream.tolerance_up");
    assert_eq!(tolerance.counterclockwise, "stream.tolerance_down");
    assert!(
        work.modes
            .iter()
            .any(|mode| mode.name == "typing-speed" && mode.clockwise == "stream.speed_up")
    );
    assert_eq!(created.streaming, speed_cfg.streaming);
    let (again, changed) =
        afsun::devices::target_profile_inference_tolerance_mode(&created, &id, "work").unwrap();
    assert!(!changed);
    assert!(again == created);

    let path = tree.0.join("config.toml");
    speed_cfg.save(&path).unwrap();
    let (_, changes) = afsun::devices::command_at(
        &speed_cfg,
        &["profile-inference-dial-create", &id, "work"],
        &path,
        &tree.0,
    )
    .unwrap();
    let dispatched = changes.unwrap();
    assert!(dispatched == created);
}

#[test]
fn manual_inference_mode_is_profile_scoped_with_one_unbound_direction() {
    let (tree, id, cfg) = typing_speed_fixture();
    let (created, added) =
        afsun::devices::target_profile_manual_inference_mode(&cfg, &id, "work").unwrap();
    assert!(added);
    let mode = created
        .profiles
        .iter()
        .find(|p| p.name == "work")
        .unwrap()
        .modes
        .iter()
        .find(|m| m.name == "manual-inference")
        .unwrap();
    assert_eq!(mode.clockwise, "stream.token_step");
    assert_eq!(mode.counterclockwise, "disabled");
    let (again, added) =
        afsun::devices::target_profile_manual_inference_mode(&created, &id, "work").unwrap();
    assert!(!added);
    assert_eq!(
        again.profiles[1].modes.len(),
        created.profiles[1].modes.len()
    );
    drop(tree);
}

#[test]
fn managed_typing_speed_command_selects_mode_and_cycles_with_profile_modes() {
    let (tree, id, cfg) = typing_speed_fixture();
    let path = tree.0.join("config.toml");
    cfg.save(&path).unwrap();
    let (_, changes) =
        afsun::devices::command_at(&cfg, &["profile-dial-create", &id, "work"], &path, &tree.0)
            .unwrap();
    let cfg = changes.unwrap();
    let (message, changes) = afsun::devices::command_at(
        &cfg,
        &["profile-setting", &id, "work", "dial", "typing-speed"],
        &path,
        &tree.0,
    )
    .unwrap();
    assert!(message.contains("dial setting"));
    let cfg = changes.unwrap();
    let saved = cfg
        .devices
        .as_ref()
        .unwrap()
        .iter()
        .find(|device| device.id == id)
        .unwrap();
    assert_eq!(
        saved.profile_overrides["work"].dial.as_deref(),
        Some("typing-speed")
    );
    let mut engine = afsun::engine::Engine::new(saved.configuration(&cfg));
    engine.select("profile", "work").unwrap();
    assert!(
        engine
            .names("dial")
            .unwrap()
            .iter()
            .any(|name| name == "typing-speed")
    );
    assert!(engine.status().contains("dial=typing-speed"));
    engine.press("DIAL_PRESS", 10).unwrap();
    assert!(engine.status().contains("dial=zoom"));
}

#[test]
fn shared_dial_bindings_update_modes_without_becoming_group_buttons() {
    let mut cfg = Config::initial().unwrap();
    let active_mode = cfg.profiles[0].mode.clone();
    let original_modes = cfg.profiles[0].modes.clone();
    cfg = devices::target_shared_binding_repeat_edit(
        &cfg,
        "personal",
        "drawing",
        "+",
        Some("KEY_A"),
        None,
    )
    .expect("shared dial binding should target mode actions");
    cfg = devices::target_shared_binding_repeat_edit(
        &cfg,
        "personal",
        "drawing",
        "-",
        Some("KEY_B"),
        None,
    )
    .expect("shared reverse dial binding should target mode actions");
    let profile = &cfg.profiles[0];
    assert!(!profile.groups[0].buttons.contains_key("+"));
    assert!(!profile.groups[0].buttons.contains_key("-"));
    for mode in &profile.modes {
        if mode.name == active_mode {
            assert_eq!(mode.clockwise, "KEY_A");
            assert_eq!(mode.counterclockwise, "KEY_B");
        } else {
            let original = original_modes
                .iter()
                .find(|original| original.name == mode.name)
                .unwrap();
            assert_eq!(mode.clockwise, original.clockwise);
            assert_eq!(mode.counterclockwise, original.counterclockwise);
        }
    }

    let mut engine = afsun::engine::Engine::new(cfg);
    assert_eq!(
        engine.press("+", 10_000).unwrap(),
        [
            Event::Key(KeyCode::KEY_A, true),
            Event::Key(KeyCode::KEY_A, false)
        ]
    );
    assert_eq!(
        engine.press("-", 30_000).unwrap(),
        [
            Event::Key(KeyCode::KEY_B, true),
            Event::Key(KeyCode::KEY_B, false)
        ]
    );
}

#[test]
fn dial_binding_scopes_reject_controls_on_devices_without_a_dial() {
    let tree = Tree::new();
    keyboard(&tree, "plain-keyboard", "event1", "plain-keyboard");
    let snapshot = tree.scan();
    let id = devices::id(&snapshot.devices[0]).unwrap();
    let cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &id).unwrap();
    assert!(devices::target_binding_repeat_edit(&cfg, &id, "+", "KEY_A", None).is_err());
    assert!(
        devices::target_profile_binding_edit(&cfg, &id, "personal", "-", Some("KEY_B")).is_err()
    );
    assert!(
        devices::target_shared_binding_repeat_edit(
            &cfg,
            "personal",
            "drawing",
            "+",
            Some("KEY_A"),
            None,
        )
        .is_err()
    );
}

#[test]
fn editing_viewed_profile_does_not_change_other_profile_runtime_and_survives_reconnect() {
    let tree = Tree::new();
    managed_remote(
        &tree,
        "profile-editor-a",
        "event1",
        "hidraw5",
        "profile-editor-a",
    );
    managed_remote(
        &tree,
        "profile-editor-b",
        "event2",
        "hidraw6",
        "profile-editor-b",
    );
    let snapshot = tree.scan();
    let first = devices::id(&snapshot.devices[0]).unwrap();
    let second = devices::id(&snapshot.devices[1]).unwrap();
    let mut cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &first).unwrap();
    cfg = devices::edit(&cfg, &snapshot, "enable", &second).unwrap();
    cfg.profiles[0].groups[0]
        .buttons
        .insert("K1".into(), "Ctrl+P".into());
    let mut firefox = cfg.profiles[0].clone();
    firefox.name = "Firefox".into();
    firefox.groups[0]
        .buttons
        .insert("K1".into(), "Ctrl+W".into());
    cfg.profiles.push(firefox);
    let first_saved = cfg
        .devices
        .as_mut()
        .unwrap()
        .iter_mut()
        .find(|saved| saved.id == first)
        .unwrap();
    first_saved.profile_order = vec!["personal".into(), "Firefox".into()];
    first_saved.bindings.insert("K1".into(), "Ctrl+L".into());
    first_saved
        .bindings
        .insert("K9".into(), "profile.next".into());
    first_saved
        .bindings
        .insert("K10".into(), "profile.previous".into());
    cfg.devices
        .as_mut()
        .unwrap()
        .iter_mut()
        .find(|saved| saved.id == second)
        .unwrap()
        .profile_order = vec!["personal".into()];
    cfg.validate().unwrap();

    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &snapshot, |_| Ok("session"));
    let first_source = fleet.active[&first].source;
    let second_source = fleet.active[&second].source;
    let (_, terminal_before) = fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K1", 1)
        .unwrap()
        .unwrap();
    assert_eq!(
        terminal_before,
        [
            Event::Key(KeyCode::KEY_LEFTCTRL, true),
            Event::Key(KeyCode::KEY_L, true)
        ]
    );
    fleet.active.get_mut(&first).unwrap().engine.up("K1");

    // Editing an inherited global action in Firefox must create only a
    // Firefox device-profile override, even while Terminal is active.
    let edited =
        devices::target_profile_binding_edit(&cfg, &first, "Firefox", "K1", Some("Ctrl+T"))
            .unwrap();
    let first_saved = edited
        .devices
        .as_ref()
        .unwrap()
        .iter()
        .find(|saved| saved.id == first)
        .unwrap();
    assert_eq!(first_saved.bindings["K1"], "Ctrl+L");
    assert!(
        first_saved
            .profile_overrides
            .get("personal")
            .is_none_or(|override_| !override_.bindings.contains_key("K1"))
    );
    assert_eq!(
        first_saved.profile_overrides["Firefox"].bindings["K1"],
        "Ctrl+T"
    );
    assert!(fleet.configure(&edited).is_empty());
    assert_eq!(fleet.active[&first].source, first_source);
    assert_eq!(fleet.active[&second].source, second_source);
    assert!(
        fleet.active[&first]
            .engine
            .status()
            .contains("profile=personal")
    );
    let (_, terminal_after_edit) = fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K1", 2)
        .unwrap()
        .unwrap();
    assert_eq!(
        terminal_after_edit,
        [
            Event::Key(KeyCode::KEY_LEFTCTRL, true),
            Event::Key(KeyCode::KEY_L, true)
        ]
    );
    fleet.active.get_mut(&first).unwrap().engine.up("K1");

    fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K9", 3)
        .unwrap();
    fleet.active.get_mut(&first).unwrap().engine.up("K9");
    assert!(
        fleet.active[&first]
            .engine
            .status()
            .contains("profile=Firefox")
    );
    let (_, firefox_output) = fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K1", 4)
        .unwrap()
        .unwrap();
    assert_eq!(
        firefox_output,
        [
            Event::Key(KeyCode::KEY_LEFTCTRL, true),
            Event::Key(KeyCode::KEY_T, true)
        ]
    );
    fleet.active.get_mut(&first).unwrap().engine.up("K1");

    let changed_again =
        devices::target_profile_binding_edit(&edited, &first, "Firefox", "K1", Some("Ctrl+Alt+T"))
            .unwrap();
    fleet.configure(&changed_again);
    let (_, active_firefox) = fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K1", 5)
        .unwrap()
        .unwrap();
    assert_eq!(
        active_firefox,
        [
            Event::Key(KeyCode::KEY_LEFTCTRL, true),
            Event::Key(KeyCode::KEY_LEFTALT, true),
            Event::Key(KeyCode::KEY_T, true)
        ]
    );
    fleet.active.get_mut(&first).unwrap().engine.up("K1");

    fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K10", 6)
        .unwrap();
    fleet.active.get_mut(&first).unwrap().engine.up("K10");
    assert!(
        fleet.active[&first]
            .engine
            .status()
            .contains("profile=personal")
    );
    let (_, terminal_restored) = fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K1", 7)
        .unwrap()
        .unwrap();
    assert_eq!(
        terminal_restored,
        [
            Event::Key(KeyCode::KEY_LEFTCTRL, true),
            Event::Key(KeyCode::KEY_L, true)
        ]
    );
    fleet.active.get_mut(&first).unwrap().engine.up("K1");
    assert!(
        fleet.active[&second]
            .engine
            .status()
            .contains("profile=personal")
    );
    let (_, other_device) = fleet
        .active
        .get_mut(&second)
        .unwrap()
        .engine
        .activate("K1", 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        other_device,
        [
            Event::Key(KeyCode::KEY_LEFTCTRL, true),
            Event::Key(KeyCode::KEY_P, true)
        ]
    );
    fleet.active.get_mut(&second).unwrap().engine.up("K1");

    // Removing only the Firefox override restores its global device binding.
    let inherited =
        devices::target_profile_binding_edit(&changed_again, &first, "Firefox", "K1", None)
            .unwrap();
    let saved = inherited
        .devices
        .as_ref()
        .unwrap()
        .iter()
        .find(|saved| saved.id == first)
        .unwrap();
    assert_eq!(
        saved
            .configuration(&inherited)
            .profiles
            .iter()
            .find(|profile| profile.name == "Firefox")
            .unwrap()
            .groups[0]
            .buttons["K1"],
        "Ctrl+L"
    );

    let selected = devices::target_edit(&changed_again, &first, "profile", "Firefox").unwrap();
    let path =
        std::env::temp_dir().join(format!("afsun-profile-editor-{}.toml", std::process::id()));
    selected.save(&path).unwrap();
    let loaded = Config::load(&path).unwrap();
    let saved = loaded
        .devices
        .as_ref()
        .unwrap()
        .iter()
        .find(|saved| saved.id == first)
        .unwrap();
    assert_eq!(saved.profile, "Firefox");
    assert_eq!(
        saved.profile_overrides["Firefox"].bindings["K1"],
        "Ctrl+Alt+T"
    );
    fleet.stop();
    fleet.reconcile(&loaded, &snapshot, |_| Ok("new-session"));
    assert!(
        fleet.active[&first]
            .engine
            .status()
            .contains("profile=Firefox")
    );
    let (_, after_reconnect) = fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K1", 9)
        .unwrap()
        .unwrap();
    assert_eq!(
        after_reconnect,
        [
            Event::Key(KeyCode::KEY_LEFTCTRL, true),
            Event::Key(KeyCode::KEY_LEFTALT, true),
            Event::Key(KeyCode::KEY_T, true)
        ]
    );
    let _ = fs::remove_file(path);
}

#[test]
fn macros_resolve_profile_device_and_shared_scopes_without_cross_device_leakage() {
    use afsun::config::{MacroDefinition, MacroStep};
    let tree = Tree::new();
    managed_remote(&tree, "macro-scope-a", "event1", "hidraw5", "macro-scope-a");
    managed_remote(&tree, "macro-scope-b", "event2", "hidraw6", "macro-scope-b");
    let snapshot = tree.scan();
    let first = devices::id(&snapshot.devices[0]).unwrap();
    let second = devices::id(&snapshot.devices[1]).unwrap();
    let mut cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &first).unwrap();
    cfg = devices::edit(&cfg, &snapshot, "enable", &second).unwrap();
    let mut firefox = cfg.profiles[0].clone();
    firefox.name = "Firefox".into();
    cfg.profiles.push(firefox);
    for saved in cfg.devices.as_mut().unwrap() {
        saved.profile_order = vec!["personal".into(), "Firefox".into()];
    }
    let definition = |action: &str| MacroDefinition {
        default_interval_ms: 10,
        steps: vec![MacroStep::Action {
            action: action.into(),
        }],
    };
    let (cfg, _) = devices::target_macro_edit(
        &cfg,
        "shared",
        "",
        "personal",
        "drawing",
        "K1",
        &["replace", "10", "action:A"],
    )
    .unwrap();
    let (next, _) = devices::target_macro_edit(
        &cfg,
        "device",
        &first,
        "",
        "",
        "K1",
        &["replace", "10", "action:B"],
    )
    .unwrap();
    let (next, _) = devices::target_macro_edit(
        &next,
        "profile",
        &first,
        "Firefox",
        "",
        "K1",
        &["replace", "10", "action:C"],
    )
    .unwrap();
    next.validate().unwrap();

    let saved_first = next
        .devices
        .as_ref()
        .unwrap()
        .iter()
        .find(|saved| saved.id == first)
        .unwrap();
    let saved_second = next
        .devices
        .as_ref()
        .unwrap()
        .iter()
        .find(|saved| saved.id == second)
        .unwrap();
    let first_effective = saved_first.configuration(&next);
    let second_effective = saved_second.configuration(&next);
    assert_eq!(
        first_effective.profiles[0].groups[0].macros["K1"],
        definition("B")
    );
    assert_eq!(
        first_effective
            .profiles
            .iter()
            .find(|profile| profile.name == "Firefox")
            .unwrap()
            .groups[0]
            .macros["K1"],
        definition("C")
    );
    assert_eq!(
        second_effective.profiles[0].groups[0].macros["K1"],
        definition("A")
    );

    let mut first_engine = afsun::engine::Engine::new(first_effective);
    let mut second_engine = afsun::engine::Engine::new(second_effective);
    let (_, personal) = first_engine.activate("K1", 0).unwrap().unwrap();
    assert_eq!(
        personal,
        [
            afsun::engine::Event::Key(evdev::KeyCode::KEY_B, true),
            afsun::engine::Event::Key(evdev::KeyCode::KEY_B, false)
        ]
    );
    first_engine.up("K1");
    first_engine.select("profile", "Firefox").unwrap();
    let (_, firefox) = first_engine.activate("K1", 1).unwrap().unwrap();
    assert_eq!(
        firefox,
        [
            afsun::engine::Event::Key(evdev::KeyCode::KEY_C, true),
            afsun::engine::Event::Key(evdev::KeyCode::KEY_C, false)
        ]
    );
    let (_, other_device) = second_engine.activate("K1", 0).unwrap().unwrap();
    assert_eq!(
        other_device,
        [
            afsun::engine::Event::Key(evdev::KeyCode::KEY_A, true),
            afsun::engine::Event::Key(evdev::KeyCode::KEY_A, false)
        ]
    );

    let (inherited, _) =
        devices::target_macro_edit(&next, "profile", &first, "Firefox", "", "K1", &["inherit"])
            .unwrap();
    let effective = inherited
        .devices
        .as_ref()
        .unwrap()
        .iter()
        .find(|saved| saved.id == first)
        .unwrap()
        .configuration(&inherited);
    assert_eq!(
        effective
            .profiles
            .iter()
            .find(|profile| profile.name == "Firefox")
            .unwrap()
            .groups[0]
            .macros["K1"],
        definition("B")
    );
}

#[test]
fn macro_cli_percent_decodes_text_and_persists_the_complete_sequence() {
    let tree = Tree::new();
    managed_remote(&tree, "macro-cli", "event1", "hidraw5", "macro-cli");
    let snapshot = tree.scan();
    let id = devices::id(&snapshot.devices[0]).unwrap();
    let cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &id).unwrap();
    let path = tree.0.join("config.toml");
    cfg.save(&path).unwrap();
    let (message, updated) = devices::command_at(
        &cfg,
        &[
            "macro",
            &id,
            "K1",
            "replace",
            "30",
            "text:clear%20old",
            "delay:100",
            "action:Enter",
        ],
        &path,
        &tree.0,
    )
    .unwrap();
    assert!(message.contains("saved macro"));
    let loaded = Config::load(&path).unwrap();
    let saved = loaded
        .devices
        .as_ref()
        .unwrap()
        .iter()
        .find(|saved| saved.id == id)
        .unwrap();
    let definition = &saved.macros["K1"];
    assert_eq!(definition.default_interval_ms, 30);
    assert_eq!(
        definition.steps,
        [
            afsun::config::MacroStep::Text {
                text: "clear old".into()
            },
            afsun::config::MacroStep::Delay { delay_ms: 100 },
            afsun::config::MacroStep::Action {
                action: "Enter".into()
            }
        ]
    );
    assert!(updated.is_some());
    let loaded = Config::load(&path).unwrap();
    let (shared_message, _) = devices::command_at(
        &loaded,
        &[
            "shared-macro",
            "personal",
            "drawing",
            "K2",
            "replace",
            "30",
            "action:Space",
        ],
        &path,
        &tree.0,
    )
    .unwrap();
    assert!(shared_message.contains("saved macro"));
    let shared_saved = Config::load(&path).unwrap();
    assert_eq!(
        shared_saved.profiles[0].groups[0].macros["K2"].steps,
        [afsun::config::MacroStep::Action {
            action: "Space".into()
        }]
    );
}

#[test]
fn profile_binding_edit_while_another_profile_is_active_stays_device_local() {
    let tree = Tree::new();
    managed_remote(
        &tree,
        "profile-edit-a",
        "event1",
        "hidraw5",
        "profile-edit-a",
    );
    managed_remote(
        &tree,
        "profile-edit-b",
        "event2",
        "hidraw6",
        "profile-edit-b",
    );
    let snapshot = tree.scan();
    let first = devices::id(&snapshot.devices[0]).unwrap();
    let second = devices::id(&snapshot.devices[1]).unwrap();
    let mut cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &first).unwrap();
    cfg = devices::edit(&cfg, &snapshot, "enable", &second).unwrap();
    cfg.profiles[0].groups[0]
        .buttons
        .insert("K1".into(), "Ctrl+P".into());
    let mut firefox = cfg.profiles[0].clone();
    firefox.name = "Firefox".into();
    firefox.groups[0]
        .buttons
        .insert("K1".into(), "Ctrl+W".into());
    cfg.profiles.push(firefox);
    let first_saved = cfg
        .devices
        .as_mut()
        .unwrap()
        .iter_mut()
        .find(|saved| saved.id == first)
        .unwrap();
    first_saved.profile_order = vec!["personal".into(), "Firefox".into()];
    first_saved.bindings.insert("K1".into(), "Ctrl+L".into());
    first_saved
        .bindings
        .insert("K9".into(), "profile.next".into());
    first_saved
        .bindings
        .insert("K10".into(), "profile.previous".into());
    cfg.devices
        .as_mut()
        .unwrap()
        .iter_mut()
        .find(|saved| saved.id == second)
        .unwrap()
        .profile_order = vec!["personal".into()];
    cfg.validate().unwrap();

    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &snapshot, |_| Ok("session"));
    let first_source = fleet.active[&first].source;
    let second_source = fleet.active[&second].source;
    let (_, terminal_before) = fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K1", 1)
        .unwrap()
        .unwrap();
    assert_eq!(
        terminal_before,
        [
            Event::Key(KeyCode::KEY_LEFTCTRL, true),
            Event::Key(KeyCode::KEY_L, true)
        ]
    );
    let release = fleet.active.get_mut(&first).unwrap().engine.up("K1");
    fleet.owners.merge(&first, release);

    // This is the command the profile Binding Browser must issue by default,
    // even though K1 currently inherits a global device binding.
    let edited =
        devices::target_profile_binding_edit(&cfg, &first, "Firefox", "K1", Some("Ctrl+T"))
            .unwrap();
    assert_eq!(
        edited
            .devices
            .as_ref()
            .unwrap()
            .iter()
            .find(|saved| saved.id == first)
            .unwrap()
            .bindings["K1"],
        "Ctrl+L"
    );
    let first_saved = edited
        .devices
        .as_ref()
        .unwrap()
        .iter()
        .find(|saved| saved.id == first)
        .unwrap();
    assert!(
        first_saved
            .profile_overrides
            .get("personal")
            .is_none_or(|override_| !override_.bindings.contains_key("K1"))
    );
    assert_eq!(
        edited
            .devices
            .as_ref()
            .unwrap()
            .iter()
            .find(|saved| saved.id == first)
            .unwrap()
            .profile_overrides["Firefox"]
            .bindings["K1"],
        "Ctrl+T"
    );

    assert!(fleet.configure(&edited).is_empty());
    assert_eq!(fleet.active[&first].source, first_source);
    assert_eq!(fleet.active[&second].source, second_source);
    assert!(
        fleet.active[&first]
            .engine
            .status()
            .contains("profile=personal")
    );
    let (_, terminal_after_edit) = fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K1", 2)
        .unwrap()
        .unwrap();
    assert_eq!(
        terminal_after_edit,
        [
            Event::Key(KeyCode::KEY_LEFTCTRL, true),
            Event::Key(KeyCode::KEY_L, true)
        ]
    );
    fleet.active.get_mut(&first).unwrap().engine.up("K1");

    fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K9", 3)
        .unwrap();
    fleet.active.get_mut(&first).unwrap().engine.up("K9");
    assert!(
        fleet.active[&first]
            .engine
            .status()
            .contains("profile=Firefox")
    );
    let (_, firefox_output) = fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K1", 4)
        .unwrap()
        .unwrap();
    assert_eq!(
        firefox_output,
        [
            Event::Key(KeyCode::KEY_LEFTCTRL, true),
            Event::Key(KeyCode::KEY_T, true)
        ]
    );
    fleet.active.get_mut(&first).unwrap().engine.up("K1");

    let changed_again =
        devices::target_profile_binding_edit(&edited, &first, "Firefox", "K1", Some("Ctrl+Alt+T"))
            .unwrap();
    fleet.configure(&changed_again);
    let (_, live_firefox) = fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K1", 5)
        .unwrap()
        .unwrap();
    assert_eq!(
        live_firefox,
        [
            Event::Key(KeyCode::KEY_LEFTCTRL, true),
            Event::Key(KeyCode::KEY_LEFTALT, true),
            Event::Key(KeyCode::KEY_T, true)
        ]
    );
    fleet.active.get_mut(&first).unwrap().engine.up("K1");

    fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K10", 6)
        .unwrap();
    fleet.active.get_mut(&first).unwrap().engine.up("K10");
    assert!(
        fleet.active[&first]
            .engine
            .status()
            .contains("profile=personal")
    );
    let (_, terminal_restored) = fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K1", 7)
        .unwrap()
        .unwrap();
    assert_eq!(
        terminal_restored,
        [
            Event::Key(KeyCode::KEY_LEFTCTRL, true),
            Event::Key(KeyCode::KEY_L, true)
        ]
    );
    fleet.active.get_mut(&first).unwrap().engine.up("K1");
    assert!(
        fleet.active[&second]
            .engine
            .status()
            .contains("profile=personal")
    );
    let (_, other_device) = fleet
        .active
        .get_mut(&second)
        .unwrap()
        .engine
        .activate("K1", 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        other_device,
        [
            Event::Key(KeyCode::KEY_LEFTCTRL, true),
            Event::Key(KeyCode::KEY_P, true)
        ]
    );

    // Profile-specific unbind exposes the device-wide binding again.
    let inherited =
        devices::target_profile_binding_edit(&changed_again, &first, "Firefox", "K1", None)
            .unwrap();
    let saved = inherited
        .devices
        .as_ref()
        .unwrap()
        .iter()
        .find(|saved| saved.id == first)
        .unwrap();
    assert_eq!(
        saved
            .configuration(&inherited)
            .profiles
            .iter()
            .find(|profile| profile.name == "Firefox")
            .unwrap()
            .groups[0]
            .buttons["K1"],
        "Ctrl+L"
    );

    let selected = devices::target_edit(&changed_again, &first, "profile", "Firefox").unwrap();
    let path =
        std::env::temp_dir().join(format!("afsun-profile-editor-{}.toml", std::process::id()));
    selected.save(&path).unwrap();
    let loaded = Config::load(&path).unwrap();
    let saved = loaded
        .devices
        .as_ref()
        .unwrap()
        .iter()
        .find(|saved| saved.id == first)
        .unwrap();
    assert_eq!(saved.profile, "Firefox");
    assert_eq!(
        saved.profile_overrides["Firefox"].bindings["K1"],
        "Ctrl+Alt+T"
    );
    fleet.stop();
    fleet.reconcile(&loaded, &snapshot, |_| Ok("new-session"));
    assert!(
        fleet.active[&first]
            .engine
            .status()
            .contains("profile=Firefox")
    );
    let (_, after_reconnect) = fleet
        .active
        .get_mut(&first)
        .unwrap()
        .engine
        .activate("K1", 9)
        .unwrap()
        .unwrap();
    assert_eq!(
        after_reconnect,
        [
            Event::Key(KeyCode::KEY_LEFTCTRL, true),
            Event::Key(KeyCode::KEY_LEFTALT, true),
            Event::Key(KeyCode::KEY_T, true)
        ]
    );
    let _ = fs::remove_file(path);
}

#[test]
fn version_one_managed_entries_without_stage_seven_fields_keep_inherited_defaults() {
    let mut cfg = Config::initial().unwrap();
    cfg.devices = Some(vec![devices::SavedDevice {
        id: "0003-28bd-0202-s74657374".into(),
        identity_policy: Default::default(),
        driver: "usb-28bd-0202".into(),
        remote_mode: Default::default(),
        name: "legacy managed remote".into(),
        enabled: false,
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
    let old_text = toml::to_string(&cfg)
        .unwrap()
        .replace("wheel_reversal_ms = 10\n", "")
        .replace("dial_reversal_ms = 10\n", "");
    assert!(!old_text.contains("bindings ="));
    assert!(!old_text.contains("repeat ="));
    let loaded = Config::parse(&old_text).unwrap();
    let saved = &loaded.devices.as_ref().unwrap()[0];
    assert!(!saved.enabled);
    assert_eq!(saved.group, None);
    assert_eq!(saved.dial, None);
    assert!(saved.bindings.is_empty());
    assert!(saved.repeat.is_empty());
    assert!(saved.cycles.is_empty());
    assert_eq!(saved.reversal_ms, None);
    assert!(loaded.wheel_reversal_is_default);
    assert!(loaded.profiles[0].dial_reversal_is_default);
    let explicit = Config::parse(&toml::to_string(&cfg).unwrap()).unwrap();
    assert!(!explicit.wheel_reversal_is_default);
    assert!(!explicit.profiles[0].dial_reversal_is_default);
}

#[test]
fn disconnected_inspection_lists_saved_overrides_without_claiming_runtime() {
    let mut cfg = Config::initial().unwrap();
    cfg.devices = Some(vec![devices::SavedDevice {
        id: "0003-28bd-0202-s74657374".into(),
        identity_policy: Default::default(),
        driver: "usb-28bd-0202".into(),
        remote_mode: Default::default(),
        name: "saved remote".into(),
        enabled: true,
        profile: "personal".into(),
        profile_order: Vec::new(),
        profile_overrides: Default::default(),
        group: Some("navigation".into()),
        dial: Some("scroll".into()),
        bindings: Default::default(),
        repeat: Default::default(),
        cycles: Default::default(),
        macros: Default::default(),
        disabled_cycles: Default::default(),
        cycle_repeat: Default::default(),
        reversal_ms: Some(200),
    }]);
    let root = std::env::temp_dir().join(format!("afsun-empty-inventory-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let text = devices::listing(&cfg, &Inventory::default(), None, &root).unwrap();
    assert!(text.contains("disconnected"));
    assert!(text.contains("profile=personal  group=navigation (device override)"));
    assert!(text.contains("dial=scroll (device override)"));
    assert!(text.contains("reversal_ms=200 ms source=device override"));
    assert!(!text.contains("Runtime active"));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn location_consent_is_required_and_persistent_only_for_matching_model_and_port() {
    let tree = Tree::new();
    let dir = managed_remote(&tree, "a", "event1", "hidraw5", "0000000000");
    fs::write(dir.join("phys"), "usb-1/input0").unwrap();
    let path = tree.0.join("config.toml");
    let cfg = Config::initial().unwrap();
    cfg.create(&path).unwrap();
    let snapshot = tree.scan();
    let key = devices::id(&snapshot.devices[0]).unwrap();
    let listing = devices::listing(&cfg, &snapshot, Some(&key), &tree.0).unwrap();
    assert!(listing.contains("--allow-location-identity") && listing.contains("usb-1"));
    let error = devices::command_at(&cfg, &["enable", &key], &path, &tree.0)
        .err()
        .unwrap();
    assert!(error.to_string().contains("replacement"));
    assert!(Config::load(&path).unwrap() == cfg);
    devices::command_at(
        &cfg,
        &["enable", &key, "--allow-location-identity"],
        &path,
        &tree.0,
    )
    .unwrap();
    let saved = Config::load(&path).unwrap();
    assert_eq!(
        saved.devices.as_ref().unwrap()[0].identity_policy,
        devices::IdentityPolicy::Location
    );
    let text = fs::read_to_string(&path).unwrap();
    assert!(Config::parse(&text.replace("identity_policy = \"location\"", "")).is_err());
    let mut fleet = Fleet::new();
    fleet.reconcile(&saved, &snapshot, |_| Ok(()));
    assert!(fleet.active.contains_key(&key));
    fleet.reconcile(&saved, &Inventory::default(), |_| panic!());
    fs::rename(
        tree.0.join("class/input/event1"),
        tree.0.join("class/input/event77"),
    )
    .unwrap();
    fs::remove_file(dir.join("uniq")).unwrap();
    fs::write(dir.join("phys"), "usb-2/input0").unwrap();
    fleet.reconcile(&saved, &tree.scan(), |_| panic!("followed a port move"));
    fs::write(dir.join("phys"), "usb-1/input2").unwrap();
    fs::write(dir.join("id/product"), "0203").unwrap();
    fleet.reconcile(&saved, &tree.scan(), |_| panic!("wrong model"));
    fs::write(dir.join("id/product"), "0202").unwrap();
    fleet.reconcile(&saved, &tree.scan(), |d| {
        assert!(d.interfaces[0].node.ends_with("event77"));
        Ok(())
    });
    assert!(fleet.active.contains_key(&key));
    fs::write(tree.0.join("a/report_descriptor"), [0]).unwrap();
    fleet.reconcile(&saved, &tree.scan(), |_| panic!("invalid descriptor"));
    assert!(fleet.active.is_empty());
}

#[test]
fn identical_placeholder_serials_use_separate_ports_and_collisions_release_outputs() {
    let tree = Tree::new();
    let a = managed_remote(&tree, "a", "event1", "hidraw1", "0000");
    let b = managed_remote(&tree, "b", "event2", "hidraw2", "0000");
    fs::write(a.join("phys"), "usb-1/input0").unwrap();
    fs::write(b.join("phys"), "usb-2/input0").unwrap();
    let scan = tree.scan();
    let key = devices::id(&scan.devices[0]).unwrap();
    assert_ne!(Some(key.clone()), devices::id(&scan.devices[1]));
    let (_, Some(cfg)) = devices::command_at(
        &Config::initial().unwrap(),
        &["enable", &key, "--allow-location-identity"],
        &tree.0.join("config.toml"),
        &tree.0,
    )
    .unwrap() else {
        panic!()
    };
    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &scan, |d| {
        assert_eq!(devices::id(d).unwrap(), key);
        Ok(())
    });
    let events = fleet
        .active
        .get_mut(&key)
        .unwrap()
        .engine
        .press("K5", 1)
        .unwrap();
    fleet.owners.merge(&key, events);
    fs::write(b.join("phys"), "usb-1/input0").unwrap();
    let duplicate = tree.scan();
    assert_eq!(
        fleet.reconcile(&cfg, &duplicate, |_| panic!()),
        [Event::Key(KeyCode::KEY_LEFTCTRL, false)]
    );
    assert!(fleet.waiting[&key].contains("ambiguous"));
    assert!(devices::discovery(&duplicate, &tree.0).contains("Ambiguous identity"));
}

#[test]
fn prior_serial_records_follow_ports_but_never_switch_policy() {
    let tree = Tree::new();
    let dir = managed_remote(&tree, "a", "event1", "hidraw1", "abc");
    fs::write(dir.join("phys"), "usb-1").unwrap();
    let scan = tree.scan();
    let key = devices::id(&scan.devices[0]).unwrap();
    let cfg = devices::edit(&Config::initial().unwrap(), &scan, "enable", &key).unwrap();
    let old = toml::to_string(&cfg)
        .unwrap()
        .replace("identity_policy = \"serial\"", "");
    assert!(Config::parse(&old).unwrap() == cfg);
    assert!(
        devices::command_at(
            &cfg,
            &["enable", &key, "--allow-location-identity"],
            &tree.0.join("unused"),
            &tree.0
        )
        .is_err()
    );
    fs::write(dir.join("phys"), "usb-2").unwrap();
    assert!(devices::resolve(&tree.scan(), &key).is_ok());
    fs::write(dir.join("uniq"), "000").unwrap();
    assert!(devices::resolve(&tree.scan(), &key).is_err());
    fs::remove_file(dir.join("phys")).unwrap();
    assert!(devices::discovery(&tree.scan(), &tree.0).contains("Insufficient identity"));
}

#[test]
fn keyboard_selects_only_typing_interface_and_rejects_mixed_and_ambiguous_layouts() {
    use afsun::hardware::keyboard::interface;
    let t = Tree::new();
    let dir = keyboard(&t, "usb-1", "event1", "alpha");
    let sibling = t.add("usb-1/mouse", "event2", "alpha", "usb-1/input1");
    assert!(
        interface(&t.scan().devices[0])
            .unwrap()
            .unwrap()
            .node
            .ends_with("event1")
    );
    fs::write(dir.join("capabilities/rel"), "3").unwrap();
    assert!(interface(&t.scan().devices[0]).is_err());
    fs::write(dir.join("capabilities/rel"), "0").unwrap();
    fs::write(dir.join("capabilities/key"), "40000000").unwrap();
    assert!(interface(&t.scan().devices[0]).unwrap().is_none());
    fs::write(dir.join("capabilities/key"), "3fffffffffffffe").unwrap();
    fs::write(sibling.join("capabilities/key"), "3fffffffffffffe").unwrap();
    assert!(interface(&t.scan().devices[0]).is_err());
    let remote = Tree::new();
    let r = remote_fixture(&remote, "remote", "event3", "special");
    fs::write(r.join("capabilities/key"), "3fffffffffffffe").unwrap();
    assert!(interface(&remote.scan().devices[0]).unwrap().is_none());
    assert_eq!(
        afsun::hardware::verified(&remote.scan().devices[0])
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn keyboard_selection_preview_and_location_recovery_are_isolated() {
    let t = Tree::new();
    keyboard(&t, "usb-1", "event1", "alpha");
    keyboard(&t, "usb-2", "event2", "0000");
    let scan = t.scan();
    let a = devices::id(&scan.devices[0]).unwrap();
    let b = devices::id(&scan.devices[1]).unwrap();
    let mut cfg = Config::initial().unwrap();
    cfg.profiles[0].groups[0]
        .buttons
        .insert("KEY_A".into(), "Ctrl+KEY_B".into());
    let path = t.0.join("config.toml");
    let preview = devices::command_at(&cfg, &["preview", &a], &path, &t.0)
        .unwrap()
        .0;
    assert!(preview.contains("KEY_A -> Ctrl+KEY_B") && !path.exists());
    let cfg = devices::edit(&cfg, &scan, "enable", &a).unwrap();
    assert!(devices::edit(&cfg, &scan, "enable", &b).is_err());
    devices::command_at(
        &cfg,
        &["enable", &b, "--allow-location-identity"],
        &path,
        &t.0,
    )
    .unwrap();
    let cfg = Config::load(&path).unwrap();
    assert!(
        cfg.devices
            .iter()
            .flatten()
            .all(|d| d.driver == "usb-keyboard")
    );
    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &scan, |d| {
        if devices::id(d).unwrap() == a {
            Ok(())
        } else {
            Err(io::ErrorKind::PermissionDenied.into())
        }
    });
    assert_eq!(fleet.active.len(), 1);
    fs::rename(
        t.0.join("class/input/event2"),
        t.0.join("class/input/event88"),
    )
    .unwrap();
    fleet.reconcile(&cfg, &t.scan(), |d| {
        assert!(d.interfaces[0].node.ends_with("event88"));
        Ok(())
    });
    assert_eq!(fleet.active.len(), 2);
    use afsun::hardware::inventory::{Control, Input};
    for id in [&a, &b] {
        let (_, events) = fleet
            .active
            .get_mut(id)
            .unwrap()
            .engine
            .keyboard(Input::Press(Control::Key(29)), 0)
            .unwrap();
        assert_eq!(fleet.owners.merge(id, events).len(), usize::from(id == &a));
    }
    let cfg = devices::edit(&cfg, &scan, "disable", &a).unwrap();
    assert!(fleet.configure(&cfg).is_empty());
    assert_eq!(
        fleet.reconcile(&cfg, &Inventory::default(), |_| panic!()),
        [Event::Key(KeyCode::KEY_LEFTCTRL, false)]
    );
    fleet.reconcile(&cfg, &t.scan(), |_| Ok(()));
    let cfg = devices::edit(&cfg, &scan, "forget", &b).unwrap();
    fleet.configure(&cfg);
    assert!(fleet.active.is_empty());
}

#[test]
fn keyboard_reconfiguration_and_termination_release_keys_and_preserve_other_profiles() {
    use afsun::hardware::inventory::{Control, Input};
    let t = Tree::new();
    keyboard(&t, "usb-1", "event1", "first");
    keyboard(&t, "usb-2", "event2", "second");
    let snapshot = t.scan();
    let a = devices::id(&snapshot.devices[0]).unwrap();
    let b = devices::id(&snapshot.devices[1]).unwrap();
    let cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &a).unwrap();
    let mut cfg = devices::edit(&cfg, &snapshot, "enable", &b).unwrap();
    let mut work = cfg.profiles[0].clone();
    work.name = "work".into();
    work.groups[0].buttons.insert("KEY_A".into(), "B".into());
    cfg.profiles.push(work);
    cfg.devices.as_mut().unwrap()[1].profile = "work".into();
    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &snapshot, |_| Ok(()));
    for (id, key) in [(&a, KeyCode::KEY_A), (&b, KeyCode::KEY_B)] {
        let (_, events) = fleet
            .active
            .get_mut(id)
            .unwrap()
            .engine
            .keyboard(Input::Press(Control::Key(30)), 0)
            .unwrap();
        assert_eq!(fleet.owners.merge(id, events), [Event::Key(key, true)]);
    }
    cfg.profiles[1].groups[0].buttons.remove("KEY_A");
    assert!(fleet.configure(&cfg).is_empty());
    assert!(fleet.active.contains_key(&a));
    assert!(fleet.active.contains_key(&b));
    let (_, released) = fleet
        .active
        .get_mut(&b)
        .unwrap()
        .engine
        .keyboard(Input::Release(Control::Key(30)), 1)
        .unwrap();
    assert_eq!(
        fleet.owners.merge(&b, released),
        [Event::Key(KeyCode::KEY_B, false)]
    );
    assert_eq!(fleet.stop(), [Event::Key(KeyCode::KEY_A, false)]);
    assert!(fleet.stop().is_empty());
}

#[test]
fn one_keyboard_binding_override_does_not_change_shared_keyboard_profile() {
    use afsun::hardware::inventory::{Control, Input};
    let t = Tree::new();
    keyboard(&t, "usb-1", "event1", "first");
    keyboard(&t, "usb-2", "event2", "second");
    let snapshot = t.scan();
    let a = devices::id(&snapshot.devices[0]).unwrap();
    let b = devices::id(&snapshot.devices[1]).unwrap();
    let cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &a).unwrap();
    let mut cfg = devices::edit(&cfg, &snapshot, "enable", &b).unwrap();
    cfg.devices
        .as_mut()
        .unwrap()
        .iter_mut()
        .find(|d| d.id == a)
        .unwrap()
        .bindings
        .insert("KEY_A".into(), "B".into());
    cfg.validate().unwrap();
    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &snapshot, |_| Ok(()));

    let (_, a_down) = fleet
        .active
        .get_mut(&a)
        .unwrap()
        .engine
        .keyboard(Input::Press(Control::Key(30)), 0)
        .unwrap();
    assert_eq!(
        fleet.owners.merge(&a, a_down),
        [Event::Key(KeyCode::KEY_B, true)]
    );
    let (_, b_down) = fleet
        .active
        .get_mut(&b)
        .unwrap()
        .engine
        .keyboard(Input::Press(Control::Key(30)), 0)
        .unwrap();
    assert_eq!(
        fleet.owners.merge(&b, b_down),
        [Event::Key(KeyCode::KEY_A, true)]
    );

    cfg.profiles[0].groups[0]
        .buttons
        .insert("KEY_A".into(), "C".into());
    assert!(fleet.configure(&cfg).is_empty());
    let (_, a_up) = fleet
        .active
        .get_mut(&a)
        .unwrap()
        .engine
        .keyboard(Input::Release(Control::Key(30)), 1)
        .unwrap();
    assert_eq!(
        fleet.owners.merge(&a, a_up),
        [Event::Key(KeyCode::KEY_B, false)]
    );
    let (_, b_up) = fleet
        .active
        .get_mut(&b)
        .unwrap()
        .engine
        .keyboard(Input::Release(Control::Key(30)), 1)
        .unwrap();
    assert_eq!(
        fleet.owners.merge(&b, b_up),
        [Event::Key(KeyCode::KEY_A, false)]
    );
    let (_, a_new) = fleet
        .active
        .get_mut(&a)
        .unwrap()
        .engine
        .keyboard(Input::Press(Control::Key(30)), 2)
        .unwrap();
    assert_eq!(
        fleet.owners.merge(&a, a_new),
        [Event::Key(KeyCode::KEY_B, true)]
    );
    let (_, b_new) = fleet
        .active
        .get_mut(&b)
        .unwrap()
        .engine
        .keyboard(Input::Press(Control::Key(30)), 2)
        .unwrap();
    assert_eq!(
        fleet.owners.merge(&b, b_new),
        [Event::Key(KeyCode::KEY_C, true)]
    );
}

#[test]
fn one_mouse_button_override_keeps_other_mouse_on_shared_binding() {
    let t = Tree::new();
    mouse(&t, "usb-1", "event1", "first");
    mouse(&t, "usb-2", "event2", "second");
    let snapshot = t.scan();
    let a = devices::id(&snapshot.devices[0]).unwrap();
    let b = devices::id(&snapshot.devices[1]).unwrap();
    let cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &a).unwrap();
    let mut cfg = devices::edit(&cfg, &snapshot, "enable", &b).unwrap();
    cfg.devices
        .as_mut()
        .unwrap()
        .iter_mut()
        .find(|d| d.id == a)
        .unwrap()
        .bindings
        .insert("BTN_SIDE".into(), "Ctrl+Z".into());
    cfg.validate().unwrap();
    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &snapshot, |_| Ok(()));
    let (_, a_events) = fleet
        .active
        .get_mut(&a)
        .unwrap()
        .engine
        .pointer_frame(vec![afsun::hardware::inventory::Pointer::Button {
            code: 275,
            down: true,
        }])
        .unwrap();
    assert_eq!(
        fleet.owners.merge(&a, a_events),
        [
            Event::Key(KeyCode::KEY_LEFTCTRL, true),
            Event::Key(KeyCode::KEY_Z, true),
            Event::FrameEnd,
        ]
    );
    let (_, b_events) = fleet
        .active
        .get_mut(&b)
        .unwrap()
        .engine
        .pointer_frame(vec![afsun::hardware::inventory::Pointer::Button {
            code: 275,
            down: true,
        }])
        .unwrap();
    assert_eq!(
        fleet.owners.merge(&b, b_events),
        [Event::Key(KeyCode::BTN_SIDE, true), Event::FrameEnd,]
    );
}

#[test]
fn usb_and_bluetooth_remote_overrides_share_profile_without_leaking() {
    let t = Tree::new();
    managed_remote(&t, "usb", "event1", "hidraw1", "usb-unit");
    bluetooth_remote(&t, "bt", "event2", "aa:11:22:33:44:55");
    let snapshot = t.scan();
    let usb_device = snapshot
        .devices
        .iter()
        .find(|d| d.identity.bus == Some(3))
        .unwrap();
    let bt_device = snapshot
        .devices
        .iter()
        .find(|d| d.identity.bus == Some(5))
        .unwrap();
    let usb = devices::id(usb_device).unwrap();
    let bt = devices::id(bt_device).unwrap();
    let cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &usb).unwrap();
    let mut cfg = devices::edit(&cfg, &snapshot, "enable", &bt).unwrap();
    let bt_saved = cfg
        .devices
        .as_mut()
        .unwrap()
        .iter_mut()
        .find(|d| d.id == bt)
        .unwrap();
    bt_saved.reversal_ms = Some(200);
    bt_saved.bindings.insert("K1".into(), "KEY_C".into());
    cfg.validate().unwrap();
    let vendor_cfg = devices::target_remote_mode_edit(&cfg, &bt, "vendor").unwrap();
    let saved_modes = vendor_cfg.devices.as_ref().unwrap();
    assert_eq!(
        saved_modes
            .iter()
            .find(|saved| saved.id == usb)
            .unwrap()
            .remote_mode,
        devices::RemoteMode::StandardHid
    );
    assert_eq!(
        saved_modes
            .iter()
            .find(|saved| saved.id == bt)
            .unwrap()
            .remote_mode,
        devices::RemoteMode::Vendor
    );
    assert_eq!(
        saved_modes
            .iter()
            .find(|saved| saved.id == usb)
            .unwrap()
            .profile,
        saved_modes
            .iter()
            .find(|saved| saved.id == bt)
            .unwrap()
            .profile
    );
    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &snapshot, |d| Ok(afsun::hardware::driver(d).unwrap()));
    assert_eq!(
        fleet.active[&usb].engine.cfg.profiles[0].dial_reversal_ms,
        10
    );
    assert_eq!(
        fleet.active[&bt].engine.cfg.profiles[0].dial_reversal_ms,
        200
    );
    assert_eq!(fleet.active[&usb].engine.cfg.profiles[0].name, "personal");
    assert_eq!(fleet.active[&bt].engine.cfg.profiles[0].name, "personal");
    let usb_events = fleet
        .active
        .get_mut(&usb)
        .unwrap()
        .engine
        .press("K1", 1)
        .unwrap();
    assert_eq!(
        fleet.owners.merge(&usb, usb_events),
        [Event::Key(KeyCode::KEY_F13, true)]
    );
    let bt_events = fleet
        .active
        .get_mut(&bt)
        .unwrap()
        .engine
        .press("K1", 1)
        .unwrap();
    assert_eq!(
        fleet.owners.merge(&bt, bt_events),
        [Event::Key(KeyCode::KEY_C, true)]
    );
}

fn mouse(t: &Tree, port: &str, event: &str, serial: &str) -> PathBuf {
    let dir = t.add(
        &format!("{port}/pointer/hid"),
        event,
        serial,
        &format!("{port}/input0"),
    );
    let keys = format!("ff0000{}", " 0".repeat(272 / usize::BITS as usize));
    for (attr, value) in [
        ("id/vendor", "ab12"),
        ("id/product", "1234"),
        ("capabilities/rel", "1943"),
        ("capabilities/ev", "17"),
        ("capabilities/key", keys.as_str()),
    ] {
        fs::write(dir.join(attr), value).unwrap();
    }
    let usb = t.0.join(port);
    for (attr, value) in [
        ("uevent", "DEVTYPE=usb_device"),
        ("idVendor", "ab12"),
        ("idProduct", "1234"),
        ("pointer/bInterfaceClass", "03"),
        ("pointer/bInterfaceSubClass", "01"),
        ("pointer/bInterfaceProtocol", "02"),
    ] {
        fs::write(usb.join(attr), value).unwrap();
    }
    dir
}

#[test]
fn mouse_discovery_and_preview_require_isolated_relative_buttons() {
    use afsun::hardware::{driver, mouse::interface};
    let t = Tree::new();
    let dir = mouse(&t, "usb-1", "event1", "alpha");
    let sibling = t.add("usb-1/consumer", "event2", "alpha", "usb-1/input1");
    let scan = t.scan();
    let d = &scan.devices[0];
    assert_eq!(driver(d).unwrap(), "usb-mouse");
    assert!(interface(d).unwrap().unwrap().node.ends_with("event1"));
    let key = devices::id(d).unwrap();
    let mut cfg = Config::initial().unwrap();
    cfg.profiles[0].groups[0]
        .buttons
        .insert("BTN_SIDE".into(), "Ctrl+Z".into());
    let path = t.0.join("config.toml");
    let preview = devices::command_at(&cfg, &["preview", &key], &path, &t.0)
        .unwrap()
        .0;
    for text in [
        "event1",
        "X/Y",
        "10 ms",
        "BTN_SIDE -> Ctrl+Z",
        "BTN_LEFT -> pass through",
        "WHEEL_RIGHT",
        "/dev/uinput",
    ] {
        assert!(preview.contains(text), "{preview}");
    }
    assert!(!path.exists());
    fs::write(
        sibling.join("capabilities/key"),
        fs::read(dir.join("capabilities/key")).unwrap(),
    )
    .unwrap();
    assert!(interface(&t.scan().devices[0]).is_err());
    fs::write(sibling.join("capabilities/key"), "0").unwrap();
    fs::write(dir.join("capabilities/abs"), "3").unwrap();
    assert!(interface(&t.scan().devices[0]).is_err());
    fs::write(dir.join("capabilities/abs"), "0").unwrap();
    for name in [
        "Afsun pointer",
        "Tablet stylus",
        "MOSART Semi. 2.4G Keyboard Mouse",
    ] {
        fs::write(dir.join("name"), name).unwrap();
        assert!(driver(&t.scan().devices[0]).is_err());
    }
    fs::write(dir.join("name"), "Mouse").unwrap();
    fs::write(t.0.join("usb-1/idVendor"), "28bd").unwrap();
    fs::write(t.0.join("usb-1/idProduct"), "0202").unwrap();
    assert!(interface(&t.scan().devices[0]).unwrap().is_none());
}

#[test]
fn managed_mice_reconnect_and_release_only_owned_outputs() {
    use afsun::hardware::inventory::Pointer;
    let t = Tree::new();
    mouse(&t, "usb-1", "event1", "first");
    mouse(&t, "usb-2", "event2", "0000");
    let snapshot = t.scan();
    let a = devices::id(&snapshot.devices[0]).unwrap();
    let b = devices::id(&snapshot.devices[1]).unwrap();
    let mut cfg = Config::initial().unwrap();
    cfg.profiles[0].groups[0]
        .buttons
        .insert("BTN_SIDE".into(), "Ctrl".into());
    let cfg = devices::edit(&cfg, &snapshot, "enable", &a).unwrap();
    assert!(devices::edit(&cfg, &snapshot, "enable", &b).is_err());
    let (_, Some(mut cfg)) = devices::command_at(
        &cfg,
        &["enable", &b, "--allow-location-identity"],
        &t.0.join("config.toml"),
        &t.0,
    )
    .unwrap() else {
        panic!()
    };
    cfg.devices.as_mut().unwrap()[1].reversal_ms = Some(27);
    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &snapshot, |d| {
        if devices::id(d).unwrap() == a {
            Ok(())
        } else {
            Err(io::ErrorKind::ResourceBusy.into())
        }
    });
    assert_eq!(fleet.active.len(), 1);
    fleet.reconcile(&cfg, &snapshot, |_| Ok(()));
    assert_eq!(fleet.active[&b].engine.cfg.wheel_reversal_ms, 27);
    assert_eq!(fleet.active[&a].engine.cfg.wheel_reversal_ms, 10);
    for id in [&a, &b] {
        let (_, events) = fleet
            .active
            .get_mut(id)
            .unwrap()
            .engine
            .pointer_frame(vec![Pointer::Wheel {
                code: 8,
                value: 1,
                us: 0,
                fine_axis: false,
            }])
            .unwrap();
        assert!(events.contains(&Event::Relative(8, 1)));
    }
    let (_, a_reverse) = fleet
        .active
        .get_mut(&a)
        .unwrap()
        .engine
        .pointer_frame(vec![Pointer::Wheel {
            code: 8,
            value: -1,
            us: 20_000,
            fine_axis: false,
        }])
        .unwrap();
    assert!(a_reverse.contains(&Event::Relative(8, -1)));
    let (_, b_reverse) = fleet
        .active
        .get_mut(&b)
        .unwrap()
        .engine
        .pointer_frame(vec![Pointer::Wheel {
            code: 8,
            value: -1,
            us: 20_000,
            fine_axis: false,
        }])
        .unwrap();
    assert!(!b_reverse.contains(&Event::Relative(8, -1)));
    for id in [&a, &b] {
        let (_, batch) = fleet
            .active
            .get_mut(id)
            .unwrap()
            .engine
            .pointer_frame(vec![
                Pointer::Button {
                    code: 272,
                    down: true,
                },
                Pointer::Button {
                    code: 275,
                    down: true,
                },
            ])
            .unwrap();
        fleet.owners.merge(id, batch);
    }
    let cfg = devices::edit(&cfg, &snapshot, "disable", &a).unwrap();
    assert!(fleet.configure(&cfg).is_empty());
    assert_eq!(
        fleet.reconcile(&cfg, &Inventory::default(), |_| panic!()),
        [
            Event::Key(KeyCode::KEY_LEFTCTRL, false),
            Event::Key(KeyCode::BTN_LEFT, false)
        ]
    );
    fs::rename(
        t.0.join("class/input/event2"),
        t.0.join("class/input/event66"),
    )
    .unwrap();
    fleet.reconcile(&cfg, &t.scan(), |d| {
        assert!(d.interfaces[0].node.ends_with("event66"));
        Ok(())
    });
    let cfg = devices::edit(&cfg, &snapshot, "forget", &b).unwrap();
    fleet.configure(&cfg);
    assert!(fleet.active.is_empty());
}

#[test]
fn active_remote_reversal_override_changes_filter_and_clearing_restores_inheritance() {
    let t = Tree::new();
    managed_remote(&t, "remote", "event41", "hidraw41", "remote-unit");
    let snapshot = t.scan();
    let id = devices::id(&snapshot.devices[0]).unwrap();
    let cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &id).unwrap();
    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &snapshot, |_| {
        Ok("original hardware session".to_string())
    });
    assert!(fleet.active.contains_key(&id));
    let session_ptr = &fleet.active[&id].source as *const String;
    {
        let engine = &mut fleet.active.get_mut(&id).unwrap().engine;
        assert!(engine.activate("+", 0).unwrap().is_some());
        assert!(engine.activate("-", 6_000).unwrap().is_none());
        assert!(engine.activate("-", 50_000).unwrap().is_some());
    }
    let mut changed = cfg.clone();
    changed.devices.as_mut().unwrap()[0].reversal_ms = Some(200);
    assert!(fleet.configure(&changed).is_empty());
    assert_eq!(&fleet.active[&id].source as *const String, session_ptr);
    {
        let engine = &mut fleet.active.get_mut(&id).unwrap().engine;
        assert_eq!(engine.cfg.profiles[0].dial_reversal_ms, 200);
        assert!(engine.activate("+", 100_000).unwrap().is_some());
        assert!(engine.activate("-", 150_000).unwrap().is_none());
        assert!(engine.activate("-", 300_000).unwrap().is_some());
    }
    let mut shared = changed.clone();
    shared.profiles[0].dial_reversal_ms = 10;
    shared.devices.as_mut().unwrap()[0].reversal_ms = None;
    assert!(fleet.configure(&shared).is_empty());
    let engine = &mut fleet.active.get_mut(&id).unwrap().engine;
    assert_eq!(engine.cfg.profiles[0].dial_reversal_ms, 10);
    assert!(engine.activate("+", 310_000).unwrap().is_some());
    assert!(engine.activate("-", 319_999).unwrap().is_none());
    assert!(engine.activate("-", 320_000).unwrap().is_some());
    assert_eq!(&fleet.active[&id].source as *const String, session_ptr);
}

#[test]
fn concurrent_keyboard_mouse_and_remote_hold_one_modifier() {
    use afsun::hardware::inventory::{Control, Input, Pointer};
    let t = Tree::new();
    mouse(&t, "usb-1", "event1", "first");
    keyboard(&t, "usb-2", "event2", "second");
    managed_remote(&t, "remote", "event3", "hidraw3", "third");
    let snapshot = t.scan();
    let mut cfg = Config::initial().unwrap();
    cfg.profiles[0].groups[0]
        .buttons
        .insert("BTN_EXTRA".into(), "Ctrl".into());
    for d in &snapshot.devices {
        cfg = devices::edit(&cfg, &snapshot, "enable", &devices::id(d).unwrap()).unwrap();
    }
    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &snapshot, |d| Ok(afsun::hardware::driver(d).unwrap()));
    assert_eq!(fleet.active.len(), 3);
    let mut presses = vec![];
    for (id, slot) in &mut fleet.active {
        let events = match slot.source {
            "usb-keyboard" => {
                slot.engine
                    .keyboard(Input::Press(Control::Key(29)), 0)
                    .unwrap()
                    .1
            }
            "usb-mouse" => {
                slot.engine
                    .pointer_frame(vec![Pointer::Button {
                        code: 276,
                        down: true,
                    }])
                    .unwrap()
                    .1
            }
            "usb-28bd-0202" => slot.engine.press("K5", 0).unwrap(),
            _ => panic!(),
        };
        presses.extend(fleet.owners.merge(id, events));
    }
    presses.retain(|e| *e != Event::FrameEnd);
    assert_eq!(presses, [Event::Key(KeyCode::KEY_LEFTCTRL, true)]);
    assert_eq!(fleet.stop(), [Event::Key(KeyCode::KEY_LEFTCTRL, false)]);
}

fn receiver(t: &Tree) -> (String, String) {
    let k = keyboard(t, "usb-12", "event4", "");
    let m = mouse(t, "usb-12", "event5", "");
    let p = t.0.join("usb-12");
    fs::write(p.join("idVendor"), "062a").unwrap();
    fs::write(p.join("idProduct"), "4101").unwrap();
    for (dir, n, hex) in [
        (
            &k,
            "00",
            include_str!("../docs/hardware/descriptors/mosart-00.hex"),
        ),
        (
            &m,
            "01",
            include_str!("../docs/hardware/descriptors/mosart-01.hex"),
        ),
    ] {
        let hid = dir.ancestors().nth(2).unwrap();
        fs::write(hid.join("../bInterfaceNumber"), n).unwrap();
        fs::write(hid.join("uevent"), "HID_ID=0003:0000062A:00004101").unwrap();
        fs::write(hid.join("report_descriptor"), descriptor(hex)).unwrap();
        fs::write(dir.join("name"), "MOSART Semi. 2.4G Keyboard Mouse").unwrap();
        fs::write(dir.join("id/vendor"), "062a").unwrap();
        fs::write(dir.join("id/product"), "4101").unwrap();
    }
    fs::write(m.join("phys"), "usb-12/input1").unwrap();
    for event in ["event6", "event7", "event8"] {
        let dir = t.add("usb-12/pointer/hid", event, "", "usb-12/input1");
        fs::write(dir.join("id/vendor"), "062a").unwrap();
        fs::write(dir.join("id/product"), "4101").unwrap();
        fs::write(dir.join("capabilities/abs"), "3").unwrap();
    }
    let scan = t.scan();
    assert_eq!(scan.devices.len(), 3);
    assert_eq!(scan.devices[2].interfaces.len(), 3);
    assert!(afsun::hardware::driver(&scan.devices[2]).is_err());
    (
        devices::id(&scan.devices[0]).unwrap(),
        devices::id(&scan.devices[1]).unwrap(),
    )
}

#[test]
fn receiver_roles_verify_descriptor_protocol_and_isolation() {
    let t = Tree::new();
    let (k, m) = receiver(&t);
    let scan = t.scan();
    assert!(k.ends_with("-00-keyboard") && m.ends_with("-01-mouse"));
    let out = devices::discovery(&scan, &t.0);
    assert_eq!(out.matches("receiver-bound streams only").count(), 1);
    for id in [&k, &m] {
        assert!(devices::resolve(&scan, id).is_ok());
        let cfg = Config::initial().unwrap();
        assert!(devices::edit(&cfg, &scan, "enable", id).is_err());
        assert!(
            devices::command_at(&cfg, &["preview", id], &t.0.join("config"), &t.0)
                .unwrap()
                .0
                .contains("Receiver-bound")
        );
    }
    let dir = &scan.devices[0].interfaces[0].sysfs;
    fs::write(dir.join("capabilities/rel"), "3").unwrap();
    assert!(devices::resolve(&t.scan(), &k).is_err());
    fs::write(dir.join("capabilities/rel"), "0").unwrap();
    let duplicate = t.0.join("class/input/event99");
    fs::create_dir(&duplicate).unwrap();
    symlink(dir, duplicate.join("device")).unwrap();
    assert!(devices::resolve(&t.scan(), &k).is_err());
    assert!(devices::resolve(&t.scan(), &m).is_ok());
    fs::write(t.0.join("usb-12/pointer/hid/report_descriptor"), [0]).unwrap();
    assert!(devices::resolve(&t.scan(), &m).is_err());
}

#[test]
fn receiver_functions_have_independent_profiles_grabs_and_cleanup() {
    use afsun::hardware::inventory::{Input, Pointer};
    let t = Tree::new();
    let (k, m) = receiver(&t);
    let path = t.0.join("config.toml");
    let mut cfg = Config::initial().unwrap();
    let scan = t.scan();
    for id in [&k, &m] {
        devices::command_at(
            &cfg,
            &["enable", id, "--allow-location-identity"],
            &path,
            &t.0,
        )
        .unwrap();
        cfg = Config::load(&path).unwrap();
    }
    let mut work = cfg.profiles[0].clone();
    work.name = "pointer".into();
    work.groups[0]
        .buttons
        .insert("BTN_SIDE".into(), "Ctrl".into());
    cfg.profiles.push(work);
    let mouse = &mut cfg.devices.as_mut().unwrap()[1];
    mouse.profile_order.push("pointer".into());
    mouse.profile = "pointer".into();
    mouse.reversal_ms = Some(27);
    cfg.save(&path).unwrap();
    let cfg = Config::load(&path).unwrap();
    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &scan, |d| {
        if devices::id(d).unwrap() == m {
            Err(io::ErrorKind::ResourceBusy.into())
        } else {
            Ok(())
        }
    });
    assert!(fleet.active.contains_key(&k) && fleet.waiting.contains_key(&m));
    fleet.reconcile(&cfg, &scan, |_| Ok(()));
    let keyboard = &mut fleet.active.get_mut(&k).unwrap().engine;
    assert_ne!(keyboard.cfg.active_profile, "pointer");
    for (input, expected) in [
        (
            Input::Press(Control::Key(30)),
            Event::Key(KeyCode::KEY_A, true),
        ),
        (
            Input::Repeat(Control::Key(30)),
            Event::Repeat(KeyCode::KEY_A),
        ),
    ] {
        assert_eq!(
            fleet
                .owners
                .merge(&k, keyboard.keyboard(input, 0).unwrap().1),
            [expected]
        );
    }
    let mouse = &mut fleet.active.get_mut(&m).unwrap().engine;
    assert_eq!(mouse.cfg.wheel_reversal_ms, 27);
    let wheel = |value, us| Pointer::Wheel {
        code: 8,
        value,
        us,
        fine_axis: true,
    };
    let events = mouse
        .pointer_frame(vec![
            Pointer::Button {
                code: 272,
                down: true,
            },
            Pointer::Motion { axis: 0, delta: 8 },
            Pointer::Button {
                code: 275,
                down: true,
            },
            wheel(1, 1000),
            wheel(-1, 18000),
        ])
        .unwrap()
        .1;
    assert_eq!(
        fleet.owners.merge(&m, events),
        [
            Event::Key(KeyCode::BTN_LEFT, true),
            Event::Relative(0, 8),
            Event::Key(KeyCode::KEY_LEFTCTRL, true),
            Event::Relative(8, 1),
            Event::FrameEnd
        ]
    );
    let off = devices::edit(&cfg, &scan, "disable", &k).unwrap();
    assert_eq!(fleet.configure(&off), [Event::Key(KeyCode::KEY_A, false)]);
    assert!(fleet.active.contains_key(&m));
    assert_eq!(
        fleet.reconcile(&off, &Inventory::default(), |_| panic!()),
        [
            Event::Key(KeyCode::KEY_LEFTCTRL, false),
            Event::Key(KeyCode::BTN_LEFT, false)
        ]
    );
    fs::rename(
        t.0.join("class/input/event5"),
        t.0.join("class/input/event91"),
    )
    .unwrap();
    fleet.reconcile(&cfg, &t.scan(), |_| Ok(()));
    assert!(fleet.active.contains_key(&k) && fleet.active.contains_key(&m));
    let off = devices::edit(&cfg, &scan, "disable", &m).unwrap();
    fleet.configure(&off);
    assert!(fleet.active.contains_key(&k) && !fleet.active.contains_key(&m));
}

#[test]
fn bluetooth_identity_is_scan_evidence_never_adapter_location() {
    use afsun::hardware::bluetooth::probe;
    for addr in ["", "00:00:00:00:00:00", "ff:ff:ff:ff:ff:ff", "01:22"] {
        let t = Tree::new();
        bluetooth_remote(&t, "bt", "event9", addr);
        assert!(devices::id(&t.scan().devices[0]).is_none());
    }
    let t = Tree::new();
    let dir = bluetooth_remote(&t, "bt", "event9", "aa:11:22:33:44:55");
    let before = devices::id(&t.scan().devices[0]).unwrap();
    fs::rename(
        t.0.join("class/input/event9"),
        t.0.join("class/input/event19"),
    )
    .unwrap();
    assert_eq!(devices::id(&t.scan().devices[0]).unwrap(), before);
    fs::write(dir.join("uniq"), "aa:11:22:33:44:56").unwrap();
    assert!(devices::id(&t.scan().devices[0]).is_none());
    fs::write(
        t.0.join("bt/uevent"),
        "HID_ID=0005:000028BD:00000202\nHID_UNIQ=aa:11:22:33:44:56",
    )
    .unwrap();
    assert_ne!(devices::id(&t.scan().devices[0]).unwrap(), before);
    bluetooth_remote(&t, "bt2", "event3", "AA:11:22:33:44:56");
    assert!(
        t.scan()
            .devices
            .iter()
            .all(|d| d.identification == Identification::Ambiguous && probe(d).is_err())
    );
}

#[test]
fn bluetooth_descriptor_and_usb_enrollment_do_not_cross_transports() {
    use afsun::hardware::bluetooth::probe;
    let t = Tree::new();
    let addr = "aa:11:22:33:44:55";
    managed_remote(&t, "usb", "event1", "hidraw1", addr);
    bluetooth_remote(&t, "bt", "event9", addr);
    for event in ["event3", "event10"] {
        let s = t.add("bt", event, addr, "adapter");
        fs::write(s.join("id/bustype"), "0005").unwrap();
        fs::write(s.join("capabilities/abs"), "7").unwrap();
    }
    let scan = t.scan();
    let bt = &scan.devices[0];
    assert!(probe(bt).unwrap().ends_with("hidraw77"));
    let id = devices::id(bt).unwrap();
    let usb = devices::id(&scan.devices[1]).unwrap();
    assert_ne!(id, usb);
    let cfg = devices::edit(&Config::initial().unwrap(), &scan, "enable", &usb).unwrap();
    let both = devices::edit(&cfg, &scan, "enable", &id).unwrap();
    let entries = both.devices.as_ref().unwrap();
    assert_eq!(entries[0].profile, entries[1].profile);
    assert_eq!(entries[1].driver, "bluetooth-28bd-0202");
    assert_eq!(
        entries[1].identity_policy,
        devices::IdentityPolicy::Bluetooth
    );
    assert_eq!(cfg.devices.as_ref().unwrap().len(), 1);
    let preview = devices::command_at(&cfg, &["preview", &id], &t.0.join("config"), &t.0)
        .unwrap()
        .0;
    assert!(
        preview.contains("address may change")
            && preview.contains("descriptor verified")
            && preview.matches("grab target").count() == 1
            && preview.contains("K10 ->")
    );
    fs::write(
        t.0.join("bt/report_descriptor"),
        descriptor(include_str!("../docs/hardware/descriptors/usb-0.hex")),
    )
    .unwrap();
    assert!(probe(bt).is_err());
    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &scan, |d| {
        assert_eq!(d.identity.bus, Some(3));
        Ok(())
    });
    assert_eq!(fleet.active.len(), 1);
}

#[test]
fn bluetooth_framing_compares_synthetic_snapshots_to_usb_without_using_sibling_reports() {
    use afsun::hardware::{Decoder, bluetooth::keyboard_frame};
    let mut decoder = Decoder::default();
    for (usage, expected) in [(0x1d, "K1"), (0x57, "+"), (0x56, "-")] {
        let frame = [6, 1, usage, 0, 0, 0, 0, 0];
        assert!(keyboard_frame(&frame).unwrap());
        assert_eq!(decoder.decode(&frame).unwrap(), [(expected, true)]);
        let up = decoder.decode(&[6, 0, 0, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(up.len(), usize::from(expected == "K1"));
    }
    for id in [1, 9] {
        assert!(!keyboard_frame(&[id, 0, 0, 0, 0, 0, 0, 0]).unwrap());
    }
    assert!(!keyboard_frame(&[7; 10]).unwrap());
    assert!(keyboard_frame(&[6; 7]).is_err());
    assert!(keyboard_frame(&[2; 32]).is_err());
}

#[test]
fn receiver_serial_collisions_and_invalid_role_bindings_fail_closed() {
    let t = Tree::new();
    receiver(&t);
    let p = t.0.join("usb-12");
    fs::write(p.join("serial"), "receiver-unit").unwrap();
    let scan = t.scan();
    let mut cfg = Config::initial().unwrap();
    for d in &scan.devices[..2] {
        cfg = devices::edit(&cfg, &scan, "enable", &devices::id(d).unwrap()).unwrap();
    }
    let entries = cfg.devices.as_mut().unwrap();
    assert_eq!(entries[0].profile, entries[1].profile);
    entries[0].driver = "usb-mouse".into();
    assert!(cfg.validate().is_err());
    let other = keyboard(&t, "usb-13", "event98", "");
    fs::write(other.join("id/vendor"), "062a").unwrap();
    fs::write(other.join("id/product"), "4101").unwrap();
    for (attr, value) in [
        ("serial", "receiver-unit"),
        ("idVendor", "062a"),
        ("idProduct", "4101"),
    ] {
        fs::write(t.0.join("usb-13").join(attr), value).unwrap();
    }
    let both = t.scan();
    assert_eq!(
        both.devices
            .iter()
            .filter(|d| d.identification == Identification::Ambiguous)
            .count(),
        4
    );
    assert!(devices::resolve(&both, &devices::id(&scan.devices[0]).unwrap()).is_err());
    fs::remove_file(p.join("serial")).unwrap();
    for i in scan.devices.iter().flat_map(|d| &d.interfaces) {
        fs::write(i.sysfs.join("phys"), "").unwrap();
    }
    assert!(
        t.scan()
            .devices
            .iter()
            .filter(|d| d.parent == p)
            .all(|d| devices::id(d).is_none())
    );
}

#[test]
fn bluetooth_capture_rejects_duplicate_keyboard_or_changed_relationship() {
    use afsun::hardware::bluetooth::probe;
    let t = Tree::new();
    let dir = bluetooth_remote(&t, "remote", "event3", "aa:11:22:33:44:55");
    let duplicate = t.0.join("class/input/event4");
    fs::create_dir(&duplicate).unwrap();
    symlink(&dir, duplicate.join("device")).unwrap();
    assert!(probe(&t.scan().devices[0]).is_err());
    fs::remove_dir_all(duplicate).unwrap();
    let mut snapshot = t.scan();
    let d = &mut snapshot.devices[0];
    assert!(probe(d).is_ok());
    d.interfaces[0].sysfs = t.0.join("unrelated/input/input4");
    assert!(probe(d).is_err());
    fs::write(dir.join("capabilities/ev"), "100017").unwrap();
    assert!(probe(&t.scan().devices[0]).is_err());
}

#[test]
fn managed_bluetooth_reconnects_with_new_nodes_fresh_filters_and_no_stuck_modifier() {
    use afsun::hardware::{RemoteDriver, inventory::Driver};
    let t = Tree::new();
    let addr = "aa:11:22:33:44:55";
    bluetooth_remote(&t, "bt", "event9", addr);
    keyboard(&t, "usb-1", "event4", "wired");
    let path = t.0.join("config.toml");
    let scan = t.scan();
    let bt = &scan.devices[0];
    assert!(RemoteDriver::supports(bt));
    assert!(RemoteDriver::select(&scan).unwrap().is_none());
    let id = devices::id(bt).unwrap();
    let wired = devices::id(&scan.devices[1]).unwrap();
    let cfg = devices::edit(&Config::initial().unwrap(), &scan, "enable", &wired).unwrap();
    assert!(
        devices::command_at(
            &cfg,
            &["enable", &id, "--allow-location-identity"],
            &path,
            &t.0
        )
        .is_err()
    );
    devices::command_at(&cfg, &["enable", &id], &path, &t.0).unwrap();
    let cfg = Config::load(&path).unwrap();
    let mut invalid = cfg.clone();
    invalid.devices.as_mut().unwrap()[1].identity_policy = devices::IdentityPolicy::Serial;
    assert!(invalid.save(&path).is_err());
    assert!(Config::load(&path).unwrap() == cfg);

    let mut fleet = Fleet::new();
    fleet.reconcile(&cfg, &scan, |d| {
        if d.identity.bus == Some(5) {
            Err(io::ErrorKind::ResourceBusy.into())
        } else {
            Ok(())
        }
    });
    assert!(fleet.active.contains_key(&wired) && fleet.waiting.contains_key(&id));
    fleet.reconcile(&cfg, &scan, |_| Ok(()));
    let engine = &mut fleet.active.get_mut(&id).unwrap().engine;
    assert!(engine.activate("+", 1).unwrap().is_some());
    let held = engine.press("K5", 2).unwrap();
    assert_eq!(
        fleet.owners.merge(&id, held),
        [Event::Key(KeyCode::KEY_LEFTCTRL, true)]
    );
    fs::remove_dir_all(t.0.join("class/input/event9")).unwrap();
    assert_eq!(
        fleet.reconcile(&cfg, &t.scan(), |_| panic!()),
        [Event::Key(KeyCode::KEY_LEFTCTRL, false)]
    );
    assert!(fleet.active.contains_key(&wired));
    bluetooth_remote(&t, "new", "event22", "aa:11:22:33:44:56");
    fleet.reconcile(&cfg, &t.scan(), |_| panic!("different Bluetooth address"));
    fs::remove_dir_all(t.0.join("class/input/event22")).unwrap();
    bluetooth_remote(&t, "again", "event31", addr);
    let raw = t.0.join("again/hidraw");
    fs::rename(raw.join("hidraw77"), raw.join("hidraw3")).unwrap();
    let fresh = t.scan();
    fleet.reconcile(&cfg, &fresh, |d| {
        assert_eq!(devices::id(d).unwrap(), id);
        let (event, raw) = RemoteDriver::managed_interface(d)?;
        assert!(event.ends_with("event31") && raw.ends_with("hidraw3"));
        assert_eq!(RemoteDriver::resolve(bt, &fresh)?.0.node, event);
        Ok(())
    });
    let engine = &mut fleet.active.get_mut(&id).unwrap().engine;
    assert!(engine.activate("-", 3).unwrap().is_some());
    let held = engine.press("K5", 4).unwrap();
    fleet.owners.merge(&id, held);
    let disabled = devices::edit(&cfg, &fresh, "disable", &id).unwrap();
    assert_eq!(
        fleet.configure(&disabled),
        [Event::Key(KeyCode::KEY_LEFTCTRL, false)]
    );
    let forgotten = devices::edit(&disabled, &fresh, "forget", &id).unwrap();
    assert_eq!(forgotten.devices.unwrap().len(), 1);
    assert!(fleet.active.contains_key(&wired));
}

#[test]
fn vendor_mode_transition_reopens_only_selected_remote_and_preserves_other_sessions() {
    let tree = Tree::new();
    managed_remote(&tree, "a", "event1", "hidraw5", "first");
    managed_remote(&tree, "b", "event2", "hidraw6", "second");
    let snapshot = tree.scan();
    let first = devices::id(&snapshot.devices[0]).unwrap();
    let second = devices::id(&snapshot.devices[1]).unwrap();
    let cfg = devices::edit(&Config::initial().unwrap(), &snapshot, "enable", &first).unwrap();
    let cfg = devices::edit(&cfg, &snapshot, "enable", &second).unwrap();
    let mut fleet = Fleet::new();
    let mut opened = Vec::new();
    fleet.reconcile_selected(&cfg, &snapshot, |device, mode| {
        opened.push((devices::id(device).unwrap(), mode));
        Ok(opened.len())
    });
    assert_eq!(opened.len(), 2);
    let unrelated_source = fleet.active[&second].source;

    let path = tree.0.join("remote-mode.toml");
    cfg.save(&path).unwrap();
    let (_, selected) =
        devices::command_at(&cfg, &["driver-mode", &first, "vendor"], &path, &tree.0).unwrap();
    let selected = selected.unwrap();
    assert_eq!(
        Config::load(&path).unwrap().devices.as_ref().unwrap()[0].remote_mode,
        devices::RemoteMode::Vendor
    );
    assert!(fleet.configure(&selected).is_empty());
    assert!(!fleet.active.contains_key(&first));
    assert_eq!(fleet.active[&second].source, unrelated_source);
    let failed_mode = fleet.reconcile_selected(&selected, &snapshot, |_, mode| {
        assert_eq!(mode, devices::RemoteMode::Vendor);
        Err(io::Error::other("simulated vendor activation failure"))
    });
    assert!(failed_mode.is_empty());
    assert!(!fleet.active.contains_key(&first));
    assert!(fleet.waiting[&first].contains("simulated vendor activation failure"));
    assert_eq!(fleet.active[&second].source, unrelated_source);
    fleet.reconcile_selected(&selected, &snapshot, |device, mode| {
        opened.push((devices::id(device).unwrap(), mode));
        Ok(opened.len())
    });
    assert_eq!(fleet.active[&first].source, 3);
    assert_eq!(fleet.active[&second].source, unrelated_source);
    assert_eq!(opened[2], (first.clone(), devices::RemoteMode::Vendor));
    assert!(fleet.status(Some(&first)).contains("driver_mode=vendor"));

    let standard = devices::target_remote_mode_edit(&selected, &first, "standard-hid").unwrap();
    fleet.configure(&standard);
    assert!(!fleet.active.contains_key(&first));
    assert_eq!(fleet.active[&second].source, unrelated_source);
}

#[test]
fn atomic_save_preserves_owner_group_and_private_access() {
    use std::os::unix::fs::MetadataExt;
    let t = Tree::new();
    let path = t.0.join("config.toml");
    let mut cfg = Config::initial().unwrap();
    cfg.create(&path).unwrap();
    for mode in [0o600, 0o400, 0o644] {
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        let before = fs::metadata(&path).unwrap();
        cfg.log_limit += 1;
        cfg.save(&path).unwrap();
        let after = fs::metadata(&path).unwrap();
        assert_ne!(before.ino(), after.ino());
        assert_eq!((after.uid(), after.gid()), (before.uid(), before.gid()));
        assert_eq!(after.mode() & 0o777, mode & 0o600);
        assert!(Config::load(&path).unwrap() == cfg);
    }
}

#[test]
fn unsafe_atomic_targets_are_rejected_without_changing_original() {
    let t = Tree::new();
    let path = t.0.join("config.toml");
    let mut cfg = Config::initial().unwrap();
    cfg.create(&path).unwrap();
    let original = fs::read(&path).unwrap();
    cfg.log_limit += 1;
    let link = t.0.join("alias");
    symlink(&path, &link).unwrap();
    assert!(cfg.save(&link).is_err());
    fs::remove_file(&link).unwrap();
    symlink(&t.0, &link).unwrap();
    assert!(cfg.save(&link.join("config.toml")).is_err());
    assert!(cfg.save(&t.0.join("class")).is_err());
    fs::remove_file(&link).unwrap();
    fs::hard_link(&path, &link).unwrap();
    assert!(cfg.save(&path).is_err());
    assert_eq!(fs::read(&path).unwrap(), original);
}
