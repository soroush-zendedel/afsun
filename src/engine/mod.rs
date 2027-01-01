use crate::{
    Result,
    config::{Config, button},
};
use evdev::KeyCode as K;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, PartialEq, Clone)]
pub enum Event {
    Relative(u16, i32),
    FrameEnd,
    Key(K, bool),
    Scroll(i32, i32),
    Repeat(K),
}
pub enum Action {
    Keys(Vec<K>),
    Scroll(i32, i32),
    Switch(&'static str, &'static str),
    Sequence(Vec<Action>),
    Bash,
    Disabled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InternalAction {
    pub name: &'static str,
    scope: &'static str,
    operation: &'static str,
    pub requires_dial: bool,
}

/// Canonical names accepted by the action parser and shown by interactive
/// frontends. `requires_dial` marks actions that are meaningful only on a
/// shortcut remote.
pub const INTERNAL_ACTIONS: &[InternalAction] = &[
    InternalAction {
        name: "profile.next",
        scope: "profile",
        operation: "next",
        requires_dial: false,
    },
    InternalAction {
        name: "profile.previous",
        scope: "profile",
        operation: "previous",
        requires_dial: false,
    },
    InternalAction {
        name: "group.next",
        scope: "group",
        operation: "next",
        requires_dial: false,
    },
    InternalAction {
        name: "group.previous",
        scope: "group",
        operation: "previous",
        requires_dial: false,
    },
    InternalAction {
        name: "dial.next_mode",
        scope: "dial",
        operation: "next",
        requires_dial: true,
    },
    InternalAction {
        name: "dial.previous_mode",
        scope: "dial",
        operation: "previous",
        requires_dial: true,
    },
    InternalAction {
        name: "stream.speed_up",
        scope: "stream",
        operation: "speed_up",
        requires_dial: false,
    },
    InternalAction {
        name: "stream.speed_down",
        scope: "stream",
        operation: "speed_down",
        requires_dial: false,
    },
    InternalAction {
        name: "stream.tolerance_up",
        scope: "stream",
        operation: "tolerance_up",
        requires_dial: false,
    },
    InternalAction {
        name: "stream.tolerance_down",
        scope: "stream",
        operation: "tolerance_down",
        requires_dial: false,
    },
    InternalAction {
        name: "stream.token_step",
        scope: "stream",
        operation: "token_step",
        requires_dial: false,
    },
    InternalAction {
        name: "stream.native_speed",
        scope: "stream",
        operation: "native_speed",
        requires_dial: false,
    },
    InternalAction {
        name: "stream.pause",
        scope: "stream",
        operation: "pause",
        requires_dial: false,
    },
    InternalAction {
        name: "stream.resume",
        scope: "stream",
        operation: "resume",
        requires_dial: false,
    },
    InternalAction {
        name: "stream.toggle_pause",
        scope: "stream",
        operation: "toggle_pause",
        requires_dial: false,
    },
    InternalAction {
        name: "stream.cancel",
        scope: "stream",
        operation: "cancel",
        requires_dial: false,
    },
];

pub fn internal_action_names(include_dial: bool) -> Vec<&'static str> {
    INTERNAL_ACTIONS
        .iter()
        .filter(|item| include_dial || !item.requires_dial)
        .map(|item| item.name)
        .collect()
}

pub fn internal_action_requires_dial(name: &str) -> bool {
    INTERNAL_ACTIONS
        .iter()
        .any(|item| item.name == name && item.requires_dial)
}

pub fn command_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
pub fn action(s: &str) -> Result<Action> {
    use Action::*;
    if let Some(internal) = INTERNAL_ACTIONS.iter().find(|item| item.name == s) {
        return Ok(if internal.scope == "stream" {
            Disabled
        } else {
            Switch(internal.scope, internal.operation)
        });
    }
    if let Some(name) = s.strip_prefix("bash:") {
        if !command_name(name) {
            return Err("invalid Bash command name".into());
        }
        return Ok(Bash);
    }
    if let Some(steps) = s.strip_prefix("macro:") {
        let mut sequence = Vec::new();
        for step in steps.split(',') {
            if sequence.len() >= 32 || step.starts_with("macro:") {
                return Err("macros allow up to 32 simple actions".into());
            }
            match action(step)? {
                item @ (Keys(_) | Scroll(..)) => sequence.push(item),
                _ => return Err("macros support shortcuts and scrolling".into()),
            }
        }
        return Ok(Sequence(sequence));
    }
    Ok(match s {
        "disabled" => Disabled,
        "Mouse.ScrollUp" => Scroll(0, 1),
        "Mouse.ScrollDown" => Scroll(0, -1),
        "Mouse.ScrollLeft" => Scroll(-1, 0),
        "Mouse.ScrollRight" => Scroll(1, 0),
        _ => {
            let mut keys = vec![];
            for word in s.split('+') {
                let code = match word {
                    k if crate::config::mouse_button(k) => k.parse::<K>().unwrap(),
                    "Ctrl" => K::KEY_LEFTCTRL,
                    "Shift" => K::KEY_LEFTSHIFT,
                    "Alt" => K::KEY_LEFTALT,
                    "Super" => K::KEY_LEFTMETA,
                    "Escape" => K::KEY_ESC,
                    "Mouse.LeftClick" => K::BTN_LEFT,
                    "Mouse.RightClick" => K::BTN_RIGHT,
                    "Mouse.MiddleClick" => K::BTN_MIDDLE,
                    _ => format!(
                        "KEY_{}",
                        word.strip_prefix("KEY_")
                            .unwrap_or(word)
                            .to_ascii_uppercase()
                    )
                    .parse::<K>()
                    .map_err(|_| format!("unknown action or key {word:?}"))?,
                };
                if code == K::KEY_UNKNOWN
                    || code.0 == 0
                    || code.0 > 255 && !(272..=279).contains(&code.0)
                    || keys.contains(&code)
                {
                    return Err(format!("unsupported or repeated key {word}").into());
                }
                keys.push(code);
            }
            keys.sort_by_key(|k| {
                !matches!(
                    *k,
                    K::KEY_LEFTCTRL
                        | K::KEY_LEFTSHIFT
                        | K::KEY_LEFTALT
                        | K::KEY_LEFTMETA
                        | K::KEY_RIGHTCTRL
                        | K::KEY_RIGHTALT
                        | K::KEY_RIGHTSHIFT
                        | K::KEY_RIGHTMETA
                )
            });
            Keys(keys)
        }
    })
}

fn expand_macro(
    definition: &crate::config::MacroDefinition,
) -> Result<Vec<crate::config::MacroStep>> {
    use crate::config::MacroStep;
    let mut expanded = Vec::new();
    for step in &definition.steps {
        match step {
            MacroStep::Text { text } => expanded.extend(
                crate::config::macro_text_actions(text)?
                    .into_iter()
                    .map(|action| MacroStep::Action { action }),
            ),
            other => expanded.push(other.clone()),
        }
    }
    Ok(expanded)
}

/// Return the next action index and deadline. Explicit delay steps replace
/// the default inter-action interval for that gap; consecutive delays add.
fn macro_deadline(
    steps: &[crate::config::MacroStep],
    mut index: usize,
    now_us: u64,
    default_interval_ms: u32,
) -> Result<Option<(usize, u64)>> {
    let mut explicit_delay = 0u64;
    let mut has_explicit_delay = false;
    while let Some(step) = steps.get(index) {
        match step {
            crate::config::MacroStep::Delay { delay_ms } => {
                has_explicit_delay = true;
                explicit_delay = explicit_delay.saturating_add(u64::from(*delay_ms));
                index += 1;
            }
            crate::config::MacroStep::Action { .. } => {
                let delay = if has_explicit_delay {
                    explicit_delay
                } else {
                    u64::from(default_interval_ms)
                };
                return Ok(Some((
                    index,
                    now_us.saturating_add(delay.saturating_mul(1000)),
                )));
            }
            crate::config::MacroStep::Text { .. } => {
                return Err("unexpanded text in macro scheduler".into());
            }
        }
    }
    Ok(None)
}

#[derive(Default)]
pub struct Filter(Option<(u64, bool)>);
impl Filter {
    pub fn accept(&mut self, us: u64, positive: bool, ms: u32) -> bool {
        if let Some((last, dir)) = self.0
            && positive != dir
            && us
                .checked_sub(last)
                .is_some_and(|gap| gap < u64::from(ms) * 1000)
        {
            return false;
        }
        self.0 = Some((us, positive));
        true
    }
}

#[derive(Default)]
struct DialFilter {
    window: Filter,
    lock: Option<(bool, u64)>,
    pending: u16,
}
impl DialFilter {
    fn accept(&mut self, us: u64, positive: bool, ms: u32, confirmations: u16) -> bool {
        if confirmations == 0 {
            return self.window.accept(us, positive, ms);
        }
        if let Some((dir, last)) = self.lock
            && dir != positive
            && us.saturating_sub(last) < u64::from(ms) * 1000
        {
            self.pending += 1;
            if self.pending < confirmations {
                self.lock = Some((dir, us));
                return false;
            }
        }
        self.lock = Some((positive, us));
        self.pending = 0;
        true
    }
}
pub mod mouse;
pub struct Engine {
    mouse: mouse::MouseState,
    pub cfg: Config,
    held: BTreeMap<String, Vec<K>>,
    repeaters: BTreeMap<String, RepeatState>,
    native_repeat_suppressed: BTreeSet<String>,
    cycle_positions: BTreeMap<String, usize>,
    macros: BTreeMap<String, MacroState>,
    macro_completions: u64,
    down: Vec<K>,
    dial: DialFilter,
}
#[derive(Clone)]
struct RepeatState {
    kind: RepeatKind,
    cycle_actions: Option<Vec<String>>,
    next_us: u64,
}
#[derive(Clone)]
struct MacroState {
    steps: Vec<crate::config::MacroStep>,
    default_interval_ms: u32,
    next_step: usize,
    next_us: u64,
}
#[derive(Clone, Copy, PartialEq)]
enum RepeatKind {
    Binding(crate::config::RepeatPolicy),
    Cycle(crate::config::CycleRepeatPolicy),
}
impl Engine {
    pub fn new(cfg: Config) -> Self {
        Self {
            cfg,
            mouse: Default::default(),
            held: BTreeMap::new(),
            repeaters: BTreeMap::new(),
            native_repeat_suppressed: BTreeSet::new(),
            cycle_positions: BTreeMap::new(),
            macros: BTreeMap::new(),
            macro_completions: 0,
            down: vec![],
            dial: DialFilter::default(),
        }
    }
    pub fn indices(&self) -> (usize, usize, usize) {
        let i = self
            .cfg
            .profiles
            .iter()
            .position(|p| p.name == self.cfg.active_profile)
            .unwrap();
        let p = &self.cfg.profiles[i];
        (
            i,
            p.groups.iter().position(|g| g.name == p.group).unwrap(),
            p.modes.iter().position(|m| m.name == p.mode).unwrap(),
        )
    }
    pub fn status(&self) -> String {
        let p = &self.cfg.profiles[self.indices().0];
        format!(
            "profile={} group={} dial={} center={} wheel_ms={} dial_ms={}",
            p.name, p.group, p.mode, p.center, self.cfg.wheel_reversal_ms, p.dial_reversal_ms
        )
    }
    pub fn names(&self, kind: &str) -> Result<Vec<String>> {
        let p = &self.cfg.profiles[self.indices().0];
        Ok(match kind {
            "profile" => self
                .cfg
                .device_profile_order
                .clone()
                .unwrap_or_else(|| self.cfg.profiles.iter().map(|x| x.name.clone()).collect()),
            "group" => p.groups.iter().map(|x| x.name.clone()).collect(),
            "dial" => p.modes.iter().map(|x| x.name.clone()).collect(),
            _ => return Err("expected profile, group or dial".into()),
        })
    }
    pub fn select(&mut self, kind: &str, target: &str) -> Result<Vec<Event>> {
        self.switch(kind, target, true)
    }
    fn switch(&mut self, kind: &str, target: &str, release: bool) -> Result<Vec<Event>> {
        let names = self.names(kind)?;
        let (i, g, m) = self.indices();
        let index = match kind {
            "profile" => i,
            "group" => g,
            _ => m,
        };
        let n = names.len();
        let selected = match target {
            "next" => names[(index + 1) % n].clone(),
            "previous" => names[(index + n - 1) % n].clone(),
            name if names.iter().any(|s| s == name) => name.to_string(),
            _ => return Err(format!("unknown {kind} {target}").into()),
        };
        let mut out = vec![];
        if release && kind != "dial" {
            out = self.release_all();
        }
        let p = &mut self.cfg.profiles[i];
        match kind {
            "profile" => self.cfg.active_profile = selected,
            "group" => p.group = selected,
            _ => p.mode = selected,
        }
        if kind == "profile"
            && let Some(ms) = self
                .cfg
                .device_profile_reversal_ms
                .get(&self.cfg.active_profile)
        {
            self.cfg.wheel_reversal_ms = *ms;
            self.cfg.wheel_reversal_is_default = false;
        }
        self.dial = DialFilter::default();
        self.cycle_positions.clear();
        self.macros.clear();
        Ok(out)
    }
    pub fn reset_dial_filter(&mut self) {
        self.dial = DialFilter::default();
    }
    pub fn reset_wheel_filter(&mut self) {
        self.mouse = Default::default();
    }
    pub fn release_all(&mut self) -> Vec<Event> {
        self.held.clear();
        self.repeaters.clear();
        self.native_repeat_suppressed.clear();
        self.cycle_positions.clear();
        self.macros.clear();
        self.mouse = Default::default();
        self.dial = DialFilter::default();
        self.down
            .drain(..)
            .rev()
            .map(|k| Event::Key(k, false))
            .collect()
    }
    pub fn up(&mut self, key: &str) -> Vec<Event> {
        self.repeaters.remove(key);
        self.native_repeat_suppressed.remove(key);
        let mut out = vec![];
        if let Some(keys) = self.held.remove(key) {
            for k in keys.into_iter().rev() {
                if !self.held.values().any(|v| v.contains(&k)) {
                    self.down.retain(|x| *x != k);
                    out.push(Event::Key(k, false));
                }
            }
        }
        out
    }
    pub fn press(&mut self, key: &str, us: u64) -> Result<Vec<Event>> {
        Ok(self
            .activate(key, us)?
            .map_or_else(Vec::new, |(_, events)| events))
    }
    /// Return the original binding even if dispatch changes the current group.
    pub fn activate(&mut self, key: &str, us: u64) -> Result<Option<(String, Vec<Event>)>> {
        if self.held.contains_key(key) {
            return Ok(None);
        }
        let (i, g, m) = self.indices();
        let p = &self.cfg.profiles[i];
        if matches!(key, "+" | "-")
            && !self
                .dial
                .accept(us, key == "+", p.dial_reversal_ms, p.dial_confirmations)
        {
            return Ok(None);
        }
        // Reversal filtering must happen before macro dispatch so a rejected
        // dial event cannot advance or restart a macro.
        if self.macros.contains_key(key) {
            self.held.insert(key.into(), vec![]);
            self.native_repeat_suppressed.insert(key.into());
            return Ok(None);
        }
        if let Some(definition) = p.groups[g].macros.get(key).cloned() {
            let steps = expand_macro(&definition)?;
            let Some(crate::config::MacroStep::Action { action: first }) = steps.first() else {
                return Err("validated macro has no first action".into());
            };
            let events = self.pulse_binding(first)?;
            self.held.insert(key.into(), vec![]);
            self.native_repeat_suppressed.insert(key.into());
            if let Some((next_step, next_us)) =
                macro_deadline(&steps, 1, us, definition.default_interval_ms)?
            {
                self.macros.insert(
                    key.into(),
                    MacroState {
                        steps,
                        default_interval_ms: definition.default_interval_ms,
                        next_step,
                        next_us,
                    },
                );
            } else {
                self.macro_completions = self.macro_completions.saturating_add(1);
            }
            return Ok(Some((format!("macro:{key}"), events)));
        }
        let cycles = p.groups[g].cycles.get(key).cloned();
        let cycle_policy = p.groups[g]
            .cycle_repeat
            .get(key)
            .copied()
            .unwrap_or_default();
        let cycle_index = cycles
            .as_ref()
            .map(|actions| self.cycle_positions.get(key).copied().unwrap_or(0) % actions.len());
        let binding = if let (Some(actions), Some(index)) = (&cycles, cycle_index) {
            actions[index].as_str()
        } else {
            match key {
                k if crate::config::mouse_control(k) => {
                    p.groups[g].buttons.get(k).map(String::as_str).unwrap_or(k)
                }
                "DIAL_PRESS" => &p.center,
                "+" | "-" => {
                    if key == "+" {
                        &p.modes[m].clockwise
                    } else {
                        &p.modes[m].counterclockwise
                    }
                }
                k if crate::config::keyboard_key(k) => p.groups[g]
                    .buttons
                    .get(k)
                    .ok_or("missing keyboard binding")?,
                k if button(k) => p.groups[g]
                    .buttons
                    .get(k)
                    .map(String::as_str)
                    .unwrap_or("disabled"),
                _ => return Err(format!("unknown control {key}").into()),
            }
        };
        let binding = binding.to_owned();
        let changes_selection = matches!(action(&binding)?, Action::Switch(..));
        let repeat_policy = p.groups[g]
            .repeat
            .get(key)
            .copied()
            .filter(|policy| policy.repeat_enabled);
        if cycles.is_some() && cycle_policy.mode == crate::config::CycleRepeatMode::Cycle {
            let events = self.pulse_binding(&binding)?;
            self.held.insert(key.into(), vec![]);
            self.repeaters.insert(
                key.into(),
                RepeatState {
                    kind: RepeatKind::Cycle(cycle_policy),
                    cycle_actions: cycles.clone(),
                    next_us: us.saturating_add(u64::from(cycle_policy.repeat_delay_ms) * 1000),
                },
            );
            if let Some(actions) = cycles
                && !changes_selection
                && self.indices() == (i, g, m)
            {
                self.cycle_positions
                    .insert(key.into(), (cycle_index.unwrap_or(0) + 1) % actions.len());
            }
            return Ok(Some((binding, events)));
        }
        if cycles.is_some() && cycle_policy.mode == crate::config::CycleRepeatMode::None {
            self.native_repeat_suppressed.insert(key.into());
            if matches!(
                action(&binding)?,
                Action::Keys(_) | Action::Scroll(..) | Action::Sequence(_)
            ) {
                let events = self.pulse_binding(&binding)?;
                self.held.insert(key.into(), vec![]);
                if let Some(actions) = cycles
                    && !changes_selection
                    && self.indices() == (i, g, m)
                {
                    self.cycle_positions
                        .insert(key.into(), (cycle_index.unwrap_or(0) + 1) % actions.len());
                }
                return Ok(Some((binding, events)));
            }
        }
        if let Some(policy) = repeat_policy {
            let events = self.pulse_binding(&binding)?;
            self.held.insert(key.into(), vec![]);
            self.repeaters.insert(
                key.into(),
                RepeatState {
                    kind: RepeatKind::Binding(policy),
                    cycle_actions: None,
                    next_us: us.saturating_add(u64::from(policy.repeat_delay_ms) * 1000),
                },
            );
            return Ok(Some((binding, events)));
        }
        let mut out = vec![];
        let mut held = vec![];
        match action(&binding)? {
            Action::Disabled | Action::Bash => (),
            Action::Sequence(steps) => {
                for item in steps {
                    match item {
                        Action::Keys(keys) => {
                            let fresh: Vec<_> = keys
                                .into_iter()
                                .filter(|k| !self.down.contains(k))
                                .collect();
                            out.extend(fresh.iter().map(|&k| Event::Key(k, true)));
                            out.extend(fresh.into_iter().rev().map(|k| Event::Key(k, false)));
                        }
                        Action::Scroll(x, y) => out.push(Event::Scroll(x, y)),
                        _ => unreachable!(),
                    }
                }
            }
            Action::Switch(kind, target) => {
                out = self.switch(
                    kind,
                    target,
                    !key.starts_with("KEY_") && !crate::config::mouse_control(key),
                )?
            }
            Action::Scroll(x, y) => out.push(Event::Scroll(x, y)),
            Action::Keys(keys) => {
                for &k in &keys {
                    if !self.down.contains(&k) {
                        self.down.push(k);
                        out.push(Event::Key(k, true))
                    }
                }
                held = keys
            }
        }
        self.held.insert(key.into(), held);
        if let (Some(actions), Some(index)) = (cycles, cycle_index)
            && !changes_selection
            && self.indices() == (i, g, m)
        {
            self.cycle_positions
                .insert(key.into(), (index + 1) % actions.len());
        }
        if matches!(key, "+" | "-") {
            out.extend(self.up(key))
        }
        Ok(Some((binding, out)))
    }

    fn pulse_keys(&mut self, keys: Vec<K>, out: &mut Vec<Event>) {
        let fresh: Vec<_> = keys
            .iter()
            .copied()
            .filter(|key| !self.down.contains(key))
            .collect();
        let pointer_button = fresh.iter().any(|key| key.0 >= 272);
        out.extend(fresh.iter().map(|&key| Event::Key(key, true)));
        if pointer_button {
            out.push(Event::FrameEnd);
        }
        for key in keys {
            let modifier = matches!(
                key,
                K::KEY_LEFTCTRL
                    | K::KEY_RIGHTCTRL
                    | K::KEY_LEFTSHIFT
                    | K::KEY_RIGHTSHIFT
                    | K::KEY_LEFTALT
                    | K::KEY_RIGHTALT
                    | K::KEY_LEFTMETA
                    | K::KEY_RIGHTMETA
            );
            if self.down.contains(&key) && key.0 < 256 && !modifier {
                out.push(Event::Repeat(key));
            }
        }
        out.extend(fresh.into_iter().rev().map(|key| Event::Key(key, false)));
    }

    fn pulse_binding(&mut self, binding: &str) -> Result<Vec<Event>> {
        let mut out = Vec::new();
        match action(binding)? {
            Action::Keys(keys) => self.pulse_keys(keys, &mut out),
            Action::Scroll(x, y) => out.push(Event::Scroll(x, y)),
            Action::Sequence(items) => {
                for item in items {
                    match item {
                        Action::Keys(keys) => self.pulse_keys(keys, &mut out),
                        Action::Scroll(x, y) => out.push(Event::Scroll(x, y)),
                        _ => return Err("hold-to-repeat action is not repeatable".into()),
                    }
                }
            }
            _ => return Err("hold-to-repeat action is not repeatable".into()),
        }
        Ok(out)
    }

    /// Run due hold-to-repeat activations. Missed intervals are not replayed
    /// in a burst: each call emits at most one action per held source.
    pub fn advance_time(&mut self, now_us: u64) -> Result<Vec<Event>> {
        let macro_sources = self.macros.keys().cloned().collect::<Vec<_>>();
        let mut macro_out = Vec::new();
        for source in macro_sources {
            let Some(state) = self.macros.get(&source).cloned() else {
                continue;
            };
            if now_us < state.next_us {
                continue;
            }
            let Some(crate::config::MacroStep::Action { action }) =
                state.steps.get(state.next_step)
            else {
                self.macros.remove(&source);
                continue;
            };
            macro_out.extend(self.pulse_binding(action)?);
            if let Some((next_step, next_us)) = macro_deadline(
                &state.steps,
                state.next_step + 1,
                now_us,
                state.default_interval_ms,
            )? {
                if let Some(active) = self.macros.get_mut(&source) {
                    active.next_step = next_step;
                    active.next_us = next_us;
                }
            } else {
                self.macros.remove(&source);
                self.macro_completions = self.macro_completions.saturating_add(1);
            }
        }
        let sources: Vec<_> = self.repeaters.keys().cloned().collect();
        let mut out = macro_out;
        for source in sources {
            let (profile_index, group_index, _) = self.indices();
            let profile = &self.cfg.profiles[profile_index];
            let group = &profile.groups[group_index];
            let Some(state) = self.repeaters.get(&source).cloned() else {
                continue;
            };
            if now_us < state.next_us {
                continue;
            }
            match state.kind {
                RepeatKind::Binding(policy) => {
                    let effective = group.repeat.get(&source).copied();
                    if effective != Some(policy) || !policy.repeat_enabled {
                        self.repeaters.remove(&source);
                        continue;
                    }
                    let binding = match source.as_str() {
                        "DIAL_PRESS" => profile.center.as_str(),
                        control if crate::config::mouse_control(control) => group
                            .buttons
                            .get(control)
                            .map(String::as_str)
                            .unwrap_or(control),
                        control
                            if crate::config::button(control)
                                || crate::config::keyboard_key(control) =>
                        {
                            group
                                .buttons
                                .get(control)
                                .map(String::as_str)
                                .unwrap_or("disabled")
                        }
                        _ => "disabled",
                    }
                    .to_owned();
                    out.extend(self.pulse_binding(&binding)?);
                    if let Some(state) = self.repeaters.get_mut(&source) {
                        state.next_us =
                            now_us.saturating_add(u64::from(policy.repeat_interval_ms) * 1000);
                    }
                }
                RepeatKind::Cycle(policy) => {
                    let effective = group.cycle_repeat.get(&source).copied().unwrap_or_default();
                    let Some(actions) = group.cycles.get(&source).cloned() else {
                        self.repeaters.remove(&source);
                        continue;
                    };
                    if effective != policy
                        || policy.mode != crate::config::CycleRepeatMode::Cycle
                        || state.cycle_actions.as_ref() != Some(&actions)
                    {
                        self.repeaters.remove(&source);
                        continue;
                    }
                    let index =
                        self.cycle_positions.get(&source).copied().unwrap_or(0) % actions.len();
                    let binding = actions[index].clone();
                    out.extend(self.pulse_binding(&binding)?);
                    self.cycle_positions
                        .insert(source.clone(), (index + 1) % actions.len());
                    if let Some(state) = self.repeaters.get_mut(&source) {
                        state.next_us =
                            now_us.saturating_add(u64::from(policy.repeat_interval_ms) * 1000);
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn take_macro_completions(&mut self) -> u64 {
        std::mem::take(&mut self.macro_completions)
    }

    pub fn macro_running(&self) -> bool {
        !self.macros.is_empty()
    }

    pub fn next_repeat_us(&self) -> Option<u64> {
        self.repeaters
            .values()
            .map(|state| state.next_us)
            .chain(self.macros.values().map(|state| state.next_us))
            .min()
    }

    /// Replace saved settings in place, resetting only cycle positions whose
    /// effective action list changed in the currently selected profile/group.
    pub fn configure(&mut self, cfg: Config) {
        let (old_pi, old_gi, old_mi) = self.indices();
        let profile_name = self.cfg.profiles[old_pi].name.clone();
        let group_name = self.cfg.profiles[old_pi].groups[old_gi].name.clone();
        let mode_name = self.cfg.profiles[old_pi].modes[old_mi].name.clone();
        let old_cycles = self.cfg.profiles[old_pi].groups[old_gi].cycles.clone();
        let old_macros = self.cfg.profiles[old_pi].groups[old_gi].macros.clone();
        let new_profile = cfg.profiles.iter().find(|p| p.name == profile_name);
        let context_changed =
            new_profile.is_none_or(|p| p.group != group_name || p.mode != mode_name);
        let new_cycles = new_profile
            .and_then(|p| p.groups.iter().find(|g| g.name == p.group))
            .map(|g| g.cycles.clone());
        let new_macros = new_profile
            .and_then(|p| p.groups.iter().find(|g| g.name == p.group))
            .map(|g| g.macros.clone());
        let new_group = new_profile.and_then(|p| p.groups.iter().find(|g| g.name == p.group));
        if context_changed {
            self.cycle_positions.clear();
            self.repeaters.clear();
            self.macros.clear();
        } else if let Some(new_cycles) = new_cycles {
            self.cycle_positions
                .retain(|control, _| old_cycles.get(control) == new_cycles.get(control));
            let old_group = &self.cfg.profiles[old_pi].groups[old_gi];
            self.repeaters.retain(|control, state| {
                let Some(new_group) = new_group else {
                    return false;
                };
                match state.kind {
                    RepeatKind::Binding(policy) => {
                        old_group.repeat.get(control) == Some(&policy)
                            && new_group.repeat.get(control) == Some(&policy)
                    }
                    RepeatKind::Cycle(policy) => {
                        old_group
                            .cycle_repeat
                            .get(control)
                            .copied()
                            .unwrap_or_default()
                            == policy
                            && new_group
                                .cycle_repeat
                                .get(control)
                                .copied()
                                .unwrap_or_default()
                                == policy
                            && old_group.cycles.get(control) == new_group.cycles.get(control)
                            && state.cycle_actions.as_ref() == new_group.cycles.get(control)
                    }
                }
            });
            self.macros.retain(|control, _| {
                old_macros.get(control)
                    == new_macros.as_ref().and_then(|macros| macros.get(control))
            });
        } else {
            self.cycle_positions.clear();
            self.repeaters.clear();
            self.macros.clear();
        }
        self.cfg = cfg;
    }
}

impl Engine {
    /// Passthrough participates in the same held-key accounting as shortcuts.
    pub fn keyboard(
        &mut self,
        input: crate::hardware::inventory::Input,
        us: u64,
    ) -> Result<(Option<String>, Vec<Event>)> {
        use crate::hardware::inventory::{Control::Key, Input};
        let code = match input {
            Input::Press(Key(k)) | Input::Release(Key(k)) | Input::Repeat(Key(k))
                if (1..=255).contains(&k) =>
            {
                K(k)
            }
            _ => return Err("invalid keyboard input".into()),
        };
        let key = format!("{code:?}");
        let events = match input {
            Input::Release(_) => self.up(&key),
            Input::Repeat(_) if self.native_repeat_suppressed.contains(&key) => vec![],
            Input::Repeat(_) => self
                .held
                .get(&key)
                .and_then(|v| v.last())
                .filter(|k| k.0 < 256)
                .map(|k| vec![Event::Repeat(*k)])
                .unwrap_or_default(),
            _ if self.held.contains_key(&key) => vec![],
            _ => {
                let (i, g, _) = self.indices();
                if self.cfg.profiles[i].groups[g].buttons.contains_key(&key)
                    || self.cfg.profiles[i].groups[g].cycles.contains_key(&key)
                    || self.cfg.profiles[i].groups[g].macros.contains_key(&key)
                {
                    let (action, events) =
                        self.activate(&key, us)?.ok_or("duplicate activation")?;
                    return Ok((Some(action), events));
                }
                self.held.insert(key, vec![code]);
                if self.down.contains(&code) {
                    vec![]
                } else {
                    self.down.push(code);
                    vec![Event::Key(code, true)]
                }
            }
        };
        Ok((None, events))
    }
}
