mod persistence;
use crate::{Result, engine::action};
use serde::{Deserialize, Deserializer, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

pub const DEFAULT: &str = include_str!("../packaging/config.toml");
#[derive(Clone, PartialEq, Serialize)]
pub struct Config {
    pub version: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub devices: Option<Vec<crate::devices::SavedDevice>>,
    pub active_profile: String,
    pub profiles: Vec<Profile>,
    /// Runtime-only sequence set by a managed device. It is intentionally not
    /// serialized into the shared configuration root.
    #[serde(skip)]
    pub device_profile_order: Option<Vec<String>>,
    /// Runtime-only per-profile reversal values from one saved device.
    #[serde(skip)]
    pub device_profile_reversal_ms: std::collections::BTreeMap<String, u32>,
    pub wheel_reversal_ms: u32,
    #[serde(default = "default_log_limit")]
    pub log_limit: usize,
    #[serde(skip)]
    pub wheel_reversal_is_default: bool,
}
pub fn default_log_limit() -> usize {
    33
}
fn window() -> u32 {
    10
}
fn cycle() -> String {
    "dial.next_mode".into()
}
#[derive(Clone, PartialEq, Serialize)]
pub struct Profile {
    pub name: String,
    pub group: String,
    pub mode: String,
    #[serde(default = "cycle")]
    pub center: String,
    pub dial_reversal_ms: u32,
    #[serde(default)]
    pub dial_confirmations: u16,
    pub groups: Vec<Group>,
    pub modes: Vec<Mode>,
    #[serde(skip)]
    pub dial_reversal_is_default: bool,
}
#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub name: String,
    pub buttons: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub repeat: BTreeMap<String, RepeatPolicy>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cycles: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cycle_repeat: BTreeMap<String, CycleRepeatPolicy>,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RepeatPolicy {
    #[serde(default)]
    pub repeat_enabled: bool,
    #[serde(default = "repeat_delay_ms")]
    pub repeat_delay_ms: u32,
    #[serde(default = "repeat_interval_ms")]
    pub repeat_interval_ms: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CycleRepeatMode {
    #[default]
    Native,
    None,
    Cycle,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CycleRepeatPolicy {
    #[serde(default)]
    pub mode: CycleRepeatMode,
    #[serde(default = "repeat_delay_ms")]
    pub repeat_delay_ms: u32,
    #[serde(default = "repeat_interval_ms")]
    pub repeat_interval_ms: u32,
}

impl Default for CycleRepeatPolicy {
    fn default() -> Self {
        Self {
            mode: CycleRepeatMode::Native,
            repeat_delay_ms: repeat_delay_ms(),
            repeat_interval_ms: repeat_interval_ms(),
        }
    }
}

impl CycleRepeatPolicy {
    pub fn cycle(delay_ms: u32, interval_ms: u32) -> Self {
        Self {
            mode: CycleRepeatMode::Cycle,
            repeat_delay_ms: delay_ms,
            repeat_interval_ms: interval_ms,
        }
    }
}
fn repeat_delay_ms() -> u32 {
    300
}
fn repeat_interval_ms() -> u32 {
    100
}
impl RepeatPolicy {
    pub fn enabled(delay_ms: u32, interval_ms: u32) -> Self {
        Self {
            repeat_enabled: true,
            repeat_delay_ms: delay_ms,
            repeat_interval_ms: interval_ms,
        }
    }
}
#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Mode {
    pub name: String,
    pub clockwise: String,
    pub counterclockwise: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigInput {
    version: u8,
    #[serde(default)]
    devices: Option<Vec<crate::devices::SavedDevice>>,
    active_profile: String,
    profiles: Vec<Profile>,
    #[serde(default)]
    wheel_reversal_ms: Option<u32>,
    #[serde(default = "default_log_limit")]
    log_limit: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileInput {
    name: String,
    group: String,
    mode: String,
    #[serde(default = "cycle")]
    center: String,
    #[serde(default)]
    dial_reversal_ms: Option<u32>,
    #[serde(default)]
    dial_confirmations: u16,
    groups: Vec<Group>,
    modes: Vec<Mode>,
}

impl<'de> Deserialize<'de> for Profile {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let input = ProfileInput::deserialize(deserializer)?;
        Ok(Self {
            name: input.name,
            group: input.group,
            mode: input.mode,
            center: input.center,
            dial_reversal_ms: input.dial_reversal_ms.unwrap_or_else(window),
            dial_confirmations: input.dial_confirmations,
            groups: input.groups,
            modes: input.modes,
            dial_reversal_is_default: input.dial_reversal_ms.is_none(),
        })
    }
}

impl<'de> Deserialize<'de> for Config {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let input = ConfigInput::deserialize(deserializer)?;
        Ok(Self {
            version: input.version,
            devices: input.devices,
            active_profile: input.active_profile,
            profiles: input.profiles,
            device_profile_order: None,
            device_profile_reversal_ms: Default::default(),
            wheel_reversal_ms: input.wheel_reversal_ms.unwrap_or_else(window),
            log_limit: input.log_limit,
            wheel_reversal_is_default: input.wheel_reversal_ms.is_none(),
        })
    }
}

fn names<'a>(items: impl Iterator<Item = &'a String>, active: &str) -> Result<()> {
    let mut seen = BTreeSet::new();
    for n in items {
        if matches!(n.as_str(), "next" | "previous")
            || n.is_empty()
            || !n
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            || !seen.insert(n.as_str())
        {
            return Err(format!("invalid or duplicate name {n:?}").into());
        }
    }
    if !seen.contains(active) {
        return Err(format!("unknown selection {active:?}").into());
    }
    Ok(())
}
pub fn mouse_button(s: &str) -> bool {
    s.starts_with("BTN_")
        && s.parse::<evdev::KeyCode>()
            .is_ok_and(|k| (272..=279).contains(&k.0) && format!("{k:?}") == s)
}
pub fn mouse_control(s: &str) -> bool {
    mouse_button(s) || matches!(s, "WHEEL_UP" | "WHEEL_DOWN" | "WHEEL_LEFT" | "WHEEL_RIGHT")
}
pub fn keyboard_key(s: &str) -> bool {
    s.starts_with("KEY_")
        && s.parse::<evdev::KeyCode>()
            .is_ok_and(|k| (1..=255).contains(&k.0) && format!("{k:?}") == s)
}
pub fn button(s: &str) -> bool {
    (1..=10).any(|n| s == format!("K{n}"))
}
pub fn repeatable_control(s: &str) -> bool {
    button(s) || s == "DIAL_PRESS" || keyboard_key(s) || mouse_button(s)
}
pub fn cycleable_control(s: &str) -> bool {
    button(s) || s == "DIAL_PRESS" || keyboard_key(s) || mouse_control(s) || matches!(s, "+" | "-")
}
pub fn validate_cycle(actions: &[String]) -> Result<()> {
    if !(2..=32).contains(&actions.len()) {
        return Err("a cycle must contain 2..32 actions".into());
    }
    for action_text in actions {
        action(action_text)?;
    }
    Ok(())
}
pub fn validate_repeat(control: &str, policy: RepeatPolicy, binding: Option<&str>) -> Result<()> {
    if !repeatable_control(control) {
        return Err(format!("hold-to-repeat is not supported for {control}").into());
    }
    if policy.repeat_delay_ms > 60_000 || !(1..=60_000).contains(&policy.repeat_interval_ms) {
        return Err("repeat delay must be 0..60000 ms and interval must be 1..60000 ms".into());
    }
    if !policy.repeat_enabled {
        return Ok(());
    }
    let binding = binding.ok_or_else(|| format!("repeat policy for {control} has no binding"))?;
    fn repeatable(action: crate::engine::Action) -> bool {
        use crate::engine::Action;
        match action {
            Action::Keys(_) | Action::Scroll(..) => true,
            Action::Sequence(items) => items.into_iter().all(repeatable),
            Action::Switch(..) | Action::Bash | Action::Disabled => false,
        }
    }
    if !repeatable(action(binding)?) {
        return Err(format!("hold-to-repeat does not support action {binding:?}").into());
    }
    Ok(())
}

pub fn validate_cycle_repeat(
    control: &str,
    policy: CycleRepeatPolicy,
    actions: &[String],
) -> Result<()> {
    if policy.repeat_delay_ms > 60_000 || !(1..=60_000).contains(&policy.repeat_interval_ms) {
        return Err(
            "cycle repeat delay must be 0..60000 ms and interval must be 1..60000 ms".into(),
        );
    }
    if policy.mode == CycleRepeatMode::Cycle {
        if !repeatable_control(control) {
            return Err(format!("cycle repeat is not supported for {control}").into());
        }
        for binding in actions {
            validate_repeat(
                control,
                RepeatPolicy::enabled(policy.repeat_delay_ms, policy.repeat_interval_ms),
                Some(binding),
            )?;
        }
    }
    Ok(())
}
impl Config {
    pub fn parse(text: &str) -> Result<Self> {
        let c: Self = toml::from_str(text)?;
        c.validate()?;
        Ok(c)
    }
    pub fn load(path: &Path) -> Result<Self> {
        Self::parse(&fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?)
    }
    pub fn validate(&self) -> Result<()> {
        crate::devices::validate(self)?;
        if self.log_limit > 1000 {
            return Err("log_limit must be 0..1000".into());
        }
        if self.version != 1 {
            return Err("unsupported config version".into());
        }
        names(self.profiles.iter().map(|p| &p.name), &self.active_profile)?;
        for p in &self.profiles {
            names(p.groups.iter().map(|g| &g.name), &p.group)?;
            names(p.modes.iter().map(|m| &m.name), &p.mode)?;
            if p.dial_confirmations > 0 && p.dial_reversal_ms == 0 {
                return Err("dial_confirmations requires a nonzero dial_reversal_ms".into());
            }
            action(&p.center)?;
            for g in &p.groups {
                for (k, v) in &g.buttons {
                    if !button(k) && k != "DIAL_PRESS" && !keyboard_key(k) && !mouse_control(k) {
                        return Err(format!("unknown button {k}").into());
                    }
                    action(v)?;
                }
                for (control, policy) in &g.repeat {
                    let binding = if control == "DIAL_PRESS" {
                        &p.center
                    } else {
                        g.buttons
                            .get(control)
                            .ok_or_else(|| format!("repeat policy for {control} has no binding"))?
                    };
                    validate_repeat(control, *policy, Some(binding))?;
                }
                for (control, actions) in &g.cycles {
                    if !cycleable_control(control) {
                        return Err(format!("cycles are not supported for {control}").into());
                    }
                    validate_cycle(actions)?;
                    if g.repeat.contains_key(control) {
                        return Err(format!(
                            "{control} cannot combine a cycle with hold-to-repeat"
                        )
                        .into());
                    }
                }
                for (control, policy) in &g.cycle_repeat {
                    let actions = g
                        .cycles
                        .get(control)
                        .ok_or_else(|| format!("cycle repeat policy for {control} has no cycle"))?;
                    validate_cycle_repeat(control, *policy, actions)?;
                }
            }
            for m in &p.modes {
                action(&m.clockwise)?;
                action(&m.counterclockwise)?;
            }
        }
        Ok(())
    }
    pub fn initial() -> Result<Self> {
        let mut cfg = Self::parse(DEFAULT)?;
        cfg.devices = Some(Vec::new());
        Ok(cfg)
    }

    pub fn create(&self, path: &Path) -> Result<()> {
        self.persist(path, false)
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        self.persist(path, true)
    }
    fn persist(&self, path: &Path, replace: bool) -> Result<()> {
        self.validate()?;
        persistence::publish(path, replace, toml::to_string_pretty(self)?.as_bytes())?;
        Ok(())
    }
}
