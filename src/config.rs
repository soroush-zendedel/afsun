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
    /// Saved hardware identities eligible for a separately approved keyboard session.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub external_keyboard: BTreeSet<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub streaming: BTreeMap<String, crate::streaming::Settings>,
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
    #[serde(default, skip_serializing_if = "Notifications::is_default")]
    pub notifications: Notifications,
    #[serde(skip)]
    pub wheel_reversal_is_default: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Notifications {
    pub enabled: bool,
    pub profile_changes: bool,
    pub group_changes: bool,
    pub dial_mode_changes: bool,
    pub connection_changes: bool,
    pub command_failures: bool,
    pub macro_events: bool,
    pub command_successes: bool,
    pub duration_ms: u32,
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            enabled: false,
            profile_changes: true,
            group_changes: true,
            dial_mode_changes: true,
            connection_changes: false,
            command_failures: true,
            macro_events: false,
            command_successes: false,
            duration_ms: 2000,
        }
    }
}

impl Notifications {
    fn is_default(&self) -> bool {
        self == &Self::default()
    }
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub macros: BTreeMap<String, MacroDefinition>,
}

/// A bounded sequential input sequence. Text uses an explicitly documented
/// US-QWERTY evdev mapping; it never invokes a shell or clipboard API.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MacroDefinition {
    #[serde(default = "macro_interval_ms")]
    pub default_interval_ms: u32,
    pub steps: Vec<MacroStep>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub enum MacroStep {
    Action { action: String },
    Text { text: String },
    Delay { delay_ms: u32 },
}

fn macro_interval_ms() -> u32 {
    30
}

/// Expand printable ASCII using physical evdev keys for a US-QWERTY layout.
/// The host's active layout interprets those events, so non-US layouts can
/// produce different characters. Unicode is rejected rather than guessed.
pub fn macro_text_actions(text: &str) -> Result<Vec<String>> {
    let mut actions = Vec::with_capacity(text.len());
    for ch in text.chars() {
        let (key, shift) = match ch {
            'a'..='z' => (format!("KEY_{}", ch.to_ascii_uppercase()), false),
            'A'..='Z' => (format!("KEY_{ch}"), true),
            '1'..='9' => (format!("KEY_{ch}"), false),
            '0' => ("KEY_0".into(), false),
            ' ' => ("KEY_SPACE".into(), false),
            '-' | '_' => ("KEY_MINUS".into(), ch == '_'),
            '=' | '+' => ("KEY_EQUAL".into(), ch == '+'),
            '[' | '{' => ("KEY_LEFTBRACE".into(), ch == '{'),
            ']' | '}' => ("KEY_RIGHTBRACE".into(), ch == '}'),
            '\\' | '|' => ("KEY_BACKSLASH".into(), ch == '|'),
            ';' | ':' => ("KEY_SEMICOLON".into(), ch == ':'),
            '\'' | '"' => ("KEY_APOSTROPHE".into(), ch == '"'),
            '`' | '~' => ("KEY_GRAVE".into(), ch == '~'),
            ',' | '<' => ("KEY_COMMA".into(), ch == '<'),
            '.' | '>' => ("KEY_DOT".into(), ch == '>'),
            '/' | '?' => ("KEY_SLASH".into(), ch == '?'),
            '!' => ("KEY_1".into(), true),
            '@' => ("KEY_2".into(), true),
            '#' => ("KEY_3".into(), true),
            '$' => ("KEY_4".into(), true),
            '%' => ("KEY_5".into(), true),
            '^' => ("KEY_6".into(), true),
            '&' => ("KEY_7".into(), true),
            '*' => ("KEY_8".into(), true),
            '(' => ("KEY_9".into(), true),
            ')' => ("KEY_0".into(), true),
            _ => return Err(format!("macro text contains unsupported character {ch:?}; only printable ASCII is supported").into()),
        };
        let action = if shift {
            format!("Shift+{}", key.trim_start_matches("KEY_"))
        } else {
            key
        };
        // Validate here so text support and ordinary macro actions share the
        // same key-name parser.
        if !matches!(
            crate::engine::action(&action)?,
            crate::engine::Action::Keys(_)
        ) {
            return Err("text expansion did not produce a keyboard action".into());
        }
        actions.push(action);
    }
    Ok(actions)
}

pub const MACRO_MAX_STEPS: usize = 64;
pub const MACRO_MAX_TEXT_CHARS: usize = 256;
pub const MACRO_MAX_STEP_DELAY_MS: u32 = 60_000;
pub const MACRO_MAX_TOTAL_MS: u64 = 120_000;

pub fn validate_macro(control: &str, definition: &MacroDefinition) -> Result<()> {
    if !cycleable_control(control) {
        return Err(format!("macros are not supported for {control}").into());
    }
    if definition.steps.is_empty() || definition.steps.len() > MACRO_MAX_STEPS {
        return Err(format!("a macro must contain 1..={MACRO_MAX_STEPS} steps").into());
    }
    if definition.default_interval_ms > 10_000 {
        return Err("macro default interval must be 0..10000 ms".into());
    }
    if matches!(definition.steps.first(), Some(MacroStep::Delay { .. })) {
        return Err("a macro must begin with an action or text step".into());
    }
    if matches!(definition.steps.last(), Some(MacroStep::Delay { .. })) {
        return Err("a macro cannot end with a delay step".into());
    }
    let mut actions = 0u64;
    let mut explicit_delay = 0u64;
    for step in &definition.steps {
        match step {
            MacroStep::Action { action: value } => {
                if !matches!(
                    crate::engine::action(value)?,
                    crate::engine::Action::Keys(_) | crate::engine::Action::Scroll(..)
                ) {
                    return Err("macro steps support keyboard shortcuts, mouse clicks, and wheel actions only".into());
                }
                actions += 1;
            }
            MacroStep::Text { text } => {
                if text.is_empty() || text.chars().count() > MACRO_MAX_TEXT_CHARS {
                    return Err(format!("macro text must contain 1..={MACRO_MAX_TEXT_CHARS} printable ASCII characters").into());
                }
                actions = actions.saturating_add(macro_text_actions(text)?.len() as u64);
            }
            MacroStep::Delay { delay_ms } => {
                if *delay_ms > MACRO_MAX_STEP_DELAY_MS {
                    return Err(format!(
                        "macro step delay must be 0..={MACRO_MAX_STEP_DELAY_MS} ms"
                    )
                    .into());
                }
                explicit_delay = explicit_delay.saturating_add(u64::from(*delay_ms));
            }
        }
    }
    if actions == 0 {
        return Err("a macro must contain at least one output action".into());
    }
    let total = explicit_delay.saturating_add(
        actions
            .saturating_sub(1)
            .saturating_mul(u64::from(definition.default_interval_ms)),
    );
    if total > MACRO_MAX_TOTAL_MS {
        return Err(format!("macro duration exceeds {} ms", MACRO_MAX_TOTAL_MS).into());
    }
    Ok(())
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
    #[serde(default)]
    external_keyboard: BTreeSet<String>,
    #[serde(default)]
    streaming: BTreeMap<String, crate::streaming::Settings>,
    active_profile: String,
    profiles: Vec<Profile>,
    #[serde(default)]
    wheel_reversal_ms: Option<u32>,
    #[serde(default = "default_log_limit")]
    log_limit: usize,
    #[serde(default)]
    notifications: Notifications,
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
            external_keyboard: input.external_keyboard,
            streaming: input.streaming,
            active_profile: input.active_profile,
            profiles: input.profiles,
            device_profile_order: None,
            device_profile_reversal_ms: Default::default(),
            wheel_reversal_ms: input.wheel_reversal_ms.unwrap_or_else(window),
            log_limit: input.log_limit,
            notifications: input.notifications,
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
        if !(250..=10_000).contains(&self.notifications.duration_ms) {
            return Err("notifications.duration_ms must be 250..10000".into());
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
                for (control, macro_) in &g.macros {
                    validate_macro(control, macro_)?;
                    if g.buttons.contains_key(control)
                        || g.cycles.contains_key(control)
                        || g.repeat
                            .get(control)
                            .is_some_and(|policy| policy.repeat_enabled)
                    {
                        return Err(format!(
                            "{control} cannot combine a macro with an ordinary binding, cycle, or Hold-to-Repeat"
                        )
                        .into());
                    }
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
