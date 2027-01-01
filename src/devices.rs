//! Saved preferences never contain a kernel node or live connection state.
mod display;
pub mod runtime;
use crate::{
    Result,
    config::{Config, Mode},
    hardware::{
        RemoteDriver, driver,
        inventory::{
            Device, Driver, Evidence, Identification, Inventory, reliable_serial, usable_location,
        },
        keyboard::Keyboard,
        mouse::Mouse,
        receiver::{self, Function},
    },
};
pub use display::{discovery, discovery_with_config, listing};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SavedDevice {
    pub id: String,
    #[serde(default)]
    pub identity_policy: IdentityPolicy,
    pub driver: String,
    /// Remote acquisition mode. Omitted legacy entries remain Standard HID.
    #[serde(default, skip_serializing_if = "RemoteMode::is_standard")]
    pub remote_mode: RemoteMode,
    pub name: String,
    pub enabled: bool,
    pub profile: String,
    /// Ordered profiles available to profile.next/previous. Empty is the
    /// legacy representation and keeps all shared profiles selectable.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profile_order: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dial: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bindings: BTreeMap<String, String>,
    /// Overrides scoped to one shared profile. Legacy `bindings` remain the
    /// all-profile device scope.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub profile_overrides: BTreeMap<String, DeviceProfileOverride>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub repeat: BTreeMap<String, crate::config::RepeatPolicy>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cycles: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub macros: BTreeMap<String, crate::config::MacroDefinition>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cycle_repeat: BTreeMap<String, crate::config::CycleRepeatPolicy>,
    /// Device-level opt-out from a profile cycle, distinct from inheriting it.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub disabled_cycles: BTreeSet<String>,
    pub reversal_ms: Option<u32>,
}

#[derive(Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceProfileOverride {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bindings: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub repeat: BTreeMap<String, crate::config::RepeatPolicy>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cycles: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub macros: BTreeMap<String, crate::config::MacroDefinition>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub disabled_cycles: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cycle_repeat: BTreeMap<String, crate::config::CycleRepeatPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dial: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reversal_ms: Option<u32>,
}

fn prune_empty_profile_override(device: &mut SavedDevice, profile: &str) {
    if device
        .profile_overrides
        .get(profile)
        .is_some_and(|override_| *override_ == DeviceProfileOverride::default())
    {
        device.profile_overrides.remove(profile);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RemoteMode {
    #[default]
    StandardHid,
    Vendor,
}

impl RemoteMode {
    fn is_standard(&self) -> bool {
        *self == Self::StandardHid
    }
}

/// Human-readable controls exposed by the selected shortcut-remote driver.
/// This describes configured driver capability; runtime availability still
/// depends on the device being connected and verified.
pub fn remote_controls(mode: RemoteMode) -> &'static str {
    match mode {
        RemoteMode::StandardHid => "K1–K10 and dial turns",
        RemoteMode::Vendor => "K1–K11 (DIAL_PRESS) and dial turns",
    }
}

pub const LOCATION_WARNING: &str = "Location enrollment manages a verified model at this physical connection. Moving USB ports may break the association. An identical replacement at this port may be indistinguishable and will be managed.";

fn binding_control_supported(driver: &str, control: &str) -> bool {
    match driver {
        RemoteDriver::ID | RemoteDriver::BLUETOOTH_ID => {
            crate::config::button(control) || matches!(control, "DIAL_PRESS" | "+" | "-")
        }
        Keyboard::ID => crate::config::keyboard_key(control),
        Mouse::ID => crate::config::mouse_control(control),
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum IdentityPolicy {
    #[default]
    Serial,
    Location,
    Bluetooth,
}

/// Encode the full evidence to avoid whitespace, shell metacharacters and collisions.
pub fn id(device: &Device) -> Option<String> {
    let candidate = device.identity.candidate()?;
    let (kind, value) = match candidate.evidence {
        Evidence::BluetoothObservation(s) => ("b", s),
        Evidence::Serial(s) => ("s", s),
        Evidence::Location(s) => ("p", s),
    };
    let encoded: String = value.bytes().map(|b| format!("{b:02x}")).collect();
    Some(format!(
        "{:04x}-{:04x}-{:04x}-{kind}{encoded}{}",
        candidate.bus,
        candidate.vendor,
        candidate.product,
        device.function.map_or("", Function::suffix)
    ))
}

pub fn validate(cfg: &Config) -> Result<()> {
    let mut ids = BTreeSet::new();
    for d in cfg.devices.iter().flatten() {
        let marker = match d.identity_policy {
            IdentityPolicy::Serial => "-s",
            IdentityPolicy::Location => "-p",
            IdentityPolicy::Bluetooth => "-b",
        };
        let Some((model, hex)) = d.id.split_once(marker) else {
            return Err("device ID and identity_policy disagree".into());
        };
        let hex = if model == receiver::MODEL {
            let role = match d.driver.as_str() {
                Keyboard::ID => Function::Keyboard,
                Mouse::ID => Function::Mouse,
                _ => return Err("unknown receiver function".into()),
            };
            hex.strip_suffix(role.suffix())
                .ok_or("receiver ID requires matching function")?
        } else {
            hex
        };
        let valid_model = (d.identity_policy == IdentityPolicy::Bluetooth)
            == (d.driver == RemoteDriver::BLUETOOTH_ID)
            && match d.driver.as_str() {
                RemoteDriver::ID => model == RemoteDriver::MODEL,
                RemoteDriver::BLUETOOTH_ID => model == RemoteDriver::BLUETOOTH_MODEL,
                Keyboard::ID | Mouse::ID => {
                    model != RemoteDriver::MODEL
                        && model.starts_with("0003-")
                        && model.len() == 14
                        && model.split('-').all(|v| {
                            v.len() == 4
                                && v.bytes()
                                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                        })
                }
                _ => false,
            };
        if !valid_model
            || hex.len() > 1024
            || !hex.len().is_multiple_of(2)
            || !hex
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            || !ids.insert(&d.id)
            || d.name.trim().is_empty()
            || d.name.chars().any(char::is_control)
        {
            return Err("invalid or duplicate device, name or driver".into());
        }
        if d.remote_mode == RemoteMode::Vendor
            && d.driver != RemoteDriver::ID
            && d.driver != RemoteDriver::BLUETOOTH_ID
        {
            return Err("vendor mode is only supported by the USB or Bluetooth ACK05".into());
        }
        let bytes = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let evidence = std::str::from_utf8(&bytes)?;
        if !match d.identity_policy {
            IdentityPolicy::Serial => reliable_serial(evidence),
            IdentityPolicy::Bluetooth => crate::hardware::bluetooth::valid_address(evidence),
            IdentityPolicy::Location => usable_location(evidence),
        } {
            return Err("invalid device identity evidence".into());
        }
        if !cfg.profiles.iter().any(|p| p.name == d.profile) {
            return Err("missing device profile".into());
        }
        if !d.profile_order.is_empty() {
            let mut selected = BTreeSet::new();
            if d.profile_order.iter().any(|name| {
                !cfg.profiles.iter().any(|profile| &profile.name == name) || !selected.insert(name)
            }) || !selected.contains(&d.profile)
            {
                return Err("device profile order must contain unique existing profiles and the active profile".into());
            }
        }
        for (profile_name, override_) in &d.profile_overrides {
            let profile = cfg
                .profiles
                .iter()
                .find(|profile| &profile.name == profile_name)
                .ok_or_else(|| {
                    format!("device override references missing profile {profile_name}")
                })?;
            for (control, value) in &override_.bindings {
                if !binding_control_supported(&d.driver, control) {
                    return Err(
                        format!("control {control} is not supported by {}", d.driver).into(),
                    );
                }
                crate::engine::action(value)?;
            }
            for (control, actions) in &override_.cycles {
                if !binding_control_supported(&d.driver, control)
                    || !crate::config::cycleable_control(control)
                    || override_.bindings.contains_key(control)
                    || override_.macros.contains_key(control)
                    || override_.repeat.contains_key(control)
                {
                    return Err(format!("invalid profile cycle control {control}").into());
                }
                crate::config::validate_cycle(actions)?;
            }
            for (control, macro_) in &override_.macros {
                if !binding_control_supported(&d.driver, control)
                    || override_.bindings.contains_key(control)
                    || override_.cycles.contains_key(control)
                    || override_.disabled_cycles.contains(control)
                    || override_.cycle_repeat.contains_key(control)
                    || override_
                        .repeat
                        .get(control)
                        .is_some_and(|policy| policy.repeat_enabled)
                {
                    return Err(format!("invalid profile macro control {control}").into());
                }
                crate::config::validate_macro(control, macro_)?;
            }
            for control in &override_.disabled_cycles {
                if !binding_control_supported(&d.driver, control)
                    || !crate::config::cycleable_control(control)
                    || override_.cycles.contains_key(control)
                {
                    return Err(format!("invalid disabled profile cycle {control}").into());
                }
            }
            if override_
                .group
                .as_ref()
                .is_some_and(|group| !profile.groups.iter().any(|item| &item.name == group))
                || override_
                    .dial
                    .as_ref()
                    .is_some_and(|dial| !profile.modes.iter().any(|item| &item.name == dial))
            {
                return Err(
                    "profile-specific group or dial override is not defined by its profile".into(),
                );
            }
            for (control, policy) in &override_.repeat {
                if !binding_control_supported(&d.driver, control) {
                    return Err(format!(
                        "repeat control {control} is not supported by {}",
                        d.driver
                    )
                    .into());
                }
                if policy.repeat_enabled {
                    let group = profile
                        .groups
                        .iter()
                        .find(|group| {
                            override_
                                .group
                                .as_ref()
                                .map_or(group.name == profile.group, |name| &group.name == name)
                        })
                        .ok_or("profile repeat override has no effective group")?;
                    let action = override_
                        .bindings
                        .get(control)
                        .or_else(|| d.bindings.get(control))
                        .or_else(|| group.buttons.get(control));
                    crate::config::validate_repeat(control, *policy, action.map(String::as_str))?;
                    if override_.cycles.contains_key(control)
                        || override_.macros.contains_key(control)
                        || d.cycles.contains_key(control)
                        || group.cycles.contains_key(control)
                    {
                        return Err(format!(
                            "{control} cannot combine hold-to-repeat with a cycle"
                        )
                        .into());
                    }
                } else {
                    crate::config::validate_repeat(control, *policy, None)?;
                }
            }
            for (control, policy) in &override_.cycle_repeat {
                let group = profile
                    .groups
                    .iter()
                    .find(|group| {
                        override_
                            .group
                            .as_ref()
                            .map_or(group.name == profile.group, |name| &group.name == name)
                    })
                    .ok_or("profile cycle-repeat override has no effective group")?;
                let actions = override_
                    .cycles
                    .get(control)
                    .or_else(|| {
                        if override_.disabled_cycles.contains(control)
                            || d.disabled_cycles.contains(control)
                        {
                            None
                        } else {
                            d.cycles.get(control)
                        }
                    })
                    .or_else(|| {
                        if override_.disabled_cycles.contains(control)
                            || d.disabled_cycles.contains(control)
                        {
                            None
                        } else {
                            group.cycles.get(control)
                        }
                    })
                    .ok_or_else(|| {
                        format!("cycle repeat policy for {control} has no effective cycle")
                    })?;
                crate::config::validate_cycle_repeat(control, *policy, actions)?;
            }
        }
        let profile = cfg.profiles.iter().find(|p| p.name == d.profile).unwrap();
        if d.group
            .as_ref()
            .is_some_and(|group| !profile.groups.iter().any(|g| &g.name == group))
            || d.dial
                .as_ref()
                .is_some_and(|dial| !profile.modes.iter().any(|m| &m.name == dial))
        {
            return Err("device group or dial override is not defined by its profile".into());
        }
        for (control, value) in &d.bindings {
            if !binding_control_supported(&d.driver, control) {
                return Err(format!("control {control} is not supported by {}", d.driver).into());
            }
            crate::engine::action(value)?;
        }
        for (control, actions) in &d.cycles {
            if !binding_control_supported(&d.driver, control)
                || !crate::config::cycleable_control(control)
                || d.macros.contains_key(control)
            {
                return Err(
                    format!("cycle control {control} is not supported by {}", d.driver).into(),
                );
            }
            if d.bindings.contains_key(control) || d.repeat.contains_key(control) {
                return Err(format!("{control} cannot combine a device binding/repeat override with a cycle override").into());
            }
            crate::config::validate_cycle(actions)?;
            if profile
                .groups
                .iter()
                .any(|group| group.repeat.contains_key(control))
            {
                return Err(format!(
                    "{control} cannot combine an inherited repeat policy with a device cycle"
                )
                .into());
            }
        }
        for (control, macro_) in &d.macros {
            if !binding_control_supported(&d.driver, control)
                || d.bindings.contains_key(control)
                || d.cycles.contains_key(control)
                || d.disabled_cycles.contains(control)
                || d.cycle_repeat.contains_key(control)
                || d.repeat
                    .get(control)
                    .is_some_and(|policy| policy.repeat_enabled)
            {
                return Err(format!("invalid device macro control {control}").into());
            }
            crate::config::validate_macro(control, macro_)?;
        }
        for control in &d.disabled_cycles {
            if !binding_control_supported(&d.driver, control)
                || !crate::config::cycleable_control(control)
                || d.cycles.contains_key(control)
            {
                return Err(format!("invalid disabled cycle control {control}").into());
            }
        }
        for (control, policy) in &d.cycle_repeat {
            if !binding_control_supported(&d.driver, control)
                || !crate::config::cycleable_control(control)
                || d.bindings.contains_key(control)
                || d.macros.contains_key(control)
            {
                return Err(format!(
                    "cycle repeat is not supported for {control} on {}",
                    d.driver
                )
                .into());
            }
            let mut matching_cycle = d.cycles.get(control).cloned();
            if matching_cycle.is_none() && !d.disabled_cycles.contains(control) {
                matching_cycle = cfg
                    .profiles
                    .iter()
                    .find(|p| p.name == d.profile)
                    .and_then(|p| {
                        p.groups
                            .iter()
                            .find(|g| {
                                d.group
                                    .as_ref()
                                    .map_or(g.name == p.group, |name| &g.name == name)
                            })
                            .and_then(|g| g.cycles.get(control).cloned())
                    });
            }
            let actions = matching_cycle.ok_or_else(|| {
                format!("cycle repeat policy for {control} has no effective cycle")
            })?;
            crate::config::validate_cycle_repeat(control, *policy, &actions)?;
        }
        for (control, policy) in &d.repeat {
            if !binding_control_supported(&d.driver, control) {
                return Err(
                    format!("repeat control {control} is not supported by {}", d.driver).into(),
                );
            }
            if policy.repeat_enabled {
                if d.cycles.contains_key(control)
                    || profile
                        .groups
                        .iter()
                        .any(|group| group.cycles.contains_key(control))
                {
                    return Err(
                        format!("{control} cannot combine hold-to-repeat with a cycle").into(),
                    );
                }
                let mut found = false;
                for group in &profile.groups {
                    if let Some(binding) = d
                        .bindings
                        .get(control)
                        .or_else(|| group.buttons.get(control))
                    {
                        found = true;
                        crate::config::validate_repeat(control, *policy, Some(binding))?;
                    }
                }
                if !found {
                    return Err(
                        format!("repeat policy for {control} has no profile binding").into(),
                    );
                }
            } else {
                crate::config::validate_repeat(control, *policy, None)?;
            }
        }
        if d.dial.is_some()
            && d.driver != RemoteDriver::ID
            && d.driver != RemoteDriver::BLUETOOTH_ID
        {
            return Err("dial mode override requires a remote driver".into());
        }
        if d.reversal_ms.is_some()
            && d.driver != Mouse::ID
            && d.driver != RemoteDriver::ID
            && d.driver != RemoteDriver::BLUETOOTH_ID
        {
            return Err("reversal_ms requires a mouse or remote driver".into());
        }
        if d.driver != Mouse::ID
            && d.reversal_ms == Some(0)
            && cfg.profiles.iter().any(|p| p.dial_confirmations > 0)
        {
            return Err("zero reversal window conflicts with confirmations".into());
        }
    }
    for device in cfg.devices.iter().flatten() {
        device.configuration(cfg).validate()?;
    }
    if cfg.streaming.values().filter(|s| s.default_device).count() > 1 {
        return Err("select only one default streaming device".into());
    }
    for (id, settings) in &cfg.streaming {
        if !cfg.external_keyboard.contains(id) {
            return Err("streaming requires enabled external keyboard access".into());
        }
        settings.pace.validate()?;
    }
    if !cfg.external_keyboard.iter().all(|id| ids.contains(id)) {
        return Err("external keyboard requires a saved device identity".into());
    }
    Ok(())
}

impl SavedDevice {
    pub fn configuration(&self, cfg: &Config) -> Config {
        let mut effective = cfg.clone();
        effective.devices = None;
        effective.external_keyboard.clear();
        effective.streaming.clear();
        effective.active_profile = self.profile.clone();
        effective.device_profile_order = Some(if self.profile_order.is_empty() {
            cfg.profiles
                .iter()
                .map(|profile| profile.name.clone())
                .collect()
        } else {
            self.profile_order.clone()
        });
        for profile in &mut effective.profiles {
            if let Some(group) = &self.group
                && profile
                    .groups
                    .iter()
                    .any(|candidate| &candidate.name == group)
            {
                profile.group = group.clone();
            }
            if let Some(dial) = &self.dial
                && profile
                    .modes
                    .iter()
                    .any(|candidate| &candidate.name == dial)
            {
                profile.mode = dial.clone();
            }
        }
        // Device overrides belong to the device, not just its saved starting
        // profile. Profile.next/previous switch the Engine's active profile at
        // runtime, so apply these overrides to every profile definition before
        // handing the effective config to the Engine.
        for profile in &mut effective.profiles {
            for binding in &self.bindings {
                for group in &mut profile.groups {
                    group.cycles.remove(binding.0);
                    group.cycle_repeat.remove(binding.0);
                    group.macros.remove(binding.0);
                    if !matches!(binding.0.as_str(), "+" | "-") {
                        group.buttons.insert(binding.0.clone(), binding.1.clone());
                    }
                }
                if binding.0 == "DIAL_PRESS" {
                    profile.center = binding.1.clone();
                } else if binding.0 == "+" {
                    for mode in &mut profile.modes {
                        mode.clockwise = binding.1.clone();
                    }
                } else if binding.0 == "-" {
                    for mode in &mut profile.modes {
                        mode.counterclockwise = binding.1.clone();
                    }
                }
            }
            for control in &self.disabled_cycles {
                for group in &mut profile.groups {
                    group.cycles.remove(control);
                    group.cycle_repeat.remove(control);
                }
            }
            for cycle in &self.cycles {
                for group in &mut profile.groups {
                    group.buttons.remove(cycle.0);
                    group.macros.remove(cycle.0);
                    group.cycles.insert(cycle.0.clone(), cycle.1.clone());
                }
            }
            for macro_ in &self.macros {
                for group in &mut profile.groups {
                    group.buttons.remove(macro_.0);
                    group.cycles.remove(macro_.0);
                    group.cycle_repeat.remove(macro_.0);
                    group.repeat.remove(macro_.0);
                    group.macros.insert(macro_.0.clone(), macro_.1.clone());
                }
            }
            for repeat in &self.cycle_repeat {
                for group in &mut profile.groups {
                    if group.cycles.contains_key(repeat.0) {
                        group.cycle_repeat.insert(repeat.0.clone(), *repeat.1);
                    }
                }
            }
            for repeat in &self.repeat {
                for group in &mut profile.groups {
                    if self
                        .bindings
                        .get(repeat.0)
                        .is_some_and(|value| value != "disabled")
                        || group
                            .buttons
                            .get(repeat.0)
                            .is_some_and(|value| value != "disabled")
                        || group.repeat.contains_key(repeat.0)
                    {
                        group.repeat.insert(repeat.0.clone(), *repeat.1);
                    }
                }
            }
        }
        for (profile_name, override_) in &self.profile_overrides {
            let Some(profile) = effective
                .profiles
                .iter_mut()
                .find(|p| &p.name == profile_name)
            else {
                continue;
            };
            if let Some(group) = &override_.group {
                profile.group = group.clone();
            }
            if let Some(dial) = &override_.dial {
                profile.mode = dial.clone();
            }
            for binding in &override_.bindings {
                for group in &mut profile.groups {
                    group.cycles.remove(binding.0);
                    group.cycle_repeat.remove(binding.0);
                    group.macros.remove(binding.0);
                    if !matches!(binding.0.as_str(), "+" | "-") {
                        group.buttons.insert(binding.0.clone(), binding.1.clone());
                    }
                }
                match binding.0.as_str() {
                    "DIAL_PRESS" => profile.center = binding.1.clone(),
                    "+" => profile
                        .modes
                        .iter_mut()
                        .for_each(|mode| mode.clockwise = binding.1.clone()),
                    "-" => profile
                        .modes
                        .iter_mut()
                        .for_each(|mode| mode.counterclockwise = binding.1.clone()),
                    _ => {}
                }
            }
            for control in &override_.disabled_cycles {
                for group in &mut profile.groups {
                    group.cycles.remove(control);
                    group.cycle_repeat.remove(control);
                }
            }
            for cycle in &override_.cycles {
                for group in &mut profile.groups {
                    group.buttons.remove(cycle.0);
                    group.macros.remove(cycle.0);
                    group.cycles.insert(cycle.0.clone(), cycle.1.clone());
                }
            }
            for macro_ in &override_.macros {
                for group in &mut profile.groups {
                    group.buttons.remove(macro_.0);
                    group.cycles.remove(macro_.0);
                    group.cycle_repeat.remove(macro_.0);
                    group.repeat.remove(macro_.0);
                    group.macros.insert(macro_.0.clone(), macro_.1.clone());
                }
            }
            for repeat in &override_.cycle_repeat {
                for group in &mut profile.groups {
                    if group.cycles.contains_key(repeat.0) {
                        group.cycle_repeat.insert(repeat.0.clone(), *repeat.1);
                    }
                }
            }
            for repeat in &override_.repeat {
                for group in &mut profile.groups {
                    if override_.bindings.contains_key(repeat.0)
                        || self.bindings.contains_key(repeat.0)
                        || group.buttons.contains_key(repeat.0)
                        || group.repeat.contains_key(repeat.0)
                    {
                        group.repeat.insert(repeat.0.clone(), *repeat.1);
                    }
                }
            }
            if let Some(ms) = override_.reversal_ms
                && self.reversal_ms.is_none()
            {
                effective
                    .device_profile_reversal_ms
                    .insert(profile_name.clone(), ms);
                if self.driver == RemoteDriver::ID || self.driver == RemoteDriver::BLUETOOTH_ID {
                    profile.dial_reversal_ms = ms;
                    profile.dial_reversal_is_default = false;
                }
            }
        }
        if let Some(ms) = self.reversal_ms {
            if self.driver == Mouse::ID {
                effective.wheel_reversal_ms = ms;
                effective.device_profile_reversal_ms.clear();
                return effective;
            }
            for p in &mut effective.profiles {
                p.dial_reversal_ms = ms;
            }
        }
        if self.driver == Mouse::ID
            && let Some(ms) = effective.device_profile_reversal_ms.get(&self.profile)
        {
            effective.wheel_reversal_ms = *ms;
            effective.wheel_reversal_is_default = false;
        }
        effective
    }
}

pub fn resolve<'a>(snapshot: &'a Inventory, key: &str) -> Result<&'a Device> {
    let device = lookup(snapshot, key)?;
    driver(device)?;
    Ok(device)
}

fn lookup<'a>(snapshot: &'a Inventory, key: &str) -> Result<&'a Device> {
    if key.starts_with("unknown-") {
        return Err("insufficient identity information, cannot enable".into());
    }
    let mut matches = snapshot
        .devices
        .iter()
        .filter(|d| id(d).as_deref() == Some(key));
    let device = matches.next().ok_or("disconnected or unknown device")?;
    if matches.next().is_some() || device.identification == Identification::Ambiguous {
        return Err("ambiguous identity".into());
    }
    Ok(device)
}

pub fn name(device: &Device) -> String {
    device
        .interfaces
        .iter()
        .filter_map(|i| i.name.as_ref())
        .min()
        .map(|s| s.chars().filter(|c| !c.is_control()).collect::<String>())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Unknown".into())
}

/// Edit a candidate. The caller must commit it before changing live sessions.
pub fn edit(cfg: &Config, snapshot: &Inventory, op: &str, key: &str) -> Result<Config> {
    edit_with_policy(cfg, snapshot, op, key, IdentityPolicy::Serial)
}

fn edit_with_policy(
    cfg: &Config,
    snapshot: &Inventory,
    op: &str,
    key: &str,
    identity_policy: IdentityPolicy,
) -> Result<Config> {
    let mut next = cfg.clone();
    let entries = next.devices.get_or_insert_default();
    let existing = entries.iter().position(|d| d.id == key);
    match op {
        "enable" => {
            let device = resolve(snapshot, key)?;
            let identity_policy = if device.identity.bus == Some(5) {
                if identity_policy == IdentityPolicy::Location {
                    return Err("Bluetooth requires plain enable, no port matching".into());
                }
                IdentityPolicy::Bluetooth
            } else {
                identity_policy
            };
            match (&device.identification, identity_policy) {
                (Identification::Candidate(candidate), IdentityPolicy::Serial)
                    if matches!(candidate.evidence, Evidence::Location(_)) =>
                {
                    return Err(format!(
                        "{LOCATION_WARNING} To accept, repeat with --allow-location-identity"
                    )
                    .into());
                }
                (Identification::Candidate(candidate), IdentityPolicy::Location)
                    if matches!(candidate.evidence, Evidence::Serial(_)) =>
                {
                    return Err("serial-based ID requires plain enable".into());
                }
                _ => {}
            }
            if let Some(i) = existing {
                if entries[i].driver != driver(device)? {
                    return Err("saved driver mismatch".into());
                }
                entries[i].enabled = true;
            } else {
                entries.push(SavedDevice {
                    id: key.into(),
                    identity_policy,
                    driver: driver(device)?.into(),
                    remote_mode: RemoteMode::StandardHid,
                    name: name(device),
                    enabled: true,
                    profile: cfg.active_profile.clone(),
                    profile_order: vec![cfg.active_profile.clone()],
                    profile_overrides: Default::default(),
                    group: None,
                    dial: None,
                    bindings: Default::default(),
                    repeat: Default::default(),
                    cycles: Default::default(),
                    macros: Default::default(),
                    disabled_cycles: Default::default(),
                    cycle_repeat: Default::default(),
                    reversal_ms: None,
                });
            }
        }
        "disable" => entries[existing.ok_or("device is not saved")?].enabled = false,
        "forget" => {
            next.external_keyboard.remove(key);
            next.streaming.remove(key);
            entries.remove(existing.ok_or("device is not saved")?);
        }
        _ => return Err("expected enable, disable or forget".into()),
    }
    next.validate()?;
    Ok(next)
}

pub fn target_edit(cfg: &Config, id: &str, kind: &str, value: &str) -> Result<Config> {
    let mut next = cfg.clone();
    let entry = next
        .devices
        .as_mut()
        .and_then(|v| v.iter_mut().find(|d| d.id == id))
        .ok_or("device is not saved")?;
    if kind == "dial"
        && entry.driver != RemoteDriver::ID
        && entry.driver != RemoteDriver::BLUETOOTH_ID
    {
        return Err("dial mode is only supported by remote devices".into());
    }
    match kind {
        "profile" => {
            if !next.profiles.iter().any(|p| p.name == value) {
                return Err("unknown profile".into());
            }
            if !entry.profile_order.is_empty()
                && !entry.profile_order.iter().any(|name| name == value)
            {
                return Err("profile is not assigned to this device; add it with `devices profiles ID add NAME` first".into());
            }
            entry.profile = value.into();
        }
        "reversal-ms" => {
            entry.reversal_ms = if value == "inherit" {
                None
            } else {
                let v = value.parse::<u32>()?;
                if v > 60_000 {
                    return Err("reversal window must be 0..60000 ms".into());
                }
                Some(v)
            };
        }
        "group" | "dial" => {
            if value == "inherit" {
                if kind == "group" {
                    entry.group = None;
                } else {
                    entry.dial = None;
                }
                next.validate()?;
                return Ok(next);
            }
            let profile = next
                .profiles
                .iter_mut()
                .find(|p| p.name == entry.profile)
                .ok_or("missing device profile")?;
            let names = if kind == "group" {
                profile
                    .groups
                    .iter()
                    .map(|x| x.name.as_str())
                    .collect::<Vec<_>>()
            } else {
                profile
                    .modes
                    .iter()
                    .map(|x| x.name.as_str())
                    .collect::<Vec<_>>()
            };
            if !names.contains(&value) {
                return Err(format!("unknown {kind} {value}").into());
            }
            if kind == "group" {
                entry.group = Some(value.into());
            } else {
                entry.dial = Some(value.into());
            }
        }
        _ => return Err("expected profile, group, dial or reversal-ms".into()),
    }
    next.validate()?;
    Ok(next)
}

pub fn target_profiles_edit(
    cfg: &Config,
    id: &str,
    operation: &[&str],
) -> Result<(Config, String)> {
    let mut next = cfg.clone();
    let entry = next
        .devices
        .as_mut()
        .and_then(|devices| devices.iter_mut().find(|device| device.id == id))
        .ok_or("device is not saved")?;
    if entry.profile_order.is_empty() {
        entry.profile_order = cfg
            .profiles
            .iter()
            .map(|profile| profile.name.clone())
            .collect();
    }
    let message = match operation {
        ["list"] => {
            return Ok((
                cfg.clone(),
                entry
                    .profile_order
                    .iter()
                    .map(|name| {
                        format!(
                            "{}{}",
                            if name == &entry.profile { "* " } else { "  " },
                            name
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
            ));
        }
        ["add", name] => {
            if !next.profiles.iter().any(|profile| profile.name == *name) {
                return Err("unknown profile".into());
            }
            if entry.profile_order.iter().any(|existing| existing == name) {
                return Err("profile is already assigned to this device".into());
            }
            entry.profile_order.push((*name).into());
            format!("added profile {name} to device")
        }
        ["remove", name] => {
            if entry.profile_order.len() <= 1 {
                return Err("a device must keep at least one selectable profile".into());
            }
            if *name == entry.profile {
                return Err("select another profile before removing the active one".into());
            }
            let index = entry
                .profile_order
                .iter()
                .position(|existing| existing == name)
                .ok_or("profile is not assigned to this device")?;
            entry.profile_order.remove(index);
            format!("removed profile {name} from device; shared profile was preserved")
        }
        ["move", from, to] => {
            let from: usize = from.parse()?;
            let to: usize = to.parse()?;
            let from = from.checked_sub(1).ok_or("profile indexes start at 1")?;
            let to = to.checked_sub(1).ok_or("profile indexes start at 1")?;
            if from >= entry.profile_order.len() || to >= entry.profile_order.len() {
                return Err("profile index is out of range".into());
            }
            let profile = entry.profile_order.remove(from);
            entry.profile_order.insert(to, profile);
            "reordered device profiles".into()
        }
        ["inherit"] => {
            entry.profile_order.clear();
            "restored legacy all-profile selection".into()
        }
        _ => {
            return Err(
                "expected list, add PROFILE, remove PROFILE, move FROM TO, or inherit".into(),
            );
        }
    };
    next.validate()?;
    Ok((next, message))
}

pub fn target_profile_binding_edit(
    cfg: &Config,
    id: &str,
    profile: &str,
    control: &str,
    value: Option<&str>,
) -> Result<Config> {
    target_profile_binding_repeat_edit(cfg, id, profile, control, value, None)
}

fn parse_macro_definition(
    control: &str,
    default_interval_ms: &str,
    steps: &[&str],
) -> Result<crate::config::MacroDefinition> {
    use crate::config::MacroStep;
    let definition = crate::config::MacroDefinition {
        default_interval_ms: default_interval_ms.parse()?,
        steps: steps
            .iter()
            .map(|step| {
                if let Some(action) = step.strip_prefix("action:") {
                    Ok(MacroStep::Action {
                        action: action.into(),
                    })
                } else if let Some(text) = step.strip_prefix("text:") {
                    Ok(MacroStep::Text {
                        text: decode_macro_text(text)?,
                    })
                } else if let Some(delay) = step.strip_prefix("delay:") {
                    Ok(MacroStep::Delay {
                        delay_ms: delay.parse()?,
                    })
                } else {
                    Err(format!("macro step {step:?} must use action:, text:, or delay:").into())
                }
            })
            .collect::<Result<Vec<_>>>()?,
    };
    crate::config::validate_macro(control, &definition)?;
    Ok(definition)
}

fn decode_macro_text(value: &str) -> Result<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let pair = bytes
                .get(index + 1..index + 3)
                .ok_or("incomplete percent escape in macro text")?;
            let hex = std::str::from_utf8(pair)?;
            decoded.push(
                u8::from_str_radix(hex, 16).map_err(|_| "invalid percent escape in macro text")?,
            );
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    Ok(String::from_utf8(decoded)?)
}

pub fn macro_cli_step(step: &crate::config::MacroStep) -> String {
    use crate::config::MacroStep;
    match step {
        MacroStep::Action { action } => format!("action:{action}"),
        MacroStep::Delay { delay_ms } => format!("delay:{delay_ms}"),
        MacroStep::Text { text } => {
            let mut encoded = String::from("text:");
            for byte in text.bytes() {
                if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.') {
                    encoded.push(char::from(byte));
                } else {
                    encoded.push_str(&format!("%{byte:02X}"));
                }
            }
            encoded
        }
    }
}

pub fn macro_description(definition: &crate::config::MacroDefinition) -> String {
    use crate::config::MacroStep;
    let steps = definition
        .steps
        .iter()
        .map(|step| match step {
            MacroStep::Action { action } => format!("Action: {action}"),
            MacroStep::Text { text } => format!("Text: {text:?}"),
            MacroStep::Delay { delay_ms } => format!("Delay: {delay_ms} ms"),
        })
        .collect::<Vec<_>>();
    format!(
        "{} steps; default interval {} ms\n{}",
        steps.len(),
        definition.default_interval_ms,
        steps
            .iter()
            .enumerate()
            .map(|(index, step)| format!("  {}. {step}", index + 1))
            .collect::<Vec<_>>()
            .join("\n")
    )
}

/// Edit a macro at exactly one of the existing three binding scopes.
/// `replace INTERVAL STEP...`, `list`, and `inherit` are supported.
pub fn target_macro_edit(
    cfg: &Config,
    scope: &str,
    id: &str,
    profile: &str,
    group: &str,
    control: &str,
    operation: &[&str],
) -> Result<(Config, String)> {
    if !matches!(scope, "device" | "profile" | "shared") {
        return Err("macro scope must be device, profile, or shared".into());
    }
    let mut next = cfg.clone();
    let saved = if scope == "shared" {
        None
    } else {
        Some(
            next.devices
                .as_ref()
                .and_then(|devices| devices.iter().find(|device| device.id == id))
                .ok_or("device is not saved")?,
        )
    };
    if let Some(saved) = saved {
        if !binding_control_supported(&saved.driver, control) {
            return Err(format!("control {control} is not supported by {}", saved.driver).into());
        }
        if control == "DIAL_PRESS"
            && matches!(
                saved.driver.as_str(),
                RemoteDriver::ID | RemoteDriver::BLUETOOTH_ID
            )
            && saved.remote_mode != RemoteMode::Vendor
        {
            return Err("DIAL_PRESS requires explicit ACK05 Vendor Mode".into());
        }
    }
    if scope != "device"
        && !cfg
            .profiles
            .iter()
            .any(|candidate| candidate.name == profile)
    {
        return Err("unknown profile".into());
    }
    if scope == "shared"
        && !cfg
            .profiles
            .iter()
            .find(|candidate| candidate.name == profile)
            .is_some_and(|candidate| candidate.groups.iter().any(|item| item.name == group))
    {
        return Err("unknown shared profile/group".into());
    }
    if scope == "profile"
        && let Some(saved) = saved
        && !saved.profile_order.is_empty()
        && !saved.profile_order.iter().any(|name| name == profile)
    {
        return Err("profile is not assigned to this device".into());
    }
    let current = match scope {
        "device" => saved.and_then(|saved| saved.macros.get(control)),
        "profile" => saved
            .and_then(|saved| saved.profile_overrides.get(profile))
            .and_then(|o| o.macros.get(control)),
        _ => cfg
            .profiles
            .iter()
            .find(|p| p.name == profile)
            .and_then(|p| p.groups.iter().find(|g| g.name == group))
            .and_then(|g| g.macros.get(control)),
    };
    if operation == ["list"] {
        return Ok((
            cfg.clone(),
            current.map_or_else(
                || format!("{control}: no macro at {scope} scope"),
                |definition| {
                    format!(
                        "{control} macro at {scope} scope:\n{}",
                        macro_description(definition)
                    )
                },
            ),
        ));
    }
    let definition = if let ["replace", interval, steps @ ..] = operation {
        Some(parse_macro_definition(control, interval, steps)?)
    } else if operation == ["inherit"] || operation == ["clear"] || operation == ["remove"] {
        None
    } else {
        return Err(
            "expected list, replace INTERVAL action:ACTION|text:TEXT|delay:MS..., or inherit"
                .into(),
        );
    };
    match scope {
        "device" => {
            let entry = next
                .devices
                .as_mut()
                .unwrap()
                .iter_mut()
                .find(|d| d.id == id)
                .unwrap();
            if let Some(definition) = definition {
                entry.bindings.remove(control);
                entry.cycles.remove(control);
                entry.disabled_cycles.remove(control);
                entry.repeat.remove(control);
                entry.cycle_repeat.remove(control);
                entry.macros.insert(control.into(), definition);
            } else {
                entry.macros.remove(control);
            }
        }
        "profile" => {
            let entry = next
                .devices
                .as_mut()
                .unwrap()
                .iter_mut()
                .find(|d| d.id == id)
                .unwrap();
            let overrides = entry.profile_overrides.entry(profile.into()).or_default();
            if let Some(definition) = definition {
                overrides.bindings.remove(control);
                overrides.cycles.remove(control);
                overrides.disabled_cycles.remove(control);
                overrides.repeat.remove(control);
                overrides.cycle_repeat.remove(control);
                overrides.macros.insert(control.into(), definition);
            } else {
                overrides.macros.remove(control);
            }
            prune_empty_profile_override(entry, profile);
        }
        _ => {
            let definition_group = next
                .profiles
                .iter_mut()
                .find(|p| p.name == profile)
                .and_then(|p| p.groups.iter_mut().find(|g| g.name == group))
                .ok_or("unknown shared profile/group")?;
            if let Some(definition) = definition {
                definition_group.buttons.remove(control);
                definition_group.cycles.remove(control);
                definition_group.cycle_repeat.remove(control);
                definition_group.repeat.remove(control);
                definition_group.macros.insert(control.into(), definition);
            } else {
                definition_group.macros.remove(control);
            }
        }
    }
    next.validate()?;
    if scope != "shared" {
        next.devices
            .as_ref()
            .unwrap()
            .iter()
            .find(|d| d.id == id)
            .unwrap()
            .configuration(&next)
            .validate()?;
    }
    Ok((
        next,
        format!(
            "{} macro for {control} at {scope} scope",
            if operation == ["inherit"] || operation == ["clear"] || operation == ["remove"] {
                "removed"
            } else {
                "saved"
            }
        ),
    ))
}

pub fn target_profile_binding_repeat_edit(
    cfg: &Config,
    id: &str,
    profile: &str,
    control: &str,
    value: Option<&str>,
    repeat: Option<Option<crate::config::RepeatPolicy>>,
) -> Result<Config> {
    let mut next = cfg.clone();
    let entry = next
        .devices
        .as_mut()
        .and_then(|devices| devices.iter_mut().find(|device| device.id == id))
        .ok_or("device is not saved")?;
    next.profiles
        .iter()
        .find(|candidate| candidate.name == profile)
        .ok_or("unknown profile")?;
    if !entry.profile_order.is_empty() && !entry.profile_order.iter().any(|name| name == profile) {
        return Err("profile is not assigned to this device".into());
    }
    if !binding_control_supported(&entry.driver, control) {
        return Err(format!("control {control} is not supported by {}", entry.driver).into());
    }
    let overrides = entry.profile_overrides.entry(profile.into()).or_default();
    if let Some(value) = value.filter(|value| *value != "inherit") {
        crate::engine::action(value)?;
        overrides.cycles.remove(control);
        overrides.cycle_repeat.remove(control);
        overrides.macros.remove(control);
        overrides.bindings.insert(control.into(), value.into());
    } else {
        overrides.bindings.remove(control);
        overrides.cycles.remove(control);
        overrides.cycle_repeat.remove(control);
        overrides.macros.remove(control);
    }
    if let Some(policy) = repeat {
        if let Some(policy) = policy {
            overrides.repeat.insert(control.into(), policy);
        } else {
            overrides.repeat.remove(control);
        }
    }
    prune_empty_profile_override(entry, profile);
    next.validate()?;
    next.devices
        .as_ref()
        .and_then(|devices| devices.iter().find(|device| device.id == id))
        .ok_or("device is not saved")?
        .configuration(&next)
        .validate()?;
    Ok(next)
}

pub fn target_shared_binding_repeat_edit(
    cfg: &Config,
    profile: &str,
    group: &str,
    control: &str,
    value: Option<&str>,
    repeat: Option<Option<crate::config::RepeatPolicy>>,
) -> Result<Config> {
    let mut next = cfg.clone();
    let profile_name = profile.to_owned();
    let dial_control = matches!(control, "+" | "-");
    if dial_control
        && next.devices.iter().flatten().any(|device| {
            device.enabled
                && (device.profile == profile_name || device.profile_order.contains(&profile_name))
                && !binding_control_supported(&device.driver, control)
        })
    {
        return Err(format!(
            "control {control} is not supported by every enabled device using profile {profile_name}"
        )
        .into());
    }
    {
        let profile = next
            .profiles
            .iter_mut()
            .find(|candidate| candidate.name == profile_name)
            .ok_or("unknown profile")?;
        if dial_control {
            let group = profile
                .groups
                .iter_mut()
                .find(|candidate| candidate.name == group)
                .ok_or("unknown group")?;
            if repeat.is_some() {
                return Err("dial directions do not support repeat policies".into());
            }
            let value = value
                .filter(|value| *value != "inherit")
                .ok_or("dial directions are profile-mode bindings and cannot inherit")?;
            crate::engine::action(value)?;
            group.buttons.remove(control);
            group.cycles.remove(control);
            group.cycle_repeat.remove(control);
            group.macros.remove(control);
            let mode = profile
                .modes
                .iter_mut()
                .find(|mode| mode.name == profile.mode)
                .ok_or("active profile dial mode is unavailable")?;
            if control == "+" {
                mode.clockwise = value.into();
            } else {
                mode.counterclockwise = value.into();
            }
        } else {
            let group = profile
                .groups
                .iter_mut()
                .find(|candidate| candidate.name == group)
                .ok_or("unknown group")?;
            if let Some(value) = value.filter(|value| *value != "inherit") {
                crate::engine::action(value)?;
                group.cycles.remove(control);
                group.cycle_repeat.remove(control);
                group.macros.remove(control);
                group.buttons.insert(control.into(), value.into());
            } else {
                group.buttons.remove(control);
                group.cycles.remove(control);
                group.cycle_repeat.remove(control);
                group.macros.remove(control);
            }
            if let Some(policy) = repeat {
                if let Some(policy) = policy {
                    group.repeat.insert(control.into(), policy);
                } else {
                    group.repeat.remove(control);
                }
            }
        }
    }
    next.validate()?;
    for device in next.devices.iter().flatten().filter(|device| {
        device.enabled
            && (device.profile == profile_name || device.profile_order.contains(&profile_name))
    }) {
        device.configuration(&next).validate()?;
    }
    Ok(next)
}

pub fn target_profile_repeat_edit(
    cfg: &Config,
    id: &str,
    profile: &str,
    control: &str,
    policy: Option<crate::config::RepeatPolicy>,
) -> Result<Config> {
    let mut next = cfg.clone();
    let entry = next
        .devices
        .as_mut()
        .and_then(|devices| devices.iter_mut().find(|device| device.id == id))
        .ok_or("device is not saved")?;
    if !binding_control_supported(&entry.driver, control) {
        return Err(format!("control {control} is not supported by {}", entry.driver).into());
    }
    if !next
        .profiles
        .iter()
        .any(|candidate| candidate.name == profile)
    {
        return Err("unknown profile".into());
    }
    let override_ = entry.profile_overrides.entry(profile.into()).or_default();
    if let Some(policy) = policy {
        override_.repeat.insert(control.into(), policy);
    } else {
        override_.repeat.remove(control);
    }
    prune_empty_profile_override(entry, profile);
    next.validate()?;
    Ok(next)
}

pub fn target_profile_cycle_edit(
    cfg: &Config,
    id: &str,
    profile: &str,
    control: &str,
    args: &[&str],
) -> Result<(Config, String)> {
    let mut next = cfg.clone();
    let entry = next
        .devices
        .as_mut()
        .and_then(|devices| devices.iter_mut().find(|device| device.id == id))
        .ok_or("device is not saved")?;
    if !binding_control_supported(&entry.driver, control)
        || !crate::config::cycleable_control(control)
    {
        return Err(format!("cycles are not supported for {control} on {}", entry.driver).into());
    }
    let profile_definition = next
        .profiles
        .iter()
        .find(|candidate| candidate.name == profile)
        .ok_or("unknown profile")?;
    if !entry.profile_order.is_empty() && !entry.profile_order.iter().any(|name| name == profile) {
        return Err("profile is not assigned to this device".into());
    }
    let group_name = entry
        .profile_overrides
        .get(profile)
        .and_then(|override_| override_.group.as_deref())
        .or(entry.group.as_deref())
        .unwrap_or(&profile_definition.group);
    let group = profile_definition
        .groups
        .iter()
        .find(|group| group.name == group_name)
        .ok_or("unknown effective group")?;
    let seed = entry
        .cycles
        .get(control)
        .or_else(|| {
            if entry.disabled_cycles.contains(control) {
                None
            } else {
                group.cycles.get(control)
            }
        })
        .and_then(|actions| actions.first().map(String::as_str))
        .or_else(|| entry.bindings.get(control).map(String::as_str))
        .or_else(|| group.buttons.get(control).map(String::as_str));
    let override_ = entry.profile_overrides.entry(profile.into()).or_default();
    let op = args.first().copied().ok_or("missing cycle operation")?;
    let message = if op == "inherit" || op == "clear" {
        override_.macros.remove(control);
        override_.cycles.remove(control);
        override_.disabled_cycles.remove(control);
        override_.cycle_repeat.remove(control);
        format!("restored lower-scope cycle behavior for {profile} {control}")
    } else if op == "disable" {
        override_.macros.remove(control);
        override_.cycles.remove(control);
        override_.cycle_repeat.remove(control);
        override_.disabled_cycles.insert(control.into());
        format!(
            "disabled cycle for {profile} {control}; lower-scope ordinary behavior remains available"
        )
    } else {
        override_.macros.remove(control);
        override_.disabled_cycles.remove(control);
        let message = cycle_operation(&mut override_.cycles, control, args, seed)?;
        override_.cycle_repeat.remove(control);
        message
    };
    prune_empty_profile_override(entry, profile);
    next.validate()?;
    Ok((next, message))
}

pub fn target_profile_cycle_repeat_edit(
    cfg: &Config,
    id: &str,
    profile: &str,
    control: &str,
    policy: Option<crate::config::CycleRepeatPolicy>,
) -> Result<Config> {
    let mut next = cfg.clone();
    let entry = next
        .devices
        .as_mut()
        .and_then(|devices| devices.iter_mut().find(|device| device.id == id))
        .ok_or("device is not saved")?;
    if !binding_control_supported(&entry.driver, control)
        || !crate::config::cycleable_control(control)
    {
        return Err(format!(
            "cycle repeat is not supported for {control} on {}",
            entry.driver
        )
        .into());
    }
    if !next
        .profiles
        .iter()
        .any(|candidate| candidate.name == profile)
    {
        return Err("unknown profile".into());
    }
    if !entry.profile_order.is_empty() && !entry.profile_order.iter().any(|name| name == profile) {
        return Err("profile is not assigned to this device".into());
    }
    let override_ = entry.profile_overrides.entry(profile.into()).or_default();
    if let Some(policy) = policy {
        override_.cycle_repeat.insert(control.into(), policy);
    } else {
        override_.cycle_repeat.remove(control);
    }
    prune_empty_profile_override(entry, profile);
    next.validate()?;
    Ok(next)
}

pub fn target_profile_cycle_config_edit(
    cfg: &Config,
    id: &str,
    profile: &str,
    control: &str,
    repeat: Option<Option<crate::config::CycleRepeatPolicy>>,
    operation: &[&str],
) -> Result<(Config, String)> {
    let previous = cfg
        .devices
        .iter()
        .flatten()
        .find(|device| device.id == id)
        .and_then(|device| device.profile_overrides.get(profile))
        .and_then(|override_| override_.cycle_repeat.get(control))
        .copied();
    let (mut next, message) = target_profile_cycle_edit(cfg, id, profile, control, operation)?;
    if let Some(policy) = repeat {
        let entry = next
            .devices
            .as_mut()
            .and_then(|devices| devices.iter_mut().find(|device| device.id == id))
            .ok_or("device is not saved")?;
        let override_ = entry.profile_overrides.entry(profile.into()).or_default();
        match policy {
            Some(policy) => {
                override_.cycle_repeat.insert(control.into(), policy);
            }
            None => {
                override_.cycle_repeat.remove(control);
            }
        }
    } else if let Some(policy) = previous {
        let entry = next
            .devices
            .as_mut()
            .and_then(|devices| devices.iter_mut().find(|device| device.id == id))
            .ok_or("device is not saved")?;
        entry
            .profile_overrides
            .entry(profile.into())
            .or_default()
            .cycle_repeat
            .insert(control.into(), policy);
    }
    next.validate()?;
    Ok((next, message))
}

pub fn target_profile_setting_edit(
    cfg: &Config,
    id: &str,
    profile: &str,
    setting: &str,
    value: &str,
) -> Result<Config> {
    let mut next = cfg.clone();
    let entry = next
        .devices
        .as_mut()
        .and_then(|devices| devices.iter_mut().find(|device| device.id == id))
        .ok_or("device is not saved")?;
    let definition = next
        .profiles
        .iter()
        .find(|candidate| candidate.name == profile)
        .ok_or("unknown profile")?;
    if !entry.profile_order.is_empty() && !entry.profile_order.iter().any(|name| name == profile) {
        return Err("profile is not assigned to this device".into());
    }
    let override_ = entry.profile_overrides.entry(profile.into()).or_default();
    match setting {
        "group" => {
            if value == "inherit" {
                override_.group = None;
            } else if definition.groups.iter().any(|group| group.name == value) {
                override_.group = Some(value.into());
            } else {
                return Err("unknown group in profile".into());
            }
        }
        "dial" => {
            if entry.driver != RemoteDriver::ID && entry.driver != RemoteDriver::BLUETOOTH_ID {
                return Err("dial mode is only supported by remote devices".into());
            }
            if value == "inherit" {
                override_.dial = None;
            } else if definition.modes.iter().any(|mode| mode.name == value) {
                override_.dial = Some(value.into());
            } else {
                return Err("unknown dial mode in profile".into());
            }
        }
        "reversal-ms" => {
            if entry.driver != Mouse::ID
                && entry.driver != RemoteDriver::ID
                && entry.driver != RemoteDriver::BLUETOOTH_ID
            {
                return Err("reversal window requires a mouse or remote".into());
            }
            override_.reversal_ms = if value == "inherit" {
                None
            } else {
                let milliseconds: u32 = value.parse()?;
                if milliseconds > 60_000 {
                    return Err("reversal window must be 0..60000 ms".into());
                }
                Some(milliseconds)
            };
        }
        _ => return Err("expected group, dial or reversal-ms".into()),
    }
    prune_empty_profile_override(entry, profile);
    next.validate()?;
    Ok(next)
}

pub const TYPING_SPEED_DIAL_MODE: &str = "typing-speed";
pub const INFERENCE_TOLERANCE_DIAL_MODE: &str = "inference-tolerance";
pub const MANUAL_INFERENCE_DIAL_MODE: &str = "manual-inference";

/// Add the standard streaming pace dial to one shared profile without
/// changing any of its existing modes or device bindings.
pub fn target_profile_typing_speed_mode(
    cfg: &Config,
    id: &str,
    profile_name: &str,
) -> Result<(Config, bool)> {
    target_profile_dial_mode(
        cfg,
        id,
        profile_name,
        TYPING_SPEED_DIAL_MODE,
        "stream.speed_up",
        "stream.speed_down",
        "Typing Speed",
    )
}

pub fn target_profile_inference_tolerance_mode(
    cfg: &Config,
    id: &str,
    profile_name: &str,
) -> Result<(Config, bool)> {
    target_profile_dial_mode(
        cfg,
        id,
        profile_name,
        INFERENCE_TOLERANCE_DIAL_MODE,
        "stream.tolerance_up",
        "stream.tolerance_down",
        "Inference Tolerance",
    )
}

pub fn target_profile_manual_inference_mode(
    cfg: &Config,
    id: &str,
    profile_name: &str,
) -> Result<(Config, bool)> {
    target_profile_dial_mode(
        cfg,
        id,
        profile_name,
        MANUAL_INFERENCE_DIAL_MODE,
        "stream.token_step",
        "disabled",
        "Manual Inference",
    )
}

fn target_profile_dial_mode(
    cfg: &Config,
    id: &str,
    profile_name: &str,
    mode_name: &str,
    clockwise: &str,
    counterclockwise: &str,
    label: &str,
) -> Result<(Config, bool)> {
    let saved = cfg
        .devices
        .iter()
        .flatten()
        .find(|device| device.id == id)
        .ok_or("device is not saved")?;
    if saved.driver != RemoteDriver::ID && saved.driver != RemoteDriver::BLUETOOTH_ID {
        return Err(format!("{label} dial mode requires a remote with a dial").into());
    }
    if !saved.profile_order.is_empty()
        && !saved.profile_order.iter().any(|name| name == profile_name)
    {
        return Err("profile is not assigned to this device".into());
    }
    let mut next = cfg.clone();
    let profile = next
        .profiles
        .iter_mut()
        .find(|profile| profile.name == profile_name)
        .ok_or("unknown profile")?;
    if let Some(existing) = profile.modes.iter().find(|mode| mode.name == mode_name) {
        if existing.clockwise == clockwise && existing.counterclockwise == counterclockwise {
            return Ok((cfg.clone(), false));
        }
        return Err(format!(
            "{mode_name} already exists in profile {profile_name} with customized actions; it was preserved. Rename or edit that mode explicitly before retrying."
        )
        .into());
    }
    profile.modes.push(Mode {
        name: mode_name.into(),
        clockwise: clockwise.into(),
        counterclockwise: counterclockwise.into(),
    });
    next.validate()?;
    Ok((next, true))
}

pub fn target_remote_mode_edit(cfg: &Config, id: &str, value: &str) -> Result<Config> {
    let mut next = cfg.clone();
    let entry = next
        .devices
        .as_mut()
        .and_then(|devices| devices.iter_mut().find(|device| device.id == id))
        .ok_or("device is not saved")?;
    if entry.driver != RemoteDriver::ID && entry.driver != RemoteDriver::BLUETOOTH_ID {
        return Err("driver mode selection is only supported by the ACK05 remote".into());
    }
    entry.remote_mode = match value {
        "standard" | "standard-hid" => RemoteMode::StandardHid,
        "vendor" => RemoteMode::Vendor,
        _ => return Err("driver mode must be standard-hid or vendor".into()),
    };
    next.validate()?;
    Ok(next)
}

pub fn target_binding_edit(
    cfg: &Config,
    id: &str,
    control: &str,
    value: Option<&str>,
) -> Result<Config> {
    let mut next = cfg.clone();
    let entry = next
        .devices
        .as_mut()
        .and_then(|v| v.iter_mut().find(|d| d.id == id))
        .ok_or("device is not saved")?;
    if !binding_control_supported(&entry.driver, control) {
        return Err(format!("control {control} is not supported by {}", entry.driver).into());
    }
    if let Some(value) = value {
        entry.cycles.remove(control);
        entry.cycle_repeat.remove(control);
        entry.macros.remove(control);
        entry.bindings.insert(control.into(), value.into());
    } else {
        entry.bindings.remove(control);
        entry.cycles.remove(control);
        entry.cycle_repeat.remove(control);
        entry.macros.remove(control);
    }
    next.validate()?;
    Ok(next)
}

pub fn target_repeat_edit(
    cfg: &Config,
    id: &str,
    control: &str,
    policy: Option<crate::config::RepeatPolicy>,
) -> Result<Config> {
    let mut next = cfg.clone();
    let entry = next
        .devices
        .as_mut()
        .and_then(|devices| devices.iter_mut().find(|device| device.id == id))
        .ok_or("device is not saved")?;
    if !binding_control_supported(&entry.driver, control) {
        return Err(format!("control {control} is not supported by {}", entry.driver).into());
    }
    if let Some(policy) = policy {
        entry.repeat.insert(control.into(), policy);
    } else {
        entry.repeat.remove(control);
    }
    next.validate()?;
    Ok(next)
}

/// Apply a binding and its device repeat policy as one validated config edit.
/// `repeat` is None to keep the current device policy, Some(None) to inherit,
/// and Some(Some(policy)) to set an explicit device policy.
pub fn target_binding_repeat_edit(
    cfg: &Config,
    id: &str,
    control: &str,
    binding: &str,
    repeat: Option<Option<crate::config::RepeatPolicy>>,
) -> Result<Config> {
    let mut next = cfg.clone();
    let entry = next
        .devices
        .as_mut()
        .and_then(|devices| devices.iter_mut().find(|device| device.id == id))
        .ok_or("device is not saved")?;
    if !binding_control_supported(&entry.driver, control) {
        return Err(format!("control {control} is not supported by {}", entry.driver).into());
    }
    if binding == "inherit" {
        entry.bindings.remove(control);
        entry.cycles.remove(control);
        entry.cycle_repeat.remove(control);
        entry.macros.remove(control);
    } else {
        entry.cycles.remove(control);
        entry.cycle_repeat.remove(control);
        entry.macros.remove(control);
        entry.bindings.insert(control.into(), binding.into());
    }
    if let Some(policy) = repeat {
        if let Some(policy) = policy {
            entry.repeat.insert(control.into(), policy);
        } else {
            entry.repeat.remove(control);
        }
    }
    next.validate()?;
    next.devices
        .as_ref()
        .and_then(|devices| devices.iter().find(|device| device.id == id))
        .ok_or("device is not saved")?
        .configuration(&next)
        .validate()?;
    Ok(next)
}

fn cycle_operation(
    cycles: &mut BTreeMap<String, Vec<String>>,
    control: &str,
    args: &[&str],
    seed: Option<&str>,
) -> Result<String> {
    let op = *args.first().ok_or("missing cycle operation")?;
    if op == "list" {
        return Ok(cycles.get(control).map_or_else(
            || format!("{control}: no cycle"),
            |actions| {
                format!(
                    "{control} cycle (runtime starts at action 1):\n{}",
                    actions
                        .iter()
                        .enumerate()
                        .map(|(i, a)| format!("  {}. {a}", i + 1))
                        .collect::<Vec<_>>()
                        .join("\n")
                )
            },
        ));
    }
    let actions = cycles
        .entry(control.into())
        .or_insert_with(|| seed.map_or_else(Vec::new, |action| vec![action.into()]));
    match args {
        ["add", action] => {
            crate::engine::action(action)?;
            if actions.len() == 32 { return Err("a cycle may contain at most 32 actions".into()); }
            actions.push((*action).into());
        }
        ["set", index, action] => {
            crate::engine::action(action)?;
            let index: usize = index.parse()?;
            let target = actions.get_mut(index.checked_sub(1).ok_or("cycle indexes start at 1")?).ok_or("cycle action index is out of range")?;
            *target = (*action).into();
        }
        ["move", from, to] => {
            let from: usize = from.parse()?;
            let to: usize = to.parse()?;
            let from = from.checked_sub(1).ok_or("cycle indexes start at 1")?;
            let to = to.checked_sub(1).ok_or("cycle indexes start at 1")?;
            if from >= actions.len() || to >= actions.len() { return Err("cycle action index is out of range".into()); }
            let action = actions.remove(from);
            actions.insert(to, action);
        }
        ["remove", index] => {
            let index: usize = index.parse()?;
            let index = index.checked_sub(1).ok_or("cycle indexes start at 1")?;
            if index >= actions.len() { return Err("cycle action index is out of range".into()); }
            actions.remove(index);
        }
        ["replace", replacement @ ..] => {
            let list = replacement.iter().map(|action| (*action).to_owned()).collect::<Vec<_>>();
            crate::config::validate_cycle(&list)?;
            *actions = list;
        }
        _ => return Err("expected list, add ACTION, set INDEX ACTION, move FROM TO, remove INDEX, inherit or clear".into()),
    }
    crate::config::validate_cycle(actions)?;
    Ok(format!(
        "updated {control} cycle ({} actions; runtime starts at action 1)",
        actions.len()
    ))
}

pub fn target_cycle_edit(
    cfg: &Config,
    id: &str,
    control: &str,
    args: &[&str],
) -> Result<(Config, String)> {
    let mut next = cfg.clone();
    let entry = next
        .devices
        .as_mut()
        .and_then(|devices| devices.iter_mut().find(|d| d.id == id))
        .ok_or("device is not saved")?;
    if !binding_control_supported(&entry.driver, control)
        || !crate::config::cycleable_control(control)
    {
        return Err(format!("cycles are not supported for {control} on {}", entry.driver).into());
    }
    let profile = cfg
        .profiles
        .iter()
        .find(|p| p.name == entry.profile)
        .ok_or("missing device profile")?;
    let group = profile
        .groups
        .iter()
        .find(|g| {
            entry.group.as_ref().is_none_or(|name| &g.name == name) && g.name == profile.group
        })
        .or_else(|| {
            profile
                .groups
                .iter()
                .find(|g| entry.group.as_ref().is_some_and(|name| &g.name == name))
        })
        .ok_or("missing device group")?;
    let seed = entry
        .bindings
        .get(control)
        .or_else(|| group.buttons.get(control))
        .cloned()
        .or_else(|| match control {
            "+" => profile
                .modes
                .iter()
                .find(|mode| {
                    entry.dial.as_ref().is_none_or(|name| &mode.name == name)
                        && mode.name == profile.mode
                })
                .or_else(|| {
                    profile
                        .modes
                        .iter()
                        .find(|mode| entry.dial.as_ref().is_some_and(|name| &mode.name == name))
                })
                .map(|mode| mode.clockwise.clone()),
            "-" => profile
                .modes
                .iter()
                .find(|mode| {
                    entry.dial.as_ref().is_none_or(|name| &mode.name == name)
                        && mode.name == profile.mode
                })
                .or_else(|| {
                    profile
                        .modes
                        .iter()
                        .find(|mode| entry.dial.as_ref().is_some_and(|name| &mode.name == name))
                })
                .map(|mode| mode.counterclockwise.clone()),
            _ => None,
        });
    let message = if args == ["inherit"] || args == ["clear"] {
        entry.macros.remove(control);
        entry.cycles.remove(control);
        entry.disabled_cycles.remove(control);
        entry.cycle_repeat.remove(control);
        format!("inherited profile cycle for {control}")
    } else if args == ["disable"] {
        entry.macros.remove(control);
        entry.cycles.remove(control);
        entry.disabled_cycles.insert(control.into());
        entry.cycle_repeat.remove(control);
        format!("disabled cycle for {control}; ordinary binding or native passthrough is effective")
    } else {
        if entry.repeat.contains_key(control) {
            return Err("inherit the Hold-to-Repeat override before configuring a cycle".into());
        }
        entry.bindings.remove(control);
        entry.macros.remove(control);
        entry.disabled_cycles.remove(control);
        if let ["remove", _] = args {
            let actions = entry
                .cycles
                .get(control)
                .or_else(|| group.cycles.get(control));
            if actions.is_some_and(|actions| actions.len() <= 2) {
                return Err("removing this action would leave fewer than two cycle actions; use disable to suppress an inherited cycle or inherit to restore profile behavior".into());
            }
        }
        if !entry.cycles.contains_key(control)
            && let Some(inherited) = group.cycles.get(control)
        {
            entry.cycles.insert(control.into(), inherited.clone());
        }
        cycle_operation(&mut entry.cycles, control, args, seed.as_deref())?
    };
    next.validate()?;
    next.devices
        .as_ref()
        .unwrap()
        .iter()
        .find(|device| device.id == id)
        .unwrap()
        .configuration(&next)
        .validate()?;
    Ok((next, message))
}

pub fn profile_cycle_edit(
    cfg: &Config,
    profile_name: &str,
    group_name: &str,
    control: &str,
    args: &[&str],
) -> Result<(Config, String)> {
    if !crate::config::cycleable_control(control) {
        return Err(format!("cycles are not supported for {control}").into());
    }
    let mut next = cfg.clone();
    let profile = next
        .profiles
        .iter_mut()
        .find(|p| p.name == profile_name)
        .ok_or("unknown profile")?;
    let group = profile
        .groups
        .iter_mut()
        .find(|g| g.name == group_name)
        .ok_or("unknown group")?;
    if args == ["list"] {
        return Ok((
            cfg.clone(),
            group.cycles.get(control).map_or_else(
                || format!("{control}: no cycle"),
                |actions| {
                    format!(
                        "{control} cycle (runtime starts at action 1):\n{}",
                        actions
                            .iter()
                            .enumerate()
                            .map(|(i, a)| format!("  {}. {a}", i + 1))
                            .collect::<Vec<_>>()
                            .join("\n")
                    )
                },
            ),
        ));
    }
    let seed = group
        .buttons
        .get(control)
        .map(String::as_str)
        .or_else(|| match control {
            "+" => profile
                .modes
                .iter()
                .find(|m| m.name == profile.mode)
                .map(|m| m.clockwise.as_str()),
            "-" => profile
                .modes
                .iter()
                .find(|m| m.name == profile.mode)
                .map(|m| m.counterclockwise.as_str()),
            _ => None,
        });
    let message = if args == ["clear"] {
        group.macros.remove(control);
        group.cycles.remove(control);
        group.cycle_repeat.remove(control);
        format!("cleared profile cycle for {control}")
    } else if let ["remove", index] = args
        && let Some(actions) = group.cycles.get(control)
        && actions.len() == 2
    {
        group.macros.remove(control);
        let index: usize = index.parse()?;
        let keep = actions
            .get(if index == 1 {
                1
            } else if index == 2 {
                0
            } else {
                return Err("cycle action index is out of range".into());
            })
            .ok_or("cycle action index is out of range")?
            .clone();
        group.cycles.remove(control);
        group.cycle_repeat.remove(control);
        if control == "+" {
            if let Some(mode) = profile
                .modes
                .iter_mut()
                .find(|mode| mode.name == profile.mode)
            {
                mode.clockwise = keep.clone();
            }
        } else if control == "-" {
            if let Some(mode) = profile
                .modes
                .iter_mut()
                .find(|mode| mode.name == profile.mode)
            {
                mode.counterclockwise = keep.clone();
            }
        } else {
            group.buttons.insert(control.into(), keep.clone());
        }
        format!("removed cycle action; {control} is now bound to {keep}")
    } else {
        group.macros.remove(control);
        cycle_operation(&mut group.cycles, control, args, seed)?
    };
    next.validate()?;
    Ok((next, message))
}

pub fn target_cycle_repeat_edit(
    cfg: &Config,
    id: &str,
    control: &str,
    policy: Option<crate::config::CycleRepeatPolicy>,
) -> Result<Config> {
    let mut next = cfg.clone();
    let entry = next
        .devices
        .as_mut()
        .and_then(|devices| devices.iter_mut().find(|d| d.id == id))
        .ok_or("device is not saved")?;
    if !binding_control_supported(&entry.driver, control)
        || !crate::config::cycleable_control(control)
    {
        return Err(format!(
            "cycle repeat is not supported for {control} on {}",
            entry.driver
        )
        .into());
    }
    if let Some(policy) = policy {
        entry.cycle_repeat.insert(control.into(), policy);
    } else {
        entry.cycle_repeat.remove(control);
    }
    next.validate()?;
    next.devices
        .as_ref()
        .and_then(|devices| devices.iter().find(|device| device.id == id))
        .ok_or("device is not saved")?
        .configuration(&next)
        .validate()?;
    Ok(next)
}

pub fn profile_cycle_repeat_edit(
    cfg: &Config,
    profile_name: &str,
    group_name: &str,
    control: &str,
    policy: Option<crate::config::CycleRepeatPolicy>,
) -> Result<Config> {
    let mut next = cfg.clone();
    let profile = next
        .profiles
        .iter_mut()
        .find(|p| p.name == profile_name)
        .ok_or("unknown profile")?;
    let group = profile
        .groups
        .iter_mut()
        .find(|g| g.name == group_name)
        .ok_or("unknown group")?;
    if !group.cycles.contains_key(control) {
        return Err(
            format!("{control} has no cycle in profile {profile_name} group {group_name}").into(),
        );
    }
    if let Some(policy) = policy {
        group.cycle_repeat.insert(control.into(), policy);
    } else {
        group.cycle_repeat.remove(control);
    }
    next.validate()?;
    Ok(next)
}

pub fn shared_cycle_config_edit(
    cfg: &Config,
    profile: &str,
    group: &str,
    control: &str,
    repeat: Option<Option<crate::config::CycleRepeatPolicy>>,
    operation: &[&str],
) -> Result<(Config, String)> {
    let previous = cfg
        .profiles
        .iter()
        .find(|candidate| candidate.name == profile)
        .and_then(|profile| {
            profile
                .groups
                .iter()
                .find(|candidate| candidate.name == group)
        })
        .and_then(|group| group.cycle_repeat.get(control))
        .copied();
    let (mut next, message) = profile_cycle_edit(cfg, profile, group, control, operation)?;
    if let Some(policy) = repeat {
        next = profile_cycle_repeat_edit(&next, profile, group, control, policy)?;
    } else if let Some(policy) = previous {
        next = profile_cycle_repeat_edit(&next, profile, group, control, Some(policy))?;
    }
    next.validate()?;
    Ok((next, message))
}

/// Apply a cycle edit and an optional device repeat-mode update as one config
/// transaction. `None` keeps the current device policy; `Some(None)` inherits.
pub fn target_cycle_config_edit(
    cfg: &Config,
    id: &str,
    control: &str,
    cycle_args: &[&str],
    repeat_update: Option<Option<crate::config::CycleRepeatPolicy>>,
) -> Result<(Config, String)> {
    let mut base = cfg.clone();
    if repeat_update.is_some() {
        let profile_name = {
            let entry = base
                .devices
                .as_mut()
                .and_then(|devices| devices.iter_mut().find(|d| d.id == id))
                .ok_or("device is not saved")?;
            entry.cycle_repeat.remove(control);
            entry.profile.clone()
        };
        if let Some(profile) = base
            .profiles
            .iter_mut()
            .find(|profile| profile.name == profile_name)
        {
            for group in &mut profile.groups {
                group.cycle_repeat.remove(control);
            }
        }
    }
    let (mut next, message) = target_cycle_edit(&base, id, control, cycle_args)?;
    if let Some(policy) = repeat_update {
        let profile_name = next
            .devices
            .as_ref()
            .and_then(|devices| devices.iter().find(|d| d.id == id))
            .ok_or("device is not saved")?
            .profile
            .clone();
        if let (Some(original), Some(updated)) = (
            cfg.profiles
                .iter()
                .find(|profile| profile.name == profile_name),
            next.profiles
                .iter_mut()
                .find(|profile| profile.name == profile_name),
        ) {
            for group in &mut updated.groups {
                if let Some(policy) = original
                    .groups
                    .iter()
                    .find(|old| old.name == group.name)
                    .and_then(|old| old.cycle_repeat.get(control))
                    .copied()
                {
                    group.cycle_repeat.insert(control.into(), policy);
                } else {
                    group.cycle_repeat.remove(control);
                }
            }
        }
        let entry = next
            .devices
            .as_mut()
            .and_then(|devices| devices.iter_mut().find(|d| d.id == id))
            .ok_or("device is not saved")?;
        if let Some(policy) = policy {
            entry.cycle_repeat.insert(control.into(), policy);
        } else {
            entry.cycle_repeat.remove(control);
        }
    }
    next.validate()?;
    next.devices
        .as_ref()
        .and_then(|devices| devices.iter().find(|device| device.id == id))
        .ok_or("device is not saved")?
        .configuration(&next)
        .validate()?;
    Ok((next, message))
}

pub fn cycle_repeat_policy(
    mode: &str,
    delay: Option<&str>,
    interval: Option<&str>,
) -> Result<crate::config::CycleRepeatPolicy> {
    use crate::config::{CycleRepeatMode as Mode, CycleRepeatPolicy};
    let policy = match (mode, delay, interval) {
        ("native", None, None) => CycleRepeatPolicy::default(),
        ("none", None, None) => CycleRepeatPolicy {
            mode: Mode::None,
            ..CycleRepeatPolicy::default()
        },
        ("cycle", None, None) => CycleRepeatPolicy::cycle(300, 100),
        ("cycle", Some(delay), Some(interval)) => {
            CycleRepeatPolicy::cycle(delay.parse()?, interval.parse()?)
        }
        _ => return Err("expected native, none, or cycle DELAY_MS INTERVAL_MS".into()),
    };
    Ok(policy)
}

pub fn command(cfg: &Config, args: &[&str], path: &Path) -> Result<(String, Option<Config>)> {
    command_at(cfg, args, path, Path::new("/sys"))
}

fn save_streaming(
    cfg: &Config,
    key: &str,
    options: &[&str],
    path: &Path,
    root: &Path,
) -> Result<Config> {
    if !cfg.external_keyboard.contains(key) {
        return Err("enable external keyboard access for this device first".into());
    }
    let mut next = cfg.clone();
    if options == ["default", "on"] || options == ["stop-on-press", "on"] {
        let snapshot = crate::hardware::inventory::scan_sysfs(root)?;
        let device = resolve(&snapshot, key)?;
        let saved = cfg
            .devices
            .iter()
            .flatten()
            .find(|d| d.id == key)
            .ok_or("device not enrolled")?;
        if !snapshot.issues.is_empty() || driver(device)? != saved.driver {
            return Err("unverified streaming device".into());
        }
        if options[0] == "default" {
            for s in next.streaming.values_mut() {
                s.default_device = false;
            }
        } else if saved.driver == Mouse::ID {
            return Err("key interruption requires a supported keyboard or remote".into());
        }
    }
    next.streaming
        .entry(key.into())
        .or_default()
        .edit(options)?;

    next.save(path)?;
    Ok(next)
}

pub fn command_at(
    cfg: &Config,
    args: &[&str],
    path: &Path,
    root: &Path,
) -> Result<(String, Option<Config>)> {
    match args {
        ["streaming", key, options @ ..] => {
            let next = save_streaming(cfg, key, options, path, root)?;
            Ok(("Streaming setting saved".into(), Some(next)))
        }
        ["external-enable", key] | ["external-enable", key, "--allow-location-identity"] => {
            let snapshot = crate::hardware::inventory::scan_sysfs(root)?;
            let policy = if args.len() == 3 {
                IdentityPolicy::Location
            } else {
                IdentityPolicy::Serial
            };
            let remap = cfg.devices.iter().flatten().any(|d| d.id == *key && d.enabled);
            // Reuse enrollment checks, but never activate acquisition as a side effect.
            let mut next = edit_with_policy(cfg, &snapshot, "enable", key, policy)?;
            if !remap {
                next = edit(&next, &snapshot, "disable", key)?;
            }
            next.external_keyboard.insert((*key).into());
            next.save(path)?;
            Ok(("External keyboard enabled. Each client needs approval.".into(), Some(next)))
        }
        ["external-disable", key] => {
            let mut next = cfg.clone();
            if !next.external_keyboard.remove(*key) {
                return Err("external access is already disabled".into());
            }
            next.streaming.remove(*key);
            next.save(path)?;
            Ok(("External access disabled".into(), Some(next)))
        }
        ["profiles", key, operation @ ..] if operation == ["list"] => {
            let (next, message) = target_profiles_edit(cfg, key, operation)?;
            let _ = next;
            Ok((message, None))
        }
        ["profiles", key, operation @ ..] => {
            let (next, message) = target_profiles_edit(cfg, key, operation)?;
            next.save(path)?;
            Ok((message, Some(next)))
        }
        ["profile-bind", key, profile, control, value] => {
            let next = target_profile_binding_edit(cfg, key, profile, control, Some(value))?;
            next.save(path)?;
            Ok((format!("saved device-profile binding {key} {profile} {control} {value}"), Some(next)))
        }
        ["profile-macro", key, profile, control, operation @ ..] => {
            let (next, message) = target_macro_edit(cfg, "profile", key, profile, "", control, operation)?;
            if operation == ["list"] {
                Ok((message, None))
            } else {
                next.save(path)?;
                Ok((message, Some(next)))
            }
        }
        ["profile-bind", key, profile, control, value, "repeat", "keep"] => {
            let next = target_profile_binding_repeat_edit(cfg, key, profile, control, Some(value), None)?;
            next.save(path)?;
            Ok((format!("saved device-profile binding {key} {profile} {control} {value} (repeat kept)"), Some(next)))
        }
        ["profile-bind", key, profile, control, value, "repeat", "inherit"] => {
            let next = target_profile_binding_repeat_edit(cfg, key, profile, control, Some(value), Some(None))?;
            next.save(path)?;
            Ok((format!("saved device-profile binding {key} {profile} {control} {value} (repeat inherited)"), Some(next)))
        }
        ["profile-bind", key, profile, control, value, "repeat", "disable"] => {
            let policy = crate::config::RepeatPolicy { repeat_enabled: false, repeat_delay_ms: 300, repeat_interval_ms: 100 };
            let next = target_profile_binding_repeat_edit(cfg, key, profile, control, Some(value), Some(Some(policy)))?;
            next.save(path)?;
            Ok((format!("saved device-profile binding {key} {profile} {control} with repeat disabled"), Some(next)))
        }
        ["profile-bind", key, profile, control, value, "repeat", "enable", delay, interval] => {
            let policy = crate::config::RepeatPolicy::enabled(delay.parse()?, interval.parse()?);
            let next = target_profile_binding_repeat_edit(cfg, key, profile, control, Some(value), Some(Some(policy)))?;
            next.save(path)?;
            Ok((format!("saved device-profile binding {key} {profile} {control} with repeat ({delay} ms delay, {interval} ms interval)"), Some(next)))
        }
        ["profile-disable-binding", key, profile, control] => {
            let next = target_profile_binding_edit(cfg, key, profile, control, Some("disabled"))?;
            next.save(path)?;
            Ok((format!("disabled {control} for device {key} in profile {profile}"), Some(next)))
        }
        ["profile-unbind", key, profile, control] => {
            let next = target_profile_binding_edit(cfg, key, profile, control, None)?;
            next.save(path)?;
            Ok((format!("removed device-profile override {key} {profile} {control}"), Some(next)))
        }
        ["profile-repeat", key, profile, control, "inherit"] => {
            let next = target_profile_repeat_edit(cfg, key, profile, control, None)?;
            next.save(path)?;
            Ok((format!("restored inherited repeat policy for {key} {profile} {control}"), Some(next)))
        }
        ["profile-repeat", key, profile, control, "disable"] => {
            let policy = crate::config::RepeatPolicy { repeat_enabled: false, repeat_delay_ms: 300, repeat_interval_ms: 100 };
            let next = target_profile_repeat_edit(cfg, key, profile, control, Some(policy))?;
            next.save(path)?;
            Ok((format!("disabled repeat for {key} {profile} {control}"), Some(next)))
        }
        ["profile-repeat", key, profile, control, "enable", delay, interval] => {
            let policy = crate::config::RepeatPolicy::enabled(delay.parse()?, interval.parse()?);
            let next = target_profile_repeat_edit(cfg, key, profile, control, Some(policy))?;
            next.save(path)?;
            Ok((format!("enabled repeat for {key} {profile} {control}"), Some(next)))
        }
        ["profile-setting", key, profile, setting, value] => {
            let next = target_profile_setting_edit(cfg, key, profile, setting, value)?;
            next.save(path)?;
            Ok((format!("saved {setting} setting for device {key} in profile {profile}: {value}"), Some(next)))
        }
        ["profile-dial-create", key, profile] => {
            let (next, created) = target_profile_typing_speed_mode(cfg, key, profile)?;
            if created {
                next.save(path)?;
                Ok((
                    format!("created {} dial mode in profile {profile}", TYPING_SPEED_DIAL_MODE),
                    Some(next),
                ))
            } else {
                Ok((
                    format!("{} dial mode is already configured in profile {profile}", TYPING_SPEED_DIAL_MODE),
                    None,
                ))
            }
        }
        ["profile-inference-dial-create", key, profile] => {
            let (next, created) = target_profile_inference_tolerance_mode(cfg, key, profile)?;
            if created {
                next.save(path)?;
                Ok((format!("created {INFERENCE_TOLERANCE_DIAL_MODE} dial mode in profile {profile}"), Some(next)))
            } else {
                Ok((format!("{INFERENCE_TOLERANCE_DIAL_MODE} dial mode is already configured in profile {profile}"), None))
            }
        }
        ["profile-manual-dial-create", key, profile] => {
            let (next, created) = target_profile_manual_inference_mode(cfg, key, profile)?;
            if created {
                next.save(path)?;
                Ok((format!("created {MANUAL_INFERENCE_DIAL_MODE} dial mode in profile {profile}"), Some(next)))
            } else {
                Ok((format!("{MANUAL_INFERENCE_DIAL_MODE} dial mode is already configured in profile {profile}"), None))
            }
        }
        ["profile-cycle", key, profile, control, "list"] => {
            let entry = cfg.devices.iter().flatten().find(|device| device.id == *key).ok_or("device is not saved")?;
            let effective = entry.configuration(cfg);
            let group = effective.profiles.iter().find(|item| item.name == *profile).and_then(|item| item.groups.iter().find(|g| g.name == item.group)).ok_or("missing profile group")?;
            let scoped = entry.profile_overrides.get(*profile);
            let actions = scoped.and_then(|override_| override_.cycles.get(*control)).or_else(|| if scoped.is_some_and(|override_| override_.disabled_cycles.contains(*control)) || entry.disabled_cycles.contains(*control) { None } else { group.cycles.get(*control) }).or_else(|| entry.cycles.get(*control));
            let source = if scoped.is_some_and(|override_| override_.disabled_cycles.contains(*control)) || entry.disabled_cycles.contains(*control) { "disabled at a device scope" } else if scoped.is_some_and(|override_| override_.cycles.contains_key(*control)) { "device-profile override" } else if entry.cycles.contains_key(*control) { "global device override" } else if group.cycles.contains_key(*control) { "shared profile" } else { "no cycle" };
            let body = actions.map_or_else(|| format!("{control}: {source}; ordinary binding or native passthrough is effective"), |actions| format!("{control} cycle ({source}; runtime starts at action 1):\n{}", actions.iter().enumerate().map(|(index, action)| format!("  {}. {action}", index + 1)).collect::<Vec<_>>().join("\n")));
            Ok((body, None))
        }
        ["profile-cycle", key, profile, control, operation @ ..] => {
            let (next, message) = target_profile_cycle_edit(cfg, key, profile, control, operation)?;
            next.save(path)?;
            Ok((message, Some(next)))
        }
        ["profile-cycle-repeat", key, profile, control, "inherit"] => {
            let next = target_profile_cycle_repeat_edit(cfg, key, profile, control, None)?;
            next.save(path)?;
            Ok((format!("restored inherited cycle-repeat policy for {key} {profile} {control}"), Some(next)))
        }
        ["profile-cycle-repeat", key, profile, control, mode @ ("native" | "none")] => {
            let next = target_profile_cycle_repeat_edit(cfg, key, profile, control, Some(cycle_repeat_policy(mode, None, None)?))?;
            next.save(path)?;
            Ok((format!("saved {mode} cycle-repeat policy for {key} {profile} {control}"), Some(next)))
        }
        ["profile-cycle-repeat", key, profile, control, "cycle"] => {
            let next = target_profile_cycle_repeat_edit(cfg, key, profile, control, Some(cycle_repeat_policy("cycle", None, None)?))?;
            next.save(path)?;
            Ok((format!("saved Cycle Repeat for {key} {profile} {control}"), Some(next)))
        }
        ["profile-cycle-repeat", key, profile, control, "cycle", delay, interval] => {
            let next = target_profile_cycle_repeat_edit(cfg, key, profile, control, Some(cycle_repeat_policy("cycle", Some(delay), Some(interval))?))?;
            next.save(path)?;
            Ok((format!("saved Cycle Repeat for {key} {profile} {control}"), Some(next)))
        }
        ["profile-cycle-config", key, profile, control, mode, "replace", replacement @ ..] => {
            let operation = ["replace"].into_iter().chain(replacement.iter().copied()).collect::<Vec<_>>();
            let repeat = match *mode {
                "keep" => None,
                "inherit" => Some(None),
                "native" | "none" => Some(Some(cycle_repeat_policy(mode, None, None)?)),
                "cycle" => {
                    return Err("cycle repeat requires a delay and interval before replace".into());
                }
                _ => return Err("expected keep, inherit, native, none, or cycle DELAY INTERVAL".into()),
            };
            let (next, message) = target_profile_cycle_config_edit(cfg, key, profile, control, repeat, &operation)?;
            next.save(path)?;
            Ok((message, Some(next)))
        }
        ["profile-cycle-config", key, profile, control, "cycle", delay, interval, "replace", replacement @ ..] => {
            let operation = ["replace"].into_iter().chain(replacement.iter().copied()).collect::<Vec<_>>();
            let repeat = Some(Some(cycle_repeat_policy("cycle", Some(delay), Some(interval))?));
            let (next, message) = target_profile_cycle_config_edit(cfg, key, profile, control, repeat, &operation)?;
            next.save(path)?;
            Ok((message, Some(next)))
        }
        ["shared-cycle-config", profile, group, control, mode, "replace", replacement @ ..] => {
            let operation = ["replace"].into_iter().chain(replacement.iter().copied()).collect::<Vec<_>>();
            let repeat = match *mode {
                "keep" => None,
                "inherit" => Some(None),
                "native" | "none" => Some(Some(cycle_repeat_policy(mode, None, None)?)),
                _ => return Err("expected keep, inherit, native, none, or cycle DELAY INTERVAL".into()),
            };
            let (next, message) = shared_cycle_config_edit(cfg, profile, group, control, repeat, &operation)?;
            next.save(path)?;
            Ok((message, Some(next)))
        }
        ["shared-cycle-config", profile, group, control, "cycle", delay, interval, "replace", replacement @ ..] => {
            let operation = ["replace"].into_iter().chain(replacement.iter().copied()).collect::<Vec<_>>();
            let repeat = Some(Some(cycle_repeat_policy("cycle", Some(delay), Some(interval))?));
            let (next, message) = shared_cycle_config_edit(cfg, profile, group, control, repeat, &operation)?;
            next.save(path)?;
            Ok((message, Some(next)))
        }
        ["shared-bind", profile, group, control, value] => {
            let next = target_shared_binding_repeat_edit(cfg, profile, group, control, Some(value), None)?;
            next.save(path)?;
            Ok((format!("saved shared binding {profile}/{group} {control} {value}"), Some(next)))
        }
        ["shared-macro", profile, group, control, operation @ ..] => {
            let (next, message) = target_macro_edit(cfg, "shared", "", profile, group, control, operation)?;
            if operation == ["list"] {
                Ok((message, None))
            } else {
                next.save(path)?;
                Ok((message, Some(next)))
            }
        }
        ["shared-bind", profile, group, control, value, "repeat", "inherit"] => {
            let next = target_shared_binding_repeat_edit(cfg, profile, group, control, Some(value), Some(None))?;
            next.save(path)?;
            Ok((format!("saved shared binding {profile}/{group} {control} with inherited repeat"), Some(next)))
        }
        ["shared-bind", profile, group, control, value, "repeat", "disable"] => {
            let policy = crate::config::RepeatPolicy { repeat_enabled: false, repeat_delay_ms: 300, repeat_interval_ms: 100 };
            let next = target_shared_binding_repeat_edit(cfg, profile, group, control, Some(value), Some(Some(policy)))?;
            next.save(path)?;
            Ok((format!("saved shared binding {profile}/{group} {control} with repeat disabled"), Some(next)))
        }
        ["shared-bind", profile, group, control, value, "repeat", "enable", delay, interval] => {
            let policy = crate::config::RepeatPolicy::enabled(delay.parse()?, interval.parse()?);
            let next = target_shared_binding_repeat_edit(cfg, profile, group, control, Some(value), Some(Some(policy)))?;
            next.save(path)?;
            Ok((format!("saved shared binding {profile}/{group} {control} with repeat ({delay} ms delay, {interval} ms interval)"), Some(next)))
        }
        ["shared-disable-binding", profile, group, control] => {
            let next = target_shared_binding_repeat_edit(cfg, profile, group, control, Some("disabled"), None)?;
            next.save(path)?;
            Ok((format!("disabled shared binding {profile}/{group} {control}"), Some(next)))
        }
        ["shared-unbind", profile, group, control] => {
            let next = target_shared_binding_repeat_edit(cfg, profile, group, control, None, Some(None))?;
            next.save(path)?;
            Ok((format!("removed shared binding {profile}/{group} {control}"), Some(next)))
        }
        ["bind", key, control, value] => {
            let next = target_binding_edit(cfg, key, control, Some(value))?;
            next.save(path)?;
            Ok((format!("saved device binding {key} {control} {value}"), Some(next)))
        }
        ["macro", key, control, operation @ ..] => {
            let (next, message) = target_macro_edit(cfg, "device", key, "", "", control, operation)?;
            if operation == ["list"] {
                Ok((message, None))
            } else {
                next.save(path)?;
                Ok((message, Some(next)))
            }
        }
        ["cycle", key, control, "list"] => {
            let entry = cfg.devices.iter().flatten().find(|d| d.id == *key).ok_or("device is not saved")?;
            let effective = entry.configuration(cfg);
            let group = effective.profiles.iter().find(|p| p.name == effective.active_profile).and_then(|p| p.groups.iter().find(|g| g.name == p.group)).ok_or("missing active group")?;
            let source = if entry.disabled_cycles.contains(*control) { "disabled by device override" } else if entry.cycles.contains_key(*control) { "device override" } else if cfg.profiles.iter().find(|p| p.name == entry.profile).and_then(|p| p.groups.iter().find(|g| entry.group.as_ref().is_none_or(|name| &g.name == name) && g.name == p.group).or_else(|| p.groups.iter().find(|g| entry.group.as_ref().is_some_and(|name| &g.name == name)))).is_some_and(|g| g.cycles.contains_key(*control)) { "inherited profile" } else { "no cycle" };
            let body = group.cycles.get(*control).map_or_else(|| if entry.disabled_cycles.contains(*control) { format!("{control}: cycle disabled by device override; ordinary binding or native passthrough is effective") } else { format!("{control}: no cycle") }, |actions| format!("{control} cycle (runtime starts at action 1; {source}):\n{}", actions.iter().enumerate().map(|(i,a)| format!("  {}. {a}", i+1)).collect::<Vec<_>>().join("\n")));
            Ok((body, None))
        }
        ["cycle", key, control, operation @ ..] => {
            let (next, message) = target_cycle_edit(cfg, key, control, operation)?;
            next.save(path)?;
            Ok((message, Some(next)))
        }
        ["cycle-repeat", key, control, "inherit"] => {
            let next = target_cycle_repeat_edit(cfg, key, control, None)?;
            next.save(path)?;
            Ok((format!("restored inherited cycle repeat mode for {key} {control}"), Some(next)))
        }
        ["cycle-repeat", key, control, mode @ ("native" | "none")] => {
            let next = target_cycle_repeat_edit(cfg, key, control, Some(cycle_repeat_policy(mode, None, None)?))?;
            next.save(path)?;
            Ok((format!("saved {mode} cycle repeat mode for {key} {control}"), Some(next)))
        }
        ["cycle-repeat", key, control, "cycle"] => {
            let next = target_cycle_repeat_edit(
                cfg,
                key,
                control,
                Some(cycle_repeat_policy("cycle", None, None)?),
            )?;
            next.save(path)?;
            Ok((format!("saved cycle repeat for {key} {control} (300 ms delay, 100 ms interval)"), Some(next)))
        }
        ["cycle-repeat", key, control, "cycle", delay, interval] => {
            let next = target_cycle_repeat_edit(cfg, key, control, Some(cycle_repeat_policy("cycle", Some(delay), Some(interval))?))?;
            next.save(path)?;
            Ok((format!("saved cycle repeat for {key} {control} ({delay} ms delay, {interval} ms interval)"), Some(next)))
        }
        ["cycle-config", key, control, "keep", "replace", replacement @ ..] => {
            let args = ["replace"].into_iter().chain(replacement.iter().copied()).collect::<Vec<_>>();
            let (next, message) = target_cycle_config_edit(cfg, key, control, &args, None)?;
            next.save(path)?;
            Ok((format!("{message}; cycle repeat mode kept"), Some(next)))
        }
        ["cycle-config", key, control, "inherit", "replace", replacement @ ..] => {
            let policy = Some(None);
            let args = ["replace"].into_iter().chain(replacement.iter().copied()).collect::<Vec<_>>();
            let (next, message) = target_cycle_config_edit(cfg, key, control, &args, policy)?;
            next.save(path)?;
            Ok((format!("{message}; cycle repeat mode inherited"), Some(next)))
        }
        ["cycle-config", key, control, mode @ ("native" | "none"), "replace", replacement @ ..] => {
            let policy = Some(Some(cycle_repeat_policy(mode, None, None)?));
            let args = ["replace"].into_iter().chain(replacement.iter().copied()).collect::<Vec<_>>();
            let (next, message) = target_cycle_config_edit(cfg, key, control, &args, policy)?;
            next.save(path)?;
            Ok((format!("{message}; cycle repeat mode set to {mode}"), Some(next)))
        }
        ["cycle-config", key, control, "cycle", delay, interval, "replace", replacement @ ..] => {
            let policy = Some(Some(cycle_repeat_policy("cycle", Some(delay), Some(interval))?));
            let args = ["replace"].into_iter().chain(replacement.iter().copied()).collect::<Vec<_>>();
            let (next, message) = target_cycle_config_edit(cfg, key, control, &args, policy)?;
            next.save(path)?;
            Ok((format!("{message}; cycle repeat enabled ({delay} ms delay, {interval} ms interval)"), Some(next)))
        }
        ["bind", key, control, value, "repeat", "keep"] => {
            let next = target_binding_repeat_edit(cfg, key, control, value, None)?;
            next.save(path)?;
            Ok((format!("saved device binding {key} {control} {value} (repeat kept)"), Some(next)))
        }
        ["bind", key, control, value, "repeat", "inherit"] => {
            let next = target_binding_repeat_edit(cfg, key, control, value, Some(None))?;
            next.save(path)?;
            Ok((format!("saved device binding {key} {control} {value} (repeat inherited)"), Some(next)))
        }
        ["bind", key, control, value, "repeat", "disable"] => {
            let policy = crate::config::RepeatPolicy { repeat_enabled: false, repeat_delay_ms: 300, repeat_interval_ms: 100 };
            let next = target_binding_repeat_edit(cfg, key, control, value, Some(Some(policy)))?;
            next.save(path)?;
            Ok((format!("saved device binding {key} {control} with repeat disabled"), Some(next)))
        }
        ["bind", key, control, value, "repeat", "enable", delay, interval] => {
            let delay: u32 = delay.parse()?;
            let interval: u32 = interval.parse()?;
            let policy = crate::config::RepeatPolicy::enabled(delay, interval);
            let next = target_binding_repeat_edit(cfg, key, control, value, Some(Some(policy)))?;
            next.save(path)?;
            Ok((format!("saved device binding {key} {control} with repeat ({delay} ms delay, {interval} ms interval)"), Some(next)))
        }
        ["disable-binding", key, control] => {
            let next = target_binding_edit(cfg, key, control, Some("disabled"))?;
            next.save(path)?;
            Ok((format!("saved disabled device binding {key} {control}"), Some(next)))
        }
        ["unbind" | "inherit-binding", key, control] => {
            let next = target_binding_edit(cfg, key, control, None)?;
            next.save(path)?;
            Ok((format!("saved inherited device binding {key} {control}"), Some(next)))
        }
        ["repeat", key, control, "inherit"] => {
            let next = target_repeat_edit(cfg, key, control, None)?;
            next.save(path)?;
            Ok((format!("saved inherited repeat policy {key} {control}"), Some(next)))
        }
        ["repeat", key, control, "disable"] => {
            let next = target_repeat_edit(
                cfg,
                key,
                control,
                Some(crate::config::RepeatPolicy {
                    repeat_enabled: false,
                    repeat_delay_ms: 300,
                    repeat_interval_ms: 100,
                }),
            )?;
            next.save(path)?;
            Ok((format!("disabled repeat for {key} {control}"), Some(next)))
        }
        ["repeat", key, control, "enable"] => {
            let next = target_repeat_edit(
                cfg,
                key,
                control,
                Some(crate::config::RepeatPolicy::enabled(300, 100)),
            )?;
            next.save(path)?;
            Ok((format!("enabled repeat for {key} {control} (300 ms delay, 100 ms interval)"), Some(next)))
        }
        ["repeat", key, control, delay, interval] => {
            let delay = delay.parse()?;
            let interval = interval.parse()?;
            let next = target_repeat_edit(
                cfg,
                key,
                control,
                Some(crate::config::RepeatPolicy::enabled(delay, interval)),
            )?;
            next.save(path)?;
            Ok((format!("enabled repeat for {key} {control} ({delay} ms delay, {interval} ms interval)"), Some(next)))
        }
        [kind @ ("profile"|"group"|"dial"|"reversal-ms"),key,value]=>{
            let next=target_edit(cfg,key,kind,value)?;
            next.save(path)?;
            Ok((format!("saved device {kind} {key} {value}"),Some(next)))
        }
        ["driver-mode", key, value @ ("standard-hid" | "standard" | "vendor")] => {
            let next = target_remote_mode_edit(cfg, key, value)?;
            next.save(path)?;
            Ok((
                format!(
                    "saved {} driver mode for {key}; the active device session will be replaced safely",
                    if *value == "vendor" { "Vendor Mode" } else { "Standard HID" }
                ),
                Some(next),
            ))
        }
        ["preview",key]=>{
            use crate::{engine::Engine,hardware::{inventory::{scan_sysfs,Input,Control},keyboard}};
            let snapshot=scan_sysfs(root)?;
            let device=lookup(&snapshot,key)?;
            let prefix=if device.function.is_some(){"Receiver-bound stream only · "}else{""};

            let effective=cfg.devices.iter().flatten().find(|p|p.id==*key).map_or_else(||cfg.clone(),|p|p.configuration(cfg));
            if driver(device)?==RemoteDriver::BLUETOOTH_ID{
                let engine=Engine::new(effective);
                let (p,g,m)=engine.indices();
                let profile=&engine.cfg.profiles[p];
                let mode=&profile.modes[m];
                let mut out=display::listing(cfg,&snapshot,Some(key),root)?;
                out.push_str(&format!(
                    "Preview only · profile={} group={} dial={} dial_ms={} center={} confirmations={}\n",
                    profile.name,
                    profile.groups[g].name,
                    profile.modes[m].name,
                    profile.dial_reversal_ms,
                    profile.center,
                    profile.dial_confirmations
                ));
                for n in 1..=10{
                    let control=format!("K{n}");
                    let binding=profile.groups[g].buttons.get(&control).map(String::as_str).unwrap_or("unbound");
                    out.push_str(&format!("{control} -> {binding}\n"));
                }
                out.push_str(&format!("+ -> {}\n- -> {}\n",mode.clockwise,mode.counterclockwise));
                return Ok((out,None));
            }
            if driver(device)?==Mouse::ID{return Ok((format!("{prefix}{}",display::mouse_preview(device,&effective)?),None));}
            let interface=keyboard::interface(device)?.ok_or("preview requires an isolated USB keyboard or mouse")?;
            let mut rows=vec![format!("{prefix}Synthetic preview of {} · no grab or execution · unmapped keys pass through",interface.node.display())];
            for &control in interface.capabilities.keys_and_buttons.as_ref().unwrap(){
                let Control::Key(n)=control else {continue};
                let mut engine=Engine::new(effective.clone());
                let (action,down)=engine.keyboard(Input::Press(control),0)?;
                let (_,up)=engine.keyboard(Input::Release(control),1)?;
                if let Some(action)=action {rows.push(format!("{:?} -> {action} {down:?} {up:?}",evdev::KeyCode(n)));}
            }
            Ok((rows.join("\n"),None))
        }
        [] | ["inspect", _] => Ok((
            listing(
                cfg,
                &crate::hardware::inventory::scan_sysfs(root)?,
                args.get(1).copied(),
                root,
            )?,
            None,
        )),
        [op @ ("enable" | "disable" | "forget"), key]
        | [op @ "enable", key, "--allow-location-identity"] => {
            let snapshot = if *op == "enable" {
                crate::hardware::inventory::scan_sysfs(root)?
            } else {
                Inventory::default()
            };
            let policy = if args.len() == 3 {
                IdentityPolicy::Location
            } else {
                IdentityPolicy::Serial
            };
            let next = edit_with_policy(cfg, &snapshot, op, key, policy)?;
            next.save(path)?;
            Ok((format!("managed · {op} {key} saved"), Some(next)))
        }
        _ => Err(
            "usage: afsun devices inspect|preview|enable|disable|forget ID; profile|group|dial ID VALUE; driver-mode ID standard-hid|vendor; reversal-ms ID VALUE|inherit; bind ID CONTROL ACTION; cycle ID CONTROL list|add|set|move|remove|replace|inherit|disable; disable-binding ID CONTROL; unbind ID CONTROL; repeat ID CONTROL enable|disable|inherit; or repeat ID CONTROL DELAY_MS INTERVAL_MS"
                .into(),
        ),
    }
}
