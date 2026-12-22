use crate::{
    Result,
    config::{Config, button},
};
use evdev::KeyCode as K;
use std::collections::BTreeMap;

#[derive(Debug, PartialEq, Clone)]
pub enum Event {
    Key(K, bool),
    Scroll(i32, i32),
}
pub enum Action {
    Keys(Vec<K>),
    Scroll(i32, i32),
    Switch(&'static str, &'static str),
    Sequence(Vec<Action>),
    Bash,
    Disabled,
}
pub fn command_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
pub fn action(s: &str) -> Result<Action> {
    use Action::*;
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
        "profile.next" => Switch("profile", "next"),
        "profile.previous" => Switch("profile", "previous"),
        "group.next" => Switch("group", "next"),
        "group.previous" => Switch("group", "previous"),
        "dial.next_mode" => Switch("dial", "next"),
        "dial.previous_mode" => Switch("dial", "previous"),
        "Mouse.ScrollUp" => Scroll(0, 1),
        "Mouse.ScrollDown" => Scroll(0, -1),
        "Mouse.ScrollLeft" => Scroll(-1, 0),
        "Mouse.ScrollRight" => Scroll(1, 0),
        _ => {
            let mut keys = vec![];
            for word in s.split('+') {
                let code = match word {
                    "Ctrl" => K::KEY_LEFTCTRL,
                    "Shift" => K::KEY_LEFTSHIFT,
                    "Alt" => K::KEY_LEFTALT,
                    "Super" => K::KEY_LEFTMETA,
                    "Escape" => K::KEY_ESC,
                    "Mouse.LeftClick" => K::BTN_LEFT,
                    "Mouse.RightClick" => K::BTN_RIGHT,
                    "Mouse.MiddleClick" => K::BTN_MIDDLE,
                    _ => format!("KEY_{}", word.to_ascii_uppercase())
                        .parse::<K>()
                        .map_err(|_| format!("unknown action or key {word:?}"))?,
                };
                if code == K::KEY_UNKNOWN
                    || code.0 == 0
                    || code.0 > 255 && !matches!(code, K::BTN_LEFT | K::BTN_RIGHT | K::BTN_MIDDLE)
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
pub struct Engine {
    pub cfg: Config,
    held: BTreeMap<String, Vec<K>>,
    down: Vec<K>,
    dial: DialFilter,
}
impl Engine {
    pub fn new(cfg: Config) -> Self {
        Self {
            cfg,
            held: BTreeMap::new(),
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
            "profile" => self.cfg.profiles.iter().map(|x| x.name.clone()).collect(),
            "group" => p.groups.iter().map(|x| x.name.clone()).collect(),
            "dial" => p.modes.iter().map(|x| x.name.clone()).collect(),
            _ => return Err("expected profile, group or dial".into()),
        })
    }
    pub fn select(&mut self, kind: &str, target: &str) -> Result<Vec<Event>> {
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
        if kind != "dial" {
            out = self.release_all();
        }
        let p = &mut self.cfg.profiles[i];
        match kind {
            "profile" => self.cfg.active_profile = selected,
            "group" => p.group = selected,
            _ => p.mode = selected,
        }
        self.dial = DialFilter::default();
        Ok(out)
    }
    pub fn release_all(&mut self) -> Vec<Event> {
        self.held.clear();
        self.dial = DialFilter::default();
        self.down
            .drain(..)
            .rev()
            .map(|k| Event::Key(k, false))
            .collect()
    }
    pub fn up(&mut self, key: &str) -> Vec<Event> {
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
        let binding = match key {
            "DIAL_PRESS" => &p.center,
            "+" | "-" => {
                if !self
                    .dial
                    .accept(us, key == "+", p.dial_reversal_ms, p.dial_confirmations)
                {
                    return Ok(None);
                }
                if key == "+" {
                    &p.modes[m].clockwise
                } else {
                    &p.modes[m].counterclockwise
                }
            }
            k if button(k) => p.groups[g]
                .buttons
                .get(k)
                .map(String::as_str)
                .unwrap_or("disabled"),
            _ => return Err(format!("unknown control {key}").into()),
        };
        let binding = binding.to_owned();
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
            Action::Switch(kind, target) => out = self.select(kind, target)?,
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
        if matches!(key, "+" | "-") {
            out.extend(self.up(key))
        }
        Ok(Some((binding, out)))
    }
}
