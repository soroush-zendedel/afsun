use afsun::{
    config::Config,
    engine::{
        Engine,
        Event::{self, *},
    },
    hardware::{
        inventory::{
            Input,
            Pointer::{self, *},
        },
        mouse::Decoder,
    },
};
use evdev::KeyCode as K;
fn engine(bindings: &[(&str, &str)]) -> Engine {
    let mut cfg = Config::initial().unwrap();
    for (k, v) in bindings {
        cfg.profiles[0].groups[0]
            .buttons
            .insert((*k).into(), (*v).into());
    }
    cfg.validate().unwrap();
    Engine::new(cfg)
}
fn button(k: K, down: bool) -> Pointer {
    Button { code: k.0, down }
}
fn wheel(code: u16, value: i32, us: u64) -> Pointer {
    Wheel {
        code,
        value,
        us,
        fine_axis: false,
    }
}
fn run(e: &mut Engine, f: Vec<Pointer>) -> Vec<Event> {
    e.pointer_frame(f).unwrap().1
}

#[test]
fn report_boundaries_motion_and_drag_are_preserved() {
    let mut d = Decoder::default();
    let mut e = engine(&[]);
    let mut frames = vec![];
    for (t, c, v) in [
        (2, 0, -12),
        (1, 272, 1),
        (1, 272, 1),
        (2, 1, 37),
        (0, 0, 0),
        (2, 0, 101),
        (2, 1, -1),
        (0, 0, 0),
        (1, 272, 0),
        (1, 272, 0),
        (0, 0, 0),
    ] {
        if let Some(Input::PointerFrame(f)) = d.decode(t, c, v, 1).unwrap() {
            frames.push(run(&mut e, f));
        }
    }
    assert_eq!(
        frames,
        vec![
            vec![
                Relative(0, -12),
                Key(K::BTN_LEFT, true),
                Relative(1, 37),
                FrameEnd
            ],
            vec![Relative(0, 101), Relative(1, -1), FrameEnd],
            vec![Key(K::BTN_LEFT, false), FrameEnd]
        ]
    );
    assert!(d.decode(0, 3, 0, 0).is_err());
    assert!(d.decode(1, 30, 1, 0).is_err());
}

#[test]
fn all_supported_buttons_round_trip_and_release_once() {
    let mut e = engine(&[]);
    for n in 272..=279 {
        let k = K(n);
        assert_eq!(
            run(
                &mut e,
                vec![button(k, true), button(k, true), button(k, false)]
            ),
            [Key(k, true), Key(k, false), FrameEnd]
        );
    }
    assert!(e.release_all().is_empty());
}

#[test]
fn mapped_buttons_replace_sources_and_preserve_shared_holds() {
    let mut e = engine(&[
        ("BTN_SIDE", "Ctrl+Z"),
        ("BTN_EXTRA", "Ctrl+Shift+Z"),
        ("BTN_MIDDLE", "BTN_RIGHT"),
        ("BTN_LEFT", "disabled"),
    ]);
    assert_eq!(
        run(
            &mut e,
            vec![
                button(K::BTN_LEFT, true),
                button(K::BTN_SIDE, true),
                button(K::BTN_EXTRA, true),
                button(K::BTN_MIDDLE, true)
            ]
        ),
        [
            Key(K::KEY_LEFTCTRL, true),
            Key(K::KEY_Z, true),
            Key(K::KEY_LEFTSHIFT, true),
            Key(K::BTN_RIGHT, true),
            FrameEnd
        ]
    );
    assert_eq!(run(&mut e, vec![button(K::BTN_SIDE, false)]), [FrameEnd]);
    assert_eq!(
        e.release_all(),
        [
            Key(K::BTN_RIGHT, false),
            Key(K::KEY_LEFTSHIFT, false),
            Key(K::KEY_Z, false),
            Key(K::KEY_LEFTCTRL, false)
        ]
    );
    assert!(e.release_all().is_empty());
}

#[test]
fn native_wheels_keep_both_representations_and_independent_axes() {
    let mut e = engine(&[]);
    assert_eq!(
        run(
            &mut e,
            vec![
                wheel(8, 1, 0),
                wheel(11, 120, 0),
                wheel(12, -120, 1),
                wheel(6, -1, 1)
            ]
        ),
        [
            Relative(8, 1),
            Relative(11, 120),
            Relative(12, -120),
            Relative(6, -1),
            FrameEnd
        ]
    );
    assert_eq!(
        run(
            &mut e,
            vec![
                wheel(8, -1, 9999),
                wheel(11, -120, 9999),
                wheel(12, 120, 9999),
                wheel(6, 1, 9999)
            ]
        ),
        [FrameEnd]
    );
    assert_eq!(
        run(&mut e, vec![wheel(8, -1, 10000), wheel(11, -120, 10000)]),
        [Relative(8, -1), Relative(11, -120), FrameEnd]
    );
    assert_eq!(
        run(&mut e, vec![wheel(6, 1, 10001)]),
        [Relative(6, 1), Relative(12, 120), FrameEnd]
    );
    assert_eq!(
        run(&mut engine(&[]), vec![wheel(8, -1, 1)]),
        [Relative(8, -1), Relative(11, -120), FrameEnd]
    );
}

#[test]
fn paired_wheel_triggers_once_and_fractions_accumulate() {
    let mut e = engine(&[
        ("WHEEL_UP", "Ctrl+KPPlus"),
        ("WHEEL_RIGHT", "Space"),
        ("WHEEL_DOWN", "disabled"),
    ]);
    assert_eq!(run(&mut e, vec![wheel(11, 60, 0)]), [FrameEnd]);
    let (actions, events) = e
        .pointer_frame(vec![
            wheel(8, 1, 1),
            wheel(11, 60, 1),
            wheel(6, 1, 2),
            wheel(12, 120, 2),
        ])
        .unwrap();
    assert_eq!(actions, ["Ctrl+KPPlus", "Space"]);
    assert_eq!(
        events,
        [
            Key(K::KEY_LEFTCTRL, true),
            Key(K::KEY_KPPLUS, true),
            Key(K::KEY_KPPLUS, false),
            Key(K::KEY_LEFTCTRL, false),
            Key(K::KEY_SPACE, true),
            Key(K::KEY_SPACE, false),
            FrameEnd
        ]
    );
    assert_eq!(run(&mut e, vec![wheel(8, -1, 20000)]), [FrameEnd]);
    assert!(e.release_all().is_empty());
}

#[test]
fn wheel_mapped_mouse_buttons_emit_separate_complete_click_edges() {
    for (control, action, expected) in [
        ("WHEEL_UP", "Mouse.LeftClick", K::BTN_LEFT),
        ("WHEEL_DOWN", "Mouse.LeftClick", K::BTN_LEFT),
        ("WHEEL_UP", "Mouse.RightClick", K::BTN_RIGHT),
        ("WHEEL_DOWN", "Mouse.RightClick", K::BTN_RIGHT),
        ("WHEEL_UP", "Mouse.MiddleClick", K::BTN_MIDDLE),
        ("WHEEL_DOWN", "Mouse.MiddleClick", K::BTN_MIDDLE),
    ] {
        let mut e = engine(&[(control, action)]);
        let value = if control == "WHEEL_UP" { 1 } else { -1 };
        assert_eq!(
            run(&mut e, vec![wheel(8, value, 0)]),
            [
                Key(expected, true),
                FrameEnd,
                Key(expected, false),
                FrameEnd
            ],
            "{control} -> {action} must be a complete click"
        );
    }
}

#[test]
fn wheel_cycles_advance_once_for_high_resolution_pair_and_preserve_pointer_motion() {
    let mut cfg = Config::initial().unwrap();
    cfg.profiles[0].groups[0].cycles.insert(
        "WHEEL_UP".into(),
        vec!["Mouse.ScrollUp".into(), "Mouse.ScrollDown".into()],
    );
    cfg.validate().unwrap();
    let mut engine = Engine::new(cfg);
    let (_, output) = engine
        .pointer_frame_at(
            vec![
                Motion { axis: 0, delta: 7 },
                wheel(8, 1, 0),
                Wheel {
                    code: 11,
                    value: 120,
                    us: 0,
                    fine_axis: true,
                },
            ],
            0,
        )
        .unwrap();
    assert_eq!(
        output,
        [Event::Relative(0, 7), Event::Scroll(0, 1), Event::FrameEnd]
    );
    assert_eq!(
        run(&mut engine, vec![wheel(8, 1, 20_000)]),
        [Event::Scroll(0, -1), Event::FrameEnd]
    );
}

#[test]
fn wheel_reversal_filtered_before_activation_does_not_consume_cycle_step() {
    let mut cfg = Config::initial().unwrap();
    cfg.profiles[0].groups[0].cycles.insert(
        "WHEEL_UP".into(),
        vec!["Mouse.ScrollUp".into(), "Mouse.ScrollRight".into()],
    );
    cfg.profiles[0].groups[0].cycles.insert(
        "WHEEL_DOWN".into(),
        vec!["Mouse.ScrollDown".into(), "Mouse.ScrollLeft".into()],
    );
    let mut engine = Engine::new(cfg);
    assert_eq!(
        run(&mut engine, vec![wheel(8, 1, 0)]),
        [Event::Scroll(0, 1), Event::FrameEnd]
    );
    assert_eq!(
        run(&mut engine, vec![wheel(8, -1, 5_000)]),
        [Event::FrameEnd]
    );
    assert_eq!(
        run(&mut engine, vec![wheel(8, 1, 6_000)]),
        [Event::Scroll(1, 0), Event::FrameEnd]
    );
}

#[test]
fn wizard_and_cli_mouse_click_names_resolve_to_the_same_action() {
    use afsun::{
        devices::{IdentityPolicy, SavedDevice, command_at, target_binding_edit},
        engine::action,
    };
    use std::{collections::BTreeMap, path::Path};

    let id = "0003-03f0-094a-s73657269616c313233";
    let mut cfg = Config::initial().unwrap();
    cfg.devices = Some(vec![SavedDevice {
        id: id.into(),
        identity_policy: IdentityPolicy::Serial,
        driver: "usb-mouse".into(),
        remote_mode: Default::default(),
        name: "Fixture mouse".into(),
        enabled: true,
        profile: cfg.active_profile.clone(),
        profile_order: Vec::new(),
        profile_overrides: Default::default(),
        group: None,
        dial: None,
        bindings: BTreeMap::new(),
        repeat: BTreeMap::new(),
        cycles: BTreeMap::new(),
        macros: BTreeMap::new(),
        disabled_cycles: Default::default(),
        cycle_repeat: Default::default(),
        reversal_ms: None,
    }]);

    // The wizard sends this same device-targeted `bind` operation after
    // confirmation; the CLI follows command_at directly.
    let wizard_config = target_binding_edit(&cfg, id, "WHEEL_UP", Some("Mouse.LeftClick")).unwrap();
    let path = std::env::temp_dir().join(format!("afsun-wheel-click-{}.toml", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let (_, cli_config) = command_at(
        &cfg,
        &["bind", id, "WHEEL_UP", "Mouse.LeftClick"],
        &path,
        Path::new("/sys"),
    )
    .unwrap();
    std::fs::remove_file(path).unwrap();
    let cli_config = cli_config.unwrap();
    assert_eq!(
        wizard_config.devices.as_ref().unwrap()[0]
            .bindings
            .get("WHEEL_UP"),
        cli_config.devices.as_ref().unwrap()[0]
            .bindings
            .get("WHEEL_UP")
    );
    assert!(
        matches!(action("Mouse.LeftClick").unwrap(), afsun::engine::Action::Keys(keys) if keys == [K::BTN_LEFT])
    );

    let mut wizard_engine =
        Engine::new(wizard_config.devices.as_ref().unwrap()[0].configuration(&wizard_config));
    let mut cli_engine =
        Engine::new(cli_config.devices.as_ref().unwrap()[0].configuration(&cli_config));
    let expected = [
        Key(K::BTN_LEFT, true),
        FrameEnd,
        Key(K::BTN_LEFT, false),
        FrameEnd,
    ];
    assert_eq!(run(&mut wizard_engine, vec![wheel(8, 1, 0)]), expected);
    assert_eq!(run(&mut cli_engine, vec![wheel(8, 1, 0)]), expected);
}

#[test]
fn wheel_button_clicks_handle_multiple_steps_and_paired_reports_once() {
    let mut conventional = engine(&[("WHEEL_UP", "BTN_LEFT")]);
    let events = run(&mut conventional, vec![wheel(8, 3, 0)]);
    assert_eq!(
        events,
        [
            Key(K::BTN_LEFT, true),
            FrameEnd,
            Key(K::BTN_LEFT, false),
            Key(K::BTN_LEFT, true),
            FrameEnd,
            Key(K::BTN_LEFT, false),
            Key(K::BTN_LEFT, true),
            FrameEnd,
            Key(K::BTN_LEFT, false),
            FrameEnd,
        ]
    );

    let mut high_resolution = engine(&[("WHEEL_UP", "Mouse.LeftClick")]);
    let (_, events) = high_resolution
        .pointer_frame(vec![wheel(8, 2, 0), wheel(11, 240, 0)])
        .unwrap();
    assert_eq!(
        events,
        [
            Key(K::BTN_LEFT, true),
            FrameEnd,
            Key(K::BTN_LEFT, false),
            Key(K::BTN_LEFT, true),
            FrameEnd,
            Key(K::BTN_LEFT, false),
            FrameEnd,
        ],
        "the conventional companion is suppressed and high-resolution steps are retained"
    );
}

#[test]
fn wheel_click_keeps_reversal_filter_and_suppresses_native_scroll() {
    let mut e = engine(&[("WHEEL_UP", "Mouse.LeftClick"), ("WHEEL_DOWN", "BTN_RIGHT")]);
    assert_eq!(
        run(&mut e, vec![wheel(8, 1, 0)]),
        [
            Key(K::BTN_LEFT, true),
            FrameEnd,
            Key(K::BTN_LEFT, false),
            FrameEnd
        ]
    );
    assert_eq!(run(&mut e, vec![wheel(8, -1, 9_999)]), [FrameEnd]);
    assert_eq!(
        run(&mut e, vec![wheel(8, -1, 10_000)]),
        [
            Key(K::BTN_RIGHT, true),
            FrameEnd,
            Key(K::BTN_RIGHT, false),
            FrameEnd
        ]
    );
}

#[test]
fn holding_a_mouse_button_repeats_its_action_until_release() {
    let mut cfg = Config::initial().unwrap();
    cfg.profiles[0].groups[0]
        .buttons
        .insert("BTN_LEFT".into(), "Mouse.ScrollUp".into());
    cfg.profiles[0].groups[0].repeat.insert(
        "BTN_LEFT".into(),
        afsun::config::RepeatPolicy::enabled(100, 100),
    );
    cfg.validate().unwrap();
    let mut e = Engine::new(cfg);
    let (_, press) = e
        .pointer_frame_at(vec![button(K::BTN_LEFT, true)], 50)
        .unwrap();
    assert_eq!(press, [Scroll(0, 1), FrameEnd]);
    assert!(e.advance_time(100_049).unwrap().is_empty());
    assert_eq!(e.advance_time(100_050).unwrap(), [Scroll(0, 1)]);
    assert_eq!(e.advance_time(200_050).unwrap(), [Scroll(0, 1)]);
    let (_, release) = e
        .pointer_frame_at(vec![button(K::BTN_LEFT, false)], 200_051)
        .unwrap();
    assert_eq!(release, [FrameEnd]);
    assert!(e.advance_time(400_000).unwrap().is_empty());
}

#[test]
fn repeated_mouse_button_actions_keep_complete_pointer_frames() {
    let mut cfg = Config::initial().unwrap();
    cfg.profiles[0].groups[0]
        .buttons
        .insert("BTN_SIDE".into(), "Mouse.LeftClick".into());
    cfg.profiles[0].groups[0].repeat.insert(
        "BTN_SIDE".into(),
        afsun::config::RepeatPolicy::enabled(10, 100),
    );
    cfg.validate().unwrap();
    let mut e = Engine::new(cfg);
    assert_eq!(
        e.pointer_frame_at(vec![button(K::BTN_SIDE, true)], 0)
            .unwrap()
            .1,
        [
            Key(K::BTN_LEFT, true),
            FrameEnd,
            Key(K::BTN_LEFT, false),
            FrameEnd
        ]
    );
    assert!(e.advance_time(9_999).unwrap().is_empty());
    assert_eq!(
        e.advance_time(10_000).unwrap(),
        [Key(K::BTN_LEFT, true), FrameEnd, Key(K::BTN_LEFT, false)]
    );
    assert_eq!(
        e.pointer_frame_at(vec![button(K::BTN_SIDE, false)], 1)
            .unwrap()
            .1,
        [FrameEnd]
    );
    assert!(e.advance_time(100_000).unwrap().is_empty());
}

#[test]
fn wheel_actions_use_configured_filter_and_keep_drag_on_group_switch() {
    let mut e = engine(&[("WHEEL_UP", "F13"), ("WHEEL_DOWN", "group.next")]);
    run(&mut e, vec![button(K::BTN_LEFT, true), wheel(8, 1, 0)]);
    assert_eq!(run(&mut e, vec![wheel(8, -1, 9999)]), [FrameEnd]);
    assert!(e.status().contains("drawing"));
    e.cfg.wheel_reversal_ms = 0;
    assert_eq!(run(&mut e, vec![wheel(8, -1, 9999)]), [FrameEnd]);
    assert!(e.status().contains("navigation"));
    assert_eq!(e.release_all(), [Key(K::BTN_LEFT, false)]);
}

#[test]
fn separate_conventional_companion_cannot_trigger_a_second_mapping() {
    let mut d = Decoder::for_axes(&[0, 1, 8, 11].into());
    let mut e = engine(&[("WHEEL_UP", "Space")]);
    for (code, value, count) in [(11, 120, 1), (8, 1, 0)] {
        d.decode(2, code, value, 0).unwrap();
        let Some(Input::PointerFrame(frame)) = d.decode(0, 0, 0, 0).unwrap() else {
            panic!()
        };
        assert_eq!(e.pointer_frame(frame).unwrap().0.len(), count);
    }
    assert!(d.decode(2, 8, i32::MIN, 0).is_err());
}

#[test]
fn paired_group_switch_does_not_leak_the_conventional_scroll() {
    let mut e = engine(&[("WHEEL_UP", "group.next")]);
    let (actions, events) = e
        .pointer_frame(vec![wheel(11, 120, 1), wheel(8, 1, 1)])
        .unwrap();
    assert_eq!(actions, ["group.next"]);
    assert_eq!(events, [FrameEnd]);
}
