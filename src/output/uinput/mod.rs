use crate::{Result, engine::Event};
use evdev::{AttributeSet, InputEvent, KeyCode as K, RelativeAxisCode as R, uinput::VirtualDevice};

pub struct Output {
    keyboard: VirtualDevice,
    mouse: VirtualDevice,
}
impl Output {
    pub fn open() -> Result<Self> {
        let mut keys = AttributeSet::<K>::new();
        for n in 1..=255 {
            keys.insert(K(n))
        }
        let keyboard = VirtualDevice::builder()?
            .name("Afsun keyboard")
            .with_keys(&keys)?
            .build()?;
        let mut buttons = AttributeSet::<K>::new();
        for k in [K::BTN_LEFT, K::BTN_RIGHT, K::BTN_MIDDLE] {
            buttons.insert(k)
        }
        let mut axes = AttributeSet::<R>::new();
        for a in [R::REL_X, R::REL_Y, R::REL_WHEEL, R::REL_HWHEEL] {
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
        for event in events {
            match *event {
                Event::Key(k, down) => {
                    let target = if k.0 < 256 {
                        &mut self.keyboard
                    } else {
                        &mut self.mouse
                    };
                    target.emit(&[InputEvent::new(1, k.0, down.into())])?;
                }
                Event::Scroll(x, y) => self.mouse.emit(&[InputEvent::new(
                    2,
                    if x == 0 { 8 } else { 6 },
                    if x == 0 { y } else { x },
                )])?,
            }
        }
        Ok(())
    }
}
