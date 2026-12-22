use afsun::{
    config::{Config, DEFAULT},
    engine::{
        Engine,
        Event::{Key, Scroll},
        Filter,
    },
    hardware::Decoder,
};
use evdev::KeyCode as K;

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
