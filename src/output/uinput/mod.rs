use crate::{Result, engine::Event};
use evdev::{AttributeSet, InputEvent, KeyCode as K, RelativeAxisCode as R, uinput::VirtualDevice};

/// Independently owned keyboard. Closing this handle destroys only this device.
pub struct Keyboard(VirtualDevice);

impl Keyboard {
    pub fn open(name: &str) -> Result<Self> {
        let mut keys = AttributeSet::<K>::new();
        for n in 1..=255 {
            keys.insert(K(n))
        }
        Ok(Self(
            VirtualDevice::builder()?
                .name(name)
                .with_keys(&keys)?
                .build()?,
        ))
    }

    pub fn send(&mut self, events: &[Event]) -> std::io::Result<()> {
        dispatch(events, |keyboard, frame| {
            if !keyboard {
                return Err(std::io::ErrorKind::InvalidInput.into());
            }
            self.0.emit(frame)
        })
    }
}

pub struct Output {
    keyboard: Keyboard,
    mouse: VirtualDevice,
}
impl Output {
    pub fn open() -> Result<Self> {
        let keyboard = Keyboard::open("Afsun keyboard")?;
        let mut buttons = AttributeSet::<K>::new();
        for k in (272..=279).map(K) {
            buttons.insert(k)
        }
        let mut axes = AttributeSet::<R>::new();
        for a in [
            R::REL_X,
            R::REL_Y,
            R::REL_WHEEL,
            R::REL_HWHEEL,
            R::REL_WHEEL_HI_RES,
            R::REL_HWHEEL_HI_RES,
        ] {
            axes.insert(a)
        }
        let mouse = VirtualDevice::builder()?
            .name("Afsun pointer")
            .with_keys(&buttons)?
            .with_relative_axes(&axes)?
            .build()?;
        Ok(Self { keyboard, mouse })
    }
    pub fn send(&mut self, events: &[Event]) -> Result<()> {
        dispatch(events, |keyboard, frame| {
            if keyboard {
                self.keyboard.0.emit(frame)
            } else {
                self.mouse.emit(frame)
            }
        })?;
        Ok(())
    }
}

fn dispatch(
    events: &[Event],
    mut emit: impl FnMut(bool, &[InputEvent]) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let mut pointer = vec![];
    let framed = matches!(events.last(), Some(Event::FrameEnd));
    for event in events {
        match *event {
            Event::FrameEnd => {}
            Event::Relative(axis, value) => pointer.push(InputEvent::new(2, axis, value)),
            Event::Repeat(k) => emit(true, &[InputEvent::new(1, k.0, 2)])?,
            Event::Key(k, down) if k.0 < 256 => {
                emit(true, &[InputEvent::new(1, k.0, down.into())])?
            }
            Event::Key(k, down) => pointer.push(InputEvent::new(1, k.0, down.into())),
            Event::Scroll(x, y) => {
                let (axis, high, value) = if x == 0 { (8, 11, y) } else { (6, 12, x) };
                pointer.push(InputEvent::new(2, axis, value));
                pointer.push(InputEvent::new(2, high, value.saturating_mul(120)));
            }
        }
        if (!framed || matches!(event, Event::FrameEnd)) && !pointer.is_empty() {
            emit(false, &pointer)?;
            pointer.clear();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_dispatch_releases_main_and_keypad_enter_in_separate_frames() {
        let events = [
            Event::Key(K::KEY_ENTER, true),
            Event::Key(K::KEY_KPENTER, true),
            Event::Key(K::KEY_KPENTER, false),
            Event::Key(K::KEY_ENTER, false),
        ];
        let mut frames = Vec::new();
        dispatch(&events, |keyboard, frame| {
            assert!(keyboard);
            frames.push(
                frame
                    .iter()
                    .map(|event| (event.event_type().0, event.code(), event.value()))
                    .collect::<Vec<_>>(),
            );
            Ok(())
        })
        .unwrap();
        assert_eq!(
            frames,
            vec![
                vec![(1, 28, 1)],
                vec![(1, 96, 1)],
                vec![(1, 96, 0)],
                vec![(1, 28, 0)],
            ]
        );
    }

    #[test]
    fn wheel_click_engine_output_has_press_and_release_sync_frames() {
        use crate::{config::Config, engine::Engine, hardware::inventory::Pointer};

        let mut cfg = Config::initial().unwrap();
        cfg.profiles[0].groups[0]
            .buttons
            .insert("WHEEL_UP".into(), "Mouse.LeftClick".into());
        let mut engine = Engine::new(cfg);
        let (_, events) = engine
            .pointer_frame(vec![Pointer::Wheel {
                code: 11,
                value: 120,
                us: 0,
                fine_axis: true,
            }])
            .unwrap();
        let mut frames = vec![];
        dispatch(&events, |keyboard, frame| {
            assert!(!keyboard);
            frames.push(
                frame
                    .iter()
                    .map(|event| (event.event_type().0, event.code(), event.value()))
                    .collect::<Vec<_>>(),
            );
            Ok(())
        })
        .unwrap();

        assert_eq!(frames, vec![vec![(1, 272, 1)], vec![(1, 272, 0)]]);
    }

    #[test]
    fn repeated_mouse_click_dispatches_distinct_pointer_sync_frames() {
        use crate::{config::Config, engine::Engine, hardware::inventory::Pointer};

        let mut cfg = Config::initial().unwrap();
        cfg.profiles[0].groups[0]
            .buttons
            .insert("BTN_SIDE".into(), "Mouse.LeftClick".into());
        cfg.profiles[0].groups[0].repeat.insert(
            "BTN_SIDE".into(),
            crate::config::RepeatPolicy::enabled(1, 100),
        );
        let mut engine = Engine::new(cfg);
        engine
            .pointer_frame_at(
                vec![Pointer::Button {
                    code: K::BTN_SIDE.0,
                    down: true,
                }],
                0,
            )
            .unwrap();
        let events = engine.advance_time(1_000).unwrap();
        let mut frames = vec![];
        dispatch(&events, |keyboard, frame| {
            assert!(!keyboard);
            frames.push(
                frame
                    .iter()
                    .map(|event| (event.event_type().0, event.code(), event.value()))
                    .collect::<Vec<_>>(),
            );
            Ok(())
        })
        .unwrap();
        assert_eq!(frames, vec![vec![(1, 272, 1)], vec![(1, 272, 0)]]);
    }

    #[test]
    fn emits_one_pointer_packet_per_nonempty_report() {
        use Event::*;
        let mut frames = vec![];
        dispatch(
            &[
                Relative(0, -9),
                Key(K::BTN_LEFT, true),
                Relative(1, 5),
                FrameEnd,
                FrameEnd,
                Relative(1, 7),
                Key(K::BTN_LEFT, false),
                FrameEnd,
            ],
            |keyboard, frame| {
                assert!(!keyboard);
                frames.push(
                    frame
                        .iter()
                        .map(|e| (e.event_type().0, e.code(), e.value()))
                        .collect::<Vec<_>>(),
                );
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            frames,
            vec![
                vec![(2, 0, -9), (1, 272, 1), (2, 1, 5)],
                vec![(2, 1, 7), (1, 272, 0)]
            ]
        );
    }
}
