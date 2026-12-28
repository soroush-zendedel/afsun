use afsun::{
    config::Config,
    engine::{
        Engine,
        Event::{self, Key, Repeat},
    },
    hardware::{
        inventory::{Control, Input},
        keyboard::Decoder,
    },
};
use evdev::KeyCode as K;

fn replay(bindings: &[(&str, &str)], events: &[(K, i32)]) -> Vec<Event> {
    let mut cfg = Config::initial().unwrap();
    for (name, value) in bindings {
        cfg.profiles[0].groups[0]
            .buttons
            .insert(name.to_string(), value.to_string());
    }
    cfg.validate().unwrap();
    let mut engine = Engine::new(cfg);
    let mut decoder = Decoder::default();
    let mut result = vec![];
    for &(key, value) in events {
        if let Some(input) = decoder.decode(1, key.0, value).unwrap() {
            result.extend(engine.keyboard(input, 0).unwrap().1);
        }
    }
    result.extend(engine.release_all());
    assert!(engine.release_all().is_empty());
    result
}

#[test]
fn passthrough_preserves_chords_order_and_native_repeats_once() {
    let (shift, a, b) = (K::KEY_LEFTSHIFT, K::KEY_A, K::KEY_B);
    assert_eq!(
        replay(
            &[],
            &[
                (shift, 1),
                (a, 1),
                (a, 1),
                (a, 2),
                (a, 2),
                (b, 1),
                (a, 0),
                (a, 0),
                (b, 0),
                (shift, 0)
            ]
        ),
        [
            Key(shift, true),
            Key(a, true),
            Repeat(a),
            Repeat(a),
            Key(b, true),
            Key(a, false),
            Key(b, false),
            Key(shift, false)
        ]
    );
}

#[test]
fn explicit_shortcuts_replace_original_and_share_physical_modifiers() {
    let (ctrl, a, b) = (K::KEY_LEFTCTRL, K::KEY_A, K::KEY_B);
    assert_eq!(
        replay(
            &[("KEY_A", "Ctrl+KEY_B")],
            &[(ctrl, 1), (a, 1), (a, 2), (a, 0), (ctrl, 0)]
        ),
        [
            Key(ctrl, true),
            Key(b, true),
            Repeat(b),
            Key(b, false),
            Key(ctrl, false)
        ]
    );
    assert_eq!(
        replay(&[("KEY_A", "B")], &[(a, 1), (a, 0)]),
        [Key(b, true), Key(b, false)]
    );
    assert!(replay(&[("KEY_A", "disabled")], &[(a, 1), (a, 2), (a, 0)]).is_empty());
}

#[test]
fn switch_and_shutdown_preserve_then_release_held_keys_in_reverse_order() {
    let (shift, a, f) = (K::KEY_LEFTSHIFT, K::KEY_A, K::KEY_F1);
    assert_eq!(
        replay(
            &[("KEY_F1", "group.next")],
            &[(shift, 1), (f, 1), (f, 2), (f, 0), (a, 1)]
        ),
        [
            Key(shift, true),
            Key(a, true),
            Key(a, false),
            Key(shift, false)
        ]
    );
}

#[test]
fn malformed_frames_and_lost_state_fail_closed() {
    let mut decoder = Decoder::default();
    for (kind, code, value) in [(0, 3, 0), (1, 30, 3), (1, 272, 1), (2, 0, 1)] {
        assert!(decoder.decode(kind, code, value).is_err());
    }
    assert!(decoder.decode(1, 30, 2).unwrap().is_none());
    assert!(decoder.decode(4, 4, 123).unwrap().is_none());
    assert!(decoder.decode(0, 0, 0).unwrap().is_none());
    assert_eq!(
        decoder.decode(1, 30, 1).unwrap(),
        Some(Input::Press(Control::Key(30)))
    );
}

#[test]
fn native_repeat_never_relaunches_a_command() {
    let mut cfg = Config::initial().unwrap();
    cfg.profiles[0].groups[0]
        .buttons
        .insert("KEY_A".into(), "bash:test".into());
    let mut engine = Engine::new(cfg);
    let a = Control::Key(30);
    assert!(engine.keyboard(Input::Press(a), 0).unwrap().0.is_some());
    assert_eq!(
        engine.keyboard(Input::Repeat(a), 1).unwrap(),
        (None, vec![])
    );
}
