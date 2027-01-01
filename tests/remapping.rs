use afsun::{
    config::{Config, DEFAULT},
    engine::{
        Engine,
        Event::{Key, Repeat, Scroll},
        Filter,
    },
    hardware::Decoder,
};
use evdev::KeyCode as K;

#[test]
fn canonical_internal_action_registry_matches_the_engine_parser() {
    let names = afsun::engine::internal_action_names(true);
    assert_eq!(names.len(), 15);
    for name in names {
        assert!(afsun::engine::action(name).is_ok(), "{name}");
    }
    let without_dial = afsun::engine::internal_action_names(false);
    assert_eq!(without_dial.len(), 13);
    assert!(without_dial.iter().all(|name| !name.starts_with("dial.")));
}

fn engine() -> Engine {
    Engine::new(Config::parse(DEFAULT).unwrap())
}

#[test]
fn observed_usb_buttons_round_trip_and_neutral_never_press_center() {
    let mut d = Decoder::default();
    let buttons = [
        (1, 0x1d),
        (2, 0),
        (1, 0x12),
        (0, 0x2c),
        (1, 0),
        (1, 0x11),
        (4, 0),
        (0, 0x3e),
        (3, 0x1d),
        (1, 0x16),
    ];
    for (i, (modifier, usage)) in buttons.into_iter().enumerate() {
        let key = format!("K{}", i + 1);
        let data = [6, modifier, usage, 0, 0, 0, 0, 0];
        assert_eq!(d.decode(&data).unwrap(), [(key.as_str(), true)]);
        assert!(d.decode(&data).unwrap().is_empty());
        assert_eq!(
            d.decode(&[6, 0, 0, 0, 0, 0, 0, 0]).unwrap(),
            [(key.as_str(), false)]
        );
        assert!(d.decode(&[6, 0, 0, 0, 0, 0, 0, 0]).unwrap().is_empty());
    }
    assert!(d.decode(&[6]).is_err());
    assert!(d.decode(&[9, 1, 1]).unwrap().is_empty());
    for (usage, sign) in [(0x57, "+"), (0x57, "+"), (0x56, "-")] {
        assert_eq!(
            d.decode(&[6, 1, usage, 0, 0, 0, 0, 0]).unwrap(),
            [(sign, true)]
        )
    }
}

#[test]
fn shared_modifiers_survive_release_and_disconnect_resets_state() {
    let mut e = engine();
    e.cfg.profiles[0].groups[0]
        .buttons
        .insert("K1".into(), "Ctrl+F13".into());
    assert_eq!(
        e.press("K1", 0).unwrap(),
        [Key(K::KEY_LEFTCTRL, true), Key(K::KEY_F13, true)]
    );
    assert_eq!(e.press("K3", 1).unwrap(), [Key(K::KEY_O, true)]);
    assert_eq!(e.up("K1"), [Key(K::KEY_F13, false)]);
    assert_eq!(
        e.release_all(),
        [Key(K::KEY_O, false), Key(K::KEY_LEFTCTRL, false)]
    );
    assert!(e.release_all().is_empty());
    assert_eq!(e.press("K3", 2).unwrap().len(), 2);
}
#[test]
fn center_cycles_once_per_press_without_altering_button_group() {
    let mut e = engine();
    e.press("K2", 0).unwrap();
    for mode in ["scroll", "volume", "zoom"] {
        for _ in 0..2 {
            assert!(e.press("DIAL_PRESS", 1).unwrap().is_empty());
        }
        assert_eq!(e.cfg.profiles[0].mode, mode);
        assert_eq!(e.cfg.profiles[0].group, "drawing");
        e.up("DIAL_PRESS");
    }
    assert_eq!(e.up("K2"), [Key(K::KEY_LEFTSHIFT, false)]);
}
#[test]
fn custom_center_and_group_changes_leave_scroll_active() {
    let mut e = engine();
    e.cfg.profiles[0].center = "Enter".into();
    e.select("dial", "scroll").unwrap();
    assert_eq!(e.press("DIAL_PRESS", 0).unwrap(), [Key(K::KEY_ENTER, true)]);
    assert_eq!(e.up("DIAL_PRESS"), [Key(K::KEY_ENTER, false)]);
    e.select("group", "next").unwrap();
    assert_eq!(e.press("+", 10_000).unwrap(), [Scroll(0, -1)]);
    assert_eq!(e.press("-", 20_000).unwrap(), [Scroll(0, 1)]);
}
#[test]
fn invalid_actions_selections_versions_and_duplicate_names_fail() {
    for text in [
        DEFAULT.replace("F13", "Ctrl+Bogus"),
        DEFAULT.replace("K5 =", "K12 ="),
        DEFAULT.replace("version = 1", "version = 9"),
        DEFAULT.replace("name = \"volume\"", "name = \"zoom\""),
        DEFAULT.replace("mode = \"zoom\"", "mode = \"unknown\""),
    ] {
        assert!(Config::parse(&text).is_err())
    }
}

#[test]
fn hold_repeat_uses_delay_and_interval_then_stops_on_release() {
    let mut cfg = Config::initial().unwrap();
    cfg.profiles[0].groups[0]
        .buttons
        .insert("K1".into(), "Mouse.ScrollUp".into());
    cfg.profiles[0].groups[0]
        .repeat
        .insert("K1".into(), afsun::config::RepeatPolicy::enabled(300, 100));
    cfg.validate().unwrap();
    let restored = Config::parse(&toml::to_string(&cfg).unwrap()).unwrap();
    assert_eq!(
        restored.profiles[0].groups[0].repeat["K1"].repeat_delay_ms,
        300
    );
    let mut engine = Engine::new(cfg);

    assert_eq!(engine.press("K1", 0).unwrap(), [Scroll(0, 1)]);
    assert!(engine.advance_time(299_999).unwrap().is_empty());
    assert_eq!(engine.advance_time(300_000).unwrap(), [Scroll(0, 1)]);
    assert!(engine.advance_time(399_999).unwrap().is_empty());
    assert_eq!(engine.advance_time(400_000).unwrap(), [Scroll(0, 1)]);
    assert!(engine.up("K1").is_empty());
    assert!(engine.advance_time(1_000_000).unwrap().is_empty());
}

#[test]
fn hold_repeat_taps_keyboard_actions_and_ignores_native_repeat() {
    use afsun::hardware::inventory::{Control, Input};
    let mut cfg = Config::initial().unwrap();
    cfg.profiles[0].groups[0]
        .buttons
        .insert("KEY_A".into(), "KEY_B".into());
    cfg.profiles[0].groups[0]
        .repeat
        .insert("KEY_A".into(), afsun::config::RepeatPolicy::enabled(50, 20));
    cfg.validate().unwrap();
    let mut engine = Engine::new(cfg);

    assert_eq!(
        engine
            .keyboard(Input::Press(Control::Key(30)), 10)
            .unwrap()
            .1,
        [Key(K::KEY_B, true), Key(K::KEY_B, false)]
    );
    assert!(
        engine
            .keyboard(Input::Repeat(Control::Key(30)), 20)
            .unwrap()
            .1
            .is_empty()
    );
    assert!(engine.advance_time(50_009).unwrap().is_empty());
    assert_eq!(
        engine.advance_time(50_010).unwrap(),
        [Key(K::KEY_B, true), Key(K::KEY_B, false)]
    );
    assert_eq!(
        engine
            .keyboard(Input::Release(Control::Key(30)), 60_001)
            .unwrap()
            .1,
        []
    );
    assert!(engine.advance_time(100_000).unwrap().is_empty());
}

#[test]
fn hold_repeat_does_not_catch_up_after_a_delayed_poll() {
    let mut cfg = Config::initial().unwrap();
    cfg.profiles[0].groups[0]
        .buttons
        .insert("K1".into(), "Mouse.ScrollDown".into());
    cfg.profiles[0].groups[0]
        .repeat
        .insert("K1".into(), afsun::config::RepeatPolicy::enabled(10, 10));
    cfg.validate().unwrap();
    let mut engine = Engine::new(cfg);
    engine.press("K1", 0).unwrap();
    assert_eq!(engine.advance_time(1_000_000).unwrap(), [Scroll(0, -1)]);
    assert!(engine.advance_time(1_000_000).unwrap().is_empty());
    assert_eq!(engine.advance_time(1_010_000).unwrap(), [Scroll(0, -1)]);
}

#[test]
fn invalid_repeat_policies_and_actions_are_rejected() {
    let mut cfg = Config::initial().unwrap();
    cfg.profiles[0].groups[0]
        .buttons
        .insert("WHEEL_UP".into(), "Mouse.ScrollUp".into());
    cfg.profiles[0].groups[0].repeat.insert(
        "WHEEL_UP".into(),
        afsun::config::RepeatPolicy::enabled(300, 100),
    );
    assert!(cfg.validate().is_err(), "wheel events cannot be held");

    cfg.profiles[0].groups[0].repeat.clear();
    cfg.profiles[0].groups[0]
        .buttons
        .insert("K1".into(), "group.next".into());
    cfg.profiles[0].groups[0]
        .repeat
        .insert("K1".into(), afsun::config::RepeatPolicy::enabled(300, 100));
    assert!(
        cfg.validate().is_err(),
        "state-changing actions are not repeatable"
    );

    cfg.profiles[0].groups[0]
        .buttons
        .insert("K1".into(), "Mouse.ScrollUp".into());
    cfg.profiles[0].groups[0]
        .repeat
        .insert("K1".into(), afsun::config::RepeatPolicy::enabled(300, 0));
    assert!(cfg.validate().is_err(), "interval must be nonzero");
}

#[test]
fn cyclic_remote_buttons_wrap_and_ignore_release_and_duplicate_activation() {
    let mut cfg = Config::parse(DEFAULT).unwrap();
    cfg.profiles[0].groups[0]
        .cycles
        .insert("K1".into(), vec!["Ctrl+Z".into(), "Ctrl+Shift+Z".into()]);
    cfg.validate().unwrap();
    let mut engine = Engine::new(cfg);
    assert_eq!(
        engine.press("K1", 0).unwrap(),
        [Key(K::KEY_LEFTCTRL, true), Key(K::KEY_Z, true)]
    );
    assert!(
        engine.press("K1", 1).unwrap().is_empty(),
        "duplicate held reports do not advance"
    );
    assert_eq!(
        engine.up("K1"),
        [Key(K::KEY_Z, false), Key(K::KEY_LEFTCTRL, false)]
    );
    assert_eq!(
        engine.press("K1", 2).unwrap(),
        [
            Key(K::KEY_LEFTCTRL, true),
            Key(K::KEY_LEFTSHIFT, true),
            Key(K::KEY_Z, true)
        ]
    );
    engine.up("K1");
    assert_eq!(
        engine.press("K1", 3).unwrap(),
        [Key(K::KEY_LEFTCTRL, true), Key(K::KEY_Z, true)],
        "cycle wraps to its first action"
    );
}

#[test]
fn shared_profile_cycle_positions_are_independent_per_device_engine() {
    let mut cfg = Config::parse(DEFAULT).unwrap();
    cfg.profiles[0].groups[0]
        .cycles
        .insert("K1".into(), vec!["KEY_A".into(), "KEY_B".into()]);
    let mut device_a = Engine::new(cfg.clone());
    let mut device_b = Engine::new(cfg);
    assert_eq!(device_a.press("K1", 0).unwrap(), [Key(K::KEY_A, true)]);
    device_a.up("K1");
    assert_eq!(device_a.press("K1", 1).unwrap(), [Key(K::KEY_B, true)]);
    assert_eq!(device_b.press("K1", 2).unwrap(), [Key(K::KEY_A, true)]);
}

#[test]
fn editing_an_active_cycle_resets_its_runtime_position_to_first_action() {
    let mut cfg = Config::parse(DEFAULT).unwrap();
    cfg.profiles[0].groups[0]
        .cycles
        .insert("K1".into(), vec!["KEY_A".into(), "KEY_B".into()]);
    let mut engine = Engine::new(cfg.clone());
    assert_eq!(engine.press("K1", 0).unwrap(), [Key(K::KEY_A, true)]);
    engine.up("K1");
    assert_eq!(engine.press("K1", 1).unwrap(), [Key(K::KEY_B, true)]);
    engine.up("K1");

    cfg.profiles[0].groups[0]
        .cycles
        .insert("K1".into(), vec!["KEY_C".into(), "KEY_D".into()]);
    engine.configure(cfg);
    assert_eq!(engine.press("K1", 2).unwrap(), [Key(K::KEY_C, true)]);
}

#[test]
fn cyclic_keyboard_ignores_native_repeat_and_resets_after_selection_change() {
    use afsun::hardware::inventory::{Control, Input};
    let mut cfg = Config::parse(DEFAULT).unwrap();
    cfg.profiles[0].groups[0]
        .cycles
        .insert("KEY_A".into(), vec!["KEY_B".into(), "KEY_C".into()]);
    let mut engine = Engine::new(cfg);
    assert_eq!(
        engine
            .keyboard(Input::Press(Control::Key(30)), 0)
            .unwrap()
            .1,
        [Key(K::KEY_B, true)]
    );
    assert_eq!(
        engine
            .keyboard(Input::Repeat(Control::Key(30)), 1)
            .unwrap()
            .1,
        [Repeat(K::KEY_B)]
    );
    assert_eq!(
        engine
            .keyboard(Input::Release(Control::Key(30)), 2)
            .unwrap()
            .1,
        [Key(K::KEY_B, false)]
    );
    assert_eq!(
        engine
            .keyboard(Input::Press(Control::Key(30)), 3)
            .unwrap()
            .1,
        [Key(K::KEY_C, true)]
    );
    engine
        .keyboard(Input::Release(Control::Key(30)), 4)
        .unwrap();
    engine.select("group", "navigation").unwrap();
    engine.select("group", "drawing").unwrap();
    assert_eq!(
        engine
            .keyboard(Input::Press(Control::Key(30)), 5)
            .unwrap()
            .1,
        [Key(K::KEY_B, true)]
    );
}

#[test]
fn cycle_repeat_advances_at_deadlines_wraps_and_stops_on_release() {
    let mut cfg = Config::parse(DEFAULT).unwrap();
    let group = &mut cfg.profiles[0].groups[0];
    group.cycles.insert(
        "KEY_A".into(),
        vec!["KEY_B".into(), "KEY_C".into(), "KEY_D".into()],
    );
    group.cycle_repeat.insert(
        "KEY_A".into(),
        afsun::config::CycleRepeatPolicy::cycle(300, 100),
    );
    cfg.validate().unwrap();
    let mut engine = Engine::new(cfg);
    use afsun::hardware::inventory::{Control, Input};
    let press = |engine: &mut Engine, us| {
        engine
            .keyboard(Input::Press(Control::Key(30)), us)
            .unwrap()
            .1
    };
    assert_eq!(
        press(&mut engine, 0),
        [Key(K::KEY_B, true), Key(K::KEY_B, false)]
    );
    assert!(engine.advance_time(299_999).unwrap().is_empty());
    assert_eq!(
        engine.advance_time(300_000).unwrap(),
        [Key(K::KEY_C, true), Key(K::KEY_C, false)]
    );
    assert!(engine.advance_time(399_999).unwrap().is_empty());
    assert_eq!(
        engine.advance_time(400_000).unwrap(),
        [Key(K::KEY_D, true), Key(K::KEY_D, false)]
    );
    assert_eq!(
        engine.advance_time(500_000).unwrap(),
        [Key(K::KEY_B, true), Key(K::KEY_B, false)]
    );
    engine
        .keyboard(Input::Release(Control::Key(30)), 500_001)
        .unwrap();
    assert!(engine.advance_time(900_000).unwrap().is_empty());
    assert_eq!(
        press(&mut engine, 900_001),
        [Key(K::KEY_C, true), Key(K::KEY_C, false)]
    );
    assert_eq!(
        engine.advance_time(3_000_000).unwrap(),
        [Key(K::KEY_D, true), Key(K::KEY_D, false)],
        "a delayed poll executes one action rather than bursting missed intervals"
    );
    assert!(engine.advance_time(3_099_999).unwrap().is_empty());
    assert_eq!(
        engine.advance_time(3_100_000).unwrap(),
        [Key(K::KEY_B, true), Key(K::KEY_B, false)]
    );
}

#[test]
fn vendor_dial_press_can_use_existing_hold_repeat_scheduler() {
    let mut cfg = Config::parse(DEFAULT).unwrap();
    cfg.profiles[0].center = "Enter".into();
    cfg.profiles[0].groups[0].repeat.insert(
        "DIAL_PRESS".into(),
        afsun::config::RepeatPolicy::enabled(300, 100),
    );
    cfg.validate().unwrap();
    let mut engine = Engine::new(cfg);
    engine.press("DIAL_PRESS", 0).unwrap();
    assert!(engine.advance_time(299_999).unwrap().is_empty());
    assert_eq!(
        engine.advance_time(300_000).unwrap(),
        [Key(K::KEY_ENTER, true), Key(K::KEY_ENTER, false)]
    );
    engine.up("DIAL_PRESS");
    assert!(engine.advance_time(400_000).unwrap().is_empty());
}

#[test]
fn cycle_no_repeat_suppresses_native_repeat_and_cycle_repeat_is_device_local() {
    use afsun::hardware::inventory::{Control, Input};
    let mut cfg = Config::parse(DEFAULT).unwrap();
    let group = &mut cfg.profiles[0].groups[0];
    group
        .cycles
        .insert("KEY_A".into(), vec!["KEY_B".into(), "KEY_C".into()]);
    group.cycle_repeat.insert(
        "KEY_A".into(),
        afsun::config::CycleRepeatPolicy {
            mode: afsun::config::CycleRepeatMode::None,
            ..Default::default()
        },
    );
    cfg.validate().unwrap();
    let mut no_repeat = Engine::new(cfg.clone());
    assert_eq!(
        no_repeat
            .keyboard(Input::Press(Control::Key(30)), 0)
            .unwrap()
            .1,
        [Key(K::KEY_B, true), Key(K::KEY_B, false)]
    );
    assert!(
        no_repeat
            .keyboard(Input::Repeat(Control::Key(30)), 10)
            .unwrap()
            .1
            .is_empty()
    );
    assert!(
        no_repeat
            .keyboard(Input::Release(Control::Key(30)), 20)
            .unwrap()
            .1
            .is_empty()
    );
    assert_eq!(
        no_repeat
            .keyboard(Input::Press(Control::Key(30)), 21)
            .unwrap()
            .1,
        [Key(K::KEY_C, true), Key(K::KEY_C, false)]
    );
    no_repeat
        .keyboard(Input::Release(Control::Key(30)), 22)
        .unwrap();

    cfg.profiles[0].groups[0].cycle_repeat.insert(
        "KEY_A".into(),
        afsun::config::CycleRepeatPolicy::cycle(0, 10),
    );
    let mut device_a = Engine::new(cfg.clone());
    let mut device_b = Engine::new(cfg);
    assert_eq!(
        device_a
            .keyboard(Input::Press(Control::Key(30)), 100)
            .unwrap()
            .1,
        [Key(K::KEY_B, true), Key(K::KEY_B, false)]
    );
    assert!(
        device_a
            .keyboard(Input::Repeat(Control::Key(30)), 101)
            .unwrap()
            .1
            .is_empty()
    );
    assert_eq!(
        device_a.advance_time(10_100).unwrap(),
        [Key(K::KEY_C, true), Key(K::KEY_C, false)]
    );
    assert_eq!(
        device_b
            .keyboard(Input::Press(Control::Key(30)), 100)
            .unwrap()
            .1,
        [Key(K::KEY_B, true), Key(K::KEY_B, false)]
    );
    device_a.release_all();
    assert!(device_a.advance_time(20_100).unwrap().is_empty());
    assert_eq!(
        device_b.advance_time(10_100).unwrap(),
        [Key(K::KEY_C, true), Key(K::KEY_C, false)]
    );
}

#[test]
fn cycle_repeat_stops_immediately_when_its_configuration_changes() {
    let mut cfg = Config::parse(DEFAULT).unwrap();
    let group = &mut cfg.profiles[0].groups[0];
    group
        .cycles
        .insert("K1".into(), vec!["KEY_A".into(), "KEY_B".into()]);
    group
        .cycle_repeat
        .insert("K1".into(), afsun::config::CycleRepeatPolicy::cycle(10, 10));
    let mut engine = Engine::new(cfg.clone());
    assert_eq!(
        engine.press("K1", 0).unwrap(),
        [Key(K::KEY_A, true), Key(K::KEY_A, false)]
    );
    cfg.profiles[0].groups[0].cycle_repeat.insert(
        "K1".into(),
        afsun::config::CycleRepeatPolicy {
            mode: afsun::config::CycleRepeatMode::None,
            ..Default::default()
        },
    );
    engine.configure(cfg);
    assert!(engine.advance_time(10_000).unwrap().is_empty());
    engine.up("K1");
}

#[test]
fn cycle_repeat_rejects_discrete_controls_and_unsafe_actions() {
    let mut cfg = Config::parse(DEFAULT).unwrap();
    let group = &mut cfg.profiles[0].groups[0];
    group.cycles.insert(
        "WHEEL_UP".into(),
        vec!["Mouse.ScrollUp".into(), "Mouse.ScrollDown".into()],
    );
    group.cycle_repeat.insert(
        "WHEEL_UP".into(),
        afsun::config::CycleRepeatPolicy::cycle(300, 100),
    );
    assert!(cfg.validate().is_err(), "wheel turns are discrete");

    let mut cfg = Config::parse(DEFAULT).unwrap();
    let group = &mut cfg.profiles[0].groups[0];
    group
        .cycles
        .insert("+".into(), vec!["KEY_A".into(), "KEY_B".into()]);
    group.cycle_repeat.insert(
        "+".into(),
        afsun::config::CycleRepeatPolicy::cycle(300, 100),
    );
    assert!(cfg.validate().is_err(), "dial turns are discrete");

    let mut cfg = Config::parse(DEFAULT).unwrap();
    let group = &mut cfg.profiles[0].groups[0];
    group
        .cycles
        .insert("K1".into(), vec!["profile.next".into(), "KEY_A".into()]);
    group.cycle_repeat.insert(
        "K1".into(),
        afsun::config::CycleRepeatPolicy::cycle(300, 100),
    );
    assert!(
        cfg.validate().is_err(),
        "internal switching is unsafe to auto-repeat"
    );
}

#[test]
fn dial_cycle_advances_only_after_reversal_filter_accepts_turn() {
    let mut cfg = Config::parse(DEFAULT).unwrap();
    cfg.profiles[0].groups[0]
        .cycles
        .insert("+".into(), vec!["KEY_A".into(), "KEY_B".into()]);
    let mut engine = Engine::new(cfg);
    assert_eq!(
        engine.activate("+", 0).unwrap().unwrap().1,
        [Key(K::KEY_A, true), Key(K::KEY_A, false)]
    );
    assert!(
        engine.activate("-", 5_000).unwrap().is_none(),
        "filtered turn does not reach cycle selection"
    );
    assert_eq!(
        engine.activate("+", 20_000).unwrap().unwrap().1,
        [Key(K::KEY_B, true), Key(K::KEY_B, false)]
    );
}
#[test]
fn reversals_use_last_accepted_event_and_user_window() {
    let mut f = Filter::default();
    assert!(f.accept(0, true, 10));
    assert!(f.accept(8000, true, 10));
    assert!(!f.accept(16000, false, 10));
    assert!(f.accept(18000, false, 10));
    assert!(!f.accept(32000, true, 15));
    assert!(f.accept(32000, true, 0));
    let mut e = engine();
    e.cfg.profiles[0].dial_reversal_ms = 10;
    e.press("+", 0).unwrap();
    assert!(e.press("-", 8000).unwrap().is_empty());
    assert!(!e.press("-", 11000).unwrap().is_empty());
}

#[test]
fn confirmation_lock_requires_a_streak_or_idle_gap() {
    let mut e = engine();
    e.cfg.profiles[0].dial_reversal_ms = 100;
    e.cfg.profiles[0].dial_confirmations = 3;
    for (time, sign, kept) in [
        (0, "+", true),
        (1, "-", false),
        (2, "+", true),
        (3, "-", false),
        (4, "-", false),
        (5, "-", true),
        (100005, "+", true),
    ] {
        assert_eq!(!e.press(sign, time).unwrap().is_empty(), kept)
    }
}

#[test]
fn macro_taps_do_not_release_existing_modifiers() {
    let mut e = engine();
    e.cfg.profiles[0].center = "macro:Ctrl+F13,Mouse.ScrollUp".into();
    e.press("K5", 1).unwrap();
    assert_eq!(
        e.press("DIAL_PRESS", 2).unwrap(),
        [Key(K::KEY_F13, true), Key(K::KEY_F13, false), Scroll(0, 1)]
    );
    assert_eq!(e.up("K5"), [Key(K::KEY_LEFTCTRL, false)]);
}

fn macro_engine(steps: Vec<afsun::config::MacroStep>, interval: u32) -> Engine {
    let mut engine = Engine::new(Config::initial().unwrap());
    engine.cfg.profiles[0].groups[0].macros.insert(
        "KEY_A".into(),
        afsun::config::MacroDefinition {
            default_interval_ms: interval,
            steps,
        },
    );
    engine.cfg.validate().unwrap();
    engine
}

#[test]
fn sequential_macro_runs_once_with_explicit_delay_without_blocking() {
    use afsun::config::MacroStep;
    let mut engine = macro_engine(
        vec![
            MacroStep::Action {
                action: "Ctrl+L".into(),
            },
            MacroStep::Delay { delay_ms: 100 },
            MacroStep::Action {
                action: "Enter".into(),
            },
        ],
        30,
    );
    let (_, first) = engine.activate("KEY_A", 1_000).unwrap().unwrap();
    assert_eq!(
        first,
        [
            Key(K::KEY_LEFTCTRL, true),
            Key(K::KEY_L, true),
            Key(K::KEY_L, false),
            Key(K::KEY_LEFTCTRL, false)
        ]
    );
    assert_eq!(engine.next_repeat_us(), Some(101_000));
    assert!(engine.advance_time(100_999).unwrap().is_empty());
    assert_eq!(
        engine.advance_time(101_000).unwrap(),
        [Key(K::KEY_ENTER, true), Key(K::KEY_ENTER, false)]
    );
    assert_eq!(engine.next_repeat_us(), None);
}

#[test]
fn keyboard_only_macro_dispatches_from_physical_press_and_suppresses_native_repeat() {
    use afsun::{
        config::MacroStep,
        hardware::inventory::{Control, Input},
    };
    let mut engine = engine();
    engine.cfg.profiles[0].groups[0].macros.insert(
        "KEY_A".into(),
        afsun::config::MacroDefinition {
            default_interval_ms: 20,
            steps: vec![
                MacroStep::Action { action: "X".into() },
                MacroStep::Action { action: "Y".into() },
            ],
        },
    );
    let (source, first) = engine.keyboard(Input::Press(Control::Key(30)), 0).unwrap();
    assert_eq!(source.as_deref(), Some("macro:KEY_A"));
    assert_eq!(first, [Key(K::KEY_X, true), Key(K::KEY_X, false)]);
    assert!(
        engine
            .keyboard(Input::Repeat(Control::Key(30)), 1)
            .unwrap()
            .1
            .is_empty()
    );
    assert_eq!(
        engine.advance_time(20_000).unwrap(),
        [Key(K::KEY_Y, true), Key(K::KEY_Y, false)]
    );
    assert!(
        engine
            .keyboard(Input::Release(Control::Key(30)), 20_001)
            .unwrap()
            .1
            .is_empty()
    );
}

#[test]
fn dial_macro_reversal_filter_rejects_filtered_macro_triggers() {
    use afsun::config::MacroStep;
    let mut engine = engine();
    engine.cfg.profiles[0].dial_reversal_ms = 200;
    let macro_def = |first: &str, second: &str| afsun::config::MacroDefinition {
        default_interval_ms: 10,
        steps: vec![
            MacroStep::Action {
                action: first.into(),
            },
            MacroStep::Action {
                action: second.into(),
            },
        ],
    };
    engine.cfg.profiles[0].groups[0]
        .macros
        .insert("+".into(), macro_def("A", "B"));
    engine.cfg.profiles[0].groups[0]
        .macros
        .insert("-".into(), macro_def("C", "D"));
    let (_, positive) = engine.activate("+", 0).unwrap().unwrap();
    assert_eq!(positive, [Key(K::KEY_A, true), Key(K::KEY_A, false)]);
    engine.up("+");
    assert!(engine.activate("-", 50_000).unwrap().is_none());
    let (_, negative) = engine.activate("-", 200_000).unwrap().unwrap();
    assert_eq!(negative, [Key(K::KEY_C, true), Key(K::KEY_C, false)]);
}

#[test]
fn sequential_macro_default_interval_and_duplicate_trigger_are_bounded() {
    use afsun::config::MacroStep;
    let mut engine = macro_engine(
        vec![
            MacroStep::Action { action: "A".into() },
            MacroStep::Action { action: "B".into() },
        ],
        25,
    );
    assert!(engine.activate("KEY_A", 0).unwrap().is_some());
    engine.up("KEY_A");
    assert!(engine.activate("KEY_A", 1).unwrap().is_none());
    assert_eq!(engine.next_repeat_us(), Some(25_000));
    assert!(engine.advance_time(24_999).unwrap().is_empty());
    assert_eq!(
        engine.advance_time(25_000).unwrap(),
        [Key(K::KEY_B, true), Key(K::KEY_B, false)]
    );
    assert_eq!(engine.next_repeat_us(), None);
}

#[test]
fn explicit_zero_macro_delay_overrides_the_default_interval() {
    use afsun::config::MacroStep;
    let mut engine = macro_engine(
        vec![
            MacroStep::Action { action: "A".into() },
            MacroStep::Delay { delay_ms: 0 },
            MacroStep::Action { action: "B".into() },
        ],
        500,
    );
    engine.activate("KEY_A", 0).unwrap();
    assert_eq!(engine.next_repeat_us(), Some(0));
    assert_eq!(
        engine.advance_time(0).unwrap(),
        [Key(K::KEY_B, true), Key(K::KEY_B, false)]
    );
}

#[test]
fn macro_text_expands_to_layout_dependent_physical_key_taps_in_order() {
    use afsun::config::MacroStep;
    let definition = afsun::config::MacroDefinition {
        default_interval_ms: 10,
        steps: vec![MacroStep::Text { text: "cL!".into() }],
    };
    afsun::config::validate_macro("KEY_A", &definition).unwrap();
    assert_eq!(
        afsun::config::macro_text_actions("cL!").unwrap(),
        ["KEY_C", "Shift+L", "Shift+1"]
    );
    let mut engine = macro_engine(definition.steps, 10);
    let (_, first) = engine.activate("KEY_A", 0).unwrap().unwrap();
    assert_eq!(first, [Key(K::KEY_C, true), Key(K::KEY_C, false)]);
    assert_eq!(engine.next_repeat_us(), Some(10_000));
    assert_eq!(
        engine.advance_time(10_000).unwrap(),
        [
            Key(K::KEY_LEFTSHIFT, true),
            Key(K::KEY_L, true),
            Key(K::KEY_L, false),
            Key(K::KEY_LEFTSHIFT, false),
        ]
    );
    assert_eq!(
        engine.advance_time(20_000).unwrap(),
        [
            Key(K::KEY_LEFTSHIFT, true),
            Key(K::KEY_1, true),
            Key(K::KEY_1, false),
            Key(K::KEY_LEFTSHIFT, false),
        ]
    );
    assert_eq!(engine.next_repeat_us(), None);
    assert!(afsun::config::macro_text_actions("snowman ☃").is_err());
}

#[test]
fn macro_clicks_are_framed_and_cancel_on_profile_or_configuration_change() {
    use afsun::config::MacroStep;
    let mut engine = macro_engine(
        vec![
            MacroStep::Action {
                action: "Mouse.LeftClick".into(),
            },
            MacroStep::Delay { delay_ms: 200 },
            MacroStep::Action {
                action: "Mouse.RightClick".into(),
            },
        ],
        30,
    );
    let (_, click) = engine.activate("KEY_A", 0).unwrap().unwrap();
    assert_eq!(
        click,
        [
            Key(K::BTN_LEFT, true),
            afsun::engine::Event::FrameEnd,
            Key(K::BTN_LEFT, false)
        ]
    );
    assert_eq!(engine.next_repeat_us(), Some(200_000));
    let mut replacement = engine.cfg.clone();
    replacement.profiles[0].groups[0].macros.remove("KEY_A");
    engine.configure(replacement);
    assert_eq!(engine.next_repeat_us(), None);
    assert!(engine.advance_time(300_000).unwrap().is_empty());

    let mut engine = macro_engine(
        vec![
            MacroStep::Action { action: "A".into() },
            MacroStep::Delay { delay_ms: 300 },
            MacroStep::Action { action: "B".into() },
        ],
        10,
    );
    engine.activate("KEY_A", 0).unwrap();
    engine.release_all();
    assert_eq!(engine.next_repeat_us(), None);
    assert!(engine.advance_time(500_000).unwrap().is_empty());
}

#[test]
fn profile_switch_cancels_pending_macro_steps_and_releases_owned_output() {
    use afsun::config::MacroStep;
    let mut engine = engine();
    let mut other = engine.cfg.profiles[0].clone();
    other.name = "other".into();
    engine.cfg.profiles.push(other);
    engine.cfg.device_profile_order = Some(vec!["personal".into(), "other".into()]);
    engine.cfg.profiles[0].groups[0].macros.insert(
        "K1".into(),
        afsun::config::MacroDefinition {
            default_interval_ms: 500,
            steps: vec![
                MacroStep::Action {
                    action: "Ctrl+F13".into(),
                },
                MacroStep::Action { action: "A".into() },
            ],
        },
    );
    let (_, first) = engine.activate("K1", 0).unwrap().unwrap();
    assert_eq!(
        first,
        [
            Key(K::KEY_LEFTCTRL, true),
            Key(K::KEY_F13, true),
            Key(K::KEY_F13, false),
            Key(K::KEY_LEFTCTRL, false),
        ]
    );
    assert_eq!(engine.next_repeat_us(), Some(500_000));
    assert!(engine.select("profile", "next").unwrap().is_empty());
    assert_eq!(engine.next_repeat_us(), None);
    assert!(engine.advance_time(1_000_000).unwrap().is_empty());
    assert!(engine.status().contains("profile=other"));
}

#[test]
fn macro_button_click_does_not_release_a_control_held_by_another_binding() {
    use afsun::config::MacroStep;
    let mut engine = engine();
    engine.cfg.profiles[0].groups[0].macros.insert(
        "K1".into(),
        afsun::config::MacroDefinition {
            default_interval_ms: 10,
            steps: vec![MacroStep::Action {
                action: "Mouse.LeftClick".into(),
            }],
        },
    );
    assert_eq!(
        engine.press("BTN_LEFT", 0).unwrap(),
        [Key(K::BTN_LEFT, true)]
    );
    // The global synthetic ownership tracker coalesces this tap with the
    // already held button, so it emits no release that could break the owner.
    assert!(engine.press("K1", 1).unwrap().is_empty());
    assert_eq!(engine.up("K1"), []);
    assert_eq!(engine.up("BTN_LEFT"), [Key(K::BTN_LEFT, false)]);
}

#[test]
fn macro_validation_rejects_repeat_cycles_unsafe_actions_and_excessive_timing() {
    use afsun::config::{MacroDefinition, MacroStep, RepeatPolicy};
    let valid = MacroDefinition {
        default_interval_ms: 30,
        steps: vec![MacroStep::Action { action: "A".into() }],
    };
    afsun::config::validate_macro("KEY_A", &valid).unwrap();
    let mut cfg = Config::initial().unwrap();
    cfg.profiles[0].groups[0]
        .macros
        .insert("KEY_A".into(), valid.clone());
    cfg.profiles[0].groups[0]
        .repeat
        .insert("KEY_A".into(), RepeatPolicy::enabled(300, 100));
    assert!(cfg.validate().is_err());
    cfg.profiles[0].groups[0].repeat.clear();
    cfg.profiles[0].groups[0]
        .cycles
        .insert("KEY_A".into(), vec!["A".into(), "B".into()]);
    assert!(cfg.validate().is_err());
    assert!(
        afsun::config::validate_macro(
            "KEY_A",
            &MacroDefinition {
                default_interval_ms: 30,
                steps: vec![MacroStep::Action {
                    action: "profile.next".into(),
                }],
            }
        )
        .is_err()
    );
    assert!(
        afsun::config::validate_macro(
            "KEY_A",
            &MacroDefinition {
                default_interval_ms: 10_000,
                steps: (0..20)
                    .map(|_| MacroStep::Action { action: "A".into() })
                    .collect(),
            }
        )
        .is_err()
    );
}

#[test]
fn default_filter_replays_two_mosart_runs() {
    // Each line starts with the intended sign, followed by signed microsecond
    // offsets. Polarity is separate from time so that "-0" retains its sign.
    let mut kept = 0;
    let mut rejected = 0;
    for line in include_str!("fixtures/mosart.txt").lines() {
        let mut f = Filter::default();
        let mut tokens = line.split_whitespace();
        let phase = tokens.next().unwrap();
        for token in tokens {
            let (sign, offset) = token.split_at(1);
            let accepted = f.accept(offset.parse().unwrap(), sign == "+", 10);
            assert_eq!(accepted, sign == phase);
            if accepted { kept += 1 } else { rejected += 1 }
        }
    }
    assert_eq!((kept, rejected), (301, 6));
}

#[test]
fn dial_reversal_defaults_to_ten_milliseconds_when_omitted() {
    let text = DEFAULT.replace("dial_reversal_ms = 10\n", "");
    let cfg = Config::parse(&text).unwrap();
    assert_eq!(cfg.profiles[0].dial_reversal_ms, 10);
}
