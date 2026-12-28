use super::{Engine, Event, Filter};
use crate::{Result, hardware::inventory::Pointer};
use evdev::KeyCode;

// Legacy proxy only filters vertical streams. Managed horizontal wheels use
// another instance with their conventional/high-resolution codes normalized.
#[derive(Default)]
pub struct WheelFilters([Filter; 2]);
impl WheelFilters {
    pub fn accept(&mut self, code: u16, value: i32, us: u64, window: u32) -> bool {
        !matches!(code, 8 | 11) || self.0[usize::from(code == 11)].accept(us, value > 0, window)
    }
}

#[derive(Default)]
pub(super) struct MouseState {
    filters: [WheelFilters; 2],
    remainder: [i32; 2],
}
pub fn direction(code: u16, value: i32) -> &'static str {
    match (matches!(code, 8 | 11), value > 0) {
        (true, true) => "WHEEL_UP",
        (true, false) => "WHEEL_DOWN",
        (false, true) => "WHEEL_RIGHT",
        (false, false) => "WHEEL_LEFT",
    }
}

impl Engine {
    fn mapped(&self, key: &str) -> bool {
        let (i, g, _) = self.indices();
        self.cfg.profiles[i].groups[g].buttons.contains_key(key)
            || self.cfg.profiles[i].groups[g].cycles.contains_key(key)
    }
    pub fn pointer_frame(&mut self, frame: Vec<Pointer>) -> Result<(Vec<String>, Vec<Event>)> {
        self.pointer_frame_at(frame, 0)
    }

    pub fn pointer_frame_at(
        &mut self,
        frame: Vec<Pointer>,
        now_us: u64,
    ) -> Result<(Vec<String>, Vec<Event>)> {
        let mut actions = vec![];
        let mut output = vec![];
        let mut fine = [false; 2];
        // A wheel action can switch groups before its conventional companion.
        // Keep both representations on the same routing decision for this frame.
        let mut mapped = [[None; 2]; 2];
        for p in &frame {
            if let Pointer::Wheel {
                code: code @ (11 | 12),
                ..
            } = p
            {
                fine[usize::from(*code == 12)] = true;
            }
        }
        for item in frame {
            match item {
                Pointer::Motion { axis, delta } => output.push(Event::Relative(axis, delta)),
                Pointer::Button { code, down } => {
                    let key = format!("{:?}", KeyCode(code));
                    if !down {
                        output.extend(self.up(&key));
                    } else if let Some((action, events)) = self.activate(&key, now_us)? {
                        actions.push(action);
                        output.extend(events);
                    }
                }
                Pointer::Wheel {
                    code,
                    value,
                    us,
                    fine_axis,
                } => {
                    let axis = usize::from(matches!(code, 6 | 12));
                    let high = matches!(code, 11 | 12);
                    let paired = fine_axis || fine[axis];
                    let stream = if high { 11 } else { 8 };
                    if !self.mouse.filters[axis].accept(
                        stream,
                        value,
                        us,
                        self.cfg.wheel_reversal_ms,
                    ) {
                        continue;
                    }
                    let key = direction(code, value);
                    let route = mapped[axis][usize::from(value > 0)]
                        .get_or_insert_with(|| self.mapped(key));
                    if !*route {
                        self.mouse.remainder[axis] = 0;
                        output.push(Event::Relative(code, value));
                        if !high && !paired {
                            output.push(Event::Relative(
                                if axis == 0 { 11 } else { 12 },
                                value.saturating_mul(120),
                            ));
                        }
                        continue;
                    }
                    if !high && paired {
                        continue;
                    }
                    let count = if high {
                        let rest = &mut self.mouse.remainder[axis];
                        if rest.signum() != value.signum() {
                            *rest = 0;
                        }
                        *rest += value;
                        let steps = *rest / 120;
                        *rest %= 120;
                        steps
                    } else {
                        value
                    };
                    for _ in 0..count.unsigned_abs() {
                        if !self.mapped(key) {
                            break;
                        }
                        if let Some((action, events)) = self.activate(key, us)? {
                            actions.push(action);
                            // A wheel step is a tap. When its action includes a
                            // pointer button, the press and release need separate
                            // SYN_REPORT frames or evdev consumers may observe only
                            // the final released state.
                            let pointer_button = events.iter().any(
                                |event| matches!(event, Event::Key(button, _) if button.0 >= 272),
                            );
                            output.extend(events);
                            if pointer_button {
                                output.push(Event::FrameEnd);
                            }
                            output.extend(self.up(key));
                        }
                    }
                }
            }
        }
        output.push(Event::FrameEnd);
        Ok((actions, output))
    }
}
