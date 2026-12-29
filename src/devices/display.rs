//! Render a snapshot without opening any input stream.
use super::{IdentityPolicy, SavedDevice, id, name};
use crate::{
    Result,
    config::Config,
    hardware::{
        RemoteDriver,
        inventory::{Device, Driver, Evidence, Identification, Inventory},
        is_remote,
        keyboard::{self, Keyboard},
        mouse::{self, Mouse},
        raw_node, raw_nodes, verified,
    },
};
use std::collections::BTreeSet;
use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
};

fn access(path: &Path, mode: i32) -> &'static str {
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) else {
        return "Unknown";
    };
    // SAFETY: the string remains valid for the duration of this metadata check.
    if unsafe { libc::access(path.as_ptr(), mode) } == 0 {
        "available"
    } else {
        "unavailable"
    }
}

fn transport(bus: Option<u16>) -> &'static str {
    match bus {
        Some(3) => "USB",
        Some(5) => "Bluetooth",
        Some(6) => "Virtual",
        Some(0x11) => "i8042",
        _ => "Unknown",
    }
}

fn capabilities(interface: &crate::hardware::inventory::Interface) -> String {
    use crate::hardware::inventory::Control;
    let c = &interface.capabilities;
    let mut parts = vec![];
    if let Some(keys) = &c.keys_and_buttons {
        let n = keys.iter().filter(|k| matches!(k, Control::Key(_))).count();
        parts.push(format!("keys={n} buttons={}", keys.len() - n));
    }
    if let Some(axes) = c.wheels() {
        for axis in axes {
            parts.push(format!("{axis:?}"));
        }
    }
    if let Some(abs) = &c.absolute_axes
        && !abs.is_empty()
    {
        parts.push(format!("absolute_axes={}", abs.len()));
    }
    if parts.is_empty() {
        "Unknown".into()
    } else {
        parts.join(" ")
    }
}

fn receiver_heading(d: &Device, seen: &mut BTreeSet<PathBuf>, out: &mut String) {
    if let Some(role) = d.function {
        if seen.insert(d.parent.clone()) {
            out.push_str("MOSART USB wireless receiver 062a:4101 · receiver-bound streams only · paired units unknown\n");
        }
        let label = match role {
            crate::hardware::receiver::Function::Keyboard => "Keyboard candidate",
            crate::hardware::receiver::Function::Mouse => "Mouse candidate",
            crate::hardware::receiver::Function::Other => "Unmanaged siblings",
        };
        write!(out, "  └ {label} · ").unwrap();
    }
}

fn append_remote_capabilities(out: &mut String, d: &Device, mode: super::RemoteMode, source: &str) {
    if matches!(
        crate::hardware::driver(d).as_deref(),
        Ok(RemoteDriver::ID | RemoteDriver::BLUETOOTH_ID)
    ) {
        writeln!(
            out,
            "  Configured remote controls · {} · {source}",
            crate::devices::remote_controls(mode)
        )
        .unwrap();
    }
}

fn describe(d: &Device, raw: &[(PathBuf, PathBuf)], out: &mut String) {
    let bt = d.identity.bus == Some(5);
    let matches = if bt {
        Ok(RemoteDriver::managed_interface(d)
            .ok()
            .map(|(node, _)| (node, d.parent.clone()))
            .into_iter()
            .collect())
    } else {
        verified(d)
    };
    let keyboard = keyboard::interface(d);
    let pointer = if matches!(keyboard, Ok(None)) {
        mouse::interface(d)
    } else {
        Ok(None)
    };
    let status = match &matches {
        _ if matches!(pointer, Ok(Some(_))) => "supported",
        _ if matches!(keyboard, Ok(Some(_))) => "supported",
        Err(_) => "Unknown",
        _ if d.identity.bus.is_none()
            || d.identity.vendor.is_none()
            || d.identity.product.is_none() =>
        {
            "Unknown"
        }
        Ok(n) if n.len() == 1 => "supported",
        Ok(n) if n.len() > 1 => "ambiguous",
        _ => "unsupported",
    };
    let pair = matches
        .as_ref()
        .ok()
        .filter(|n| n.len() == 1)
        .map(|n| &n[0]);
    let driver = if matches!(pointer, Ok(Some(_))) {
        Mouse::ID
    } else if matches!(keyboard, Ok(Some(_))) {
        Keyboard::ID
    } else if bt && pair.is_some() {
        RemoteDriver::BLUETOOTH_ID
    } else if pair.is_some() {
        RemoteDriver::ID
    } else {
        "Unknown"
    };
    let model = match (d.identity.vendor, d.identity.product) {
        (Some(v), Some(p)) => format!("{v:04x}:{p:04x}"),
        _ => "Unknown".into(),
    };
    writeln!(
        out,
        "{}  {}  {model}  {status}  driver={driver}",
        name(d),
        transport(d.identity.bus)
    )
    .unwrap();
    if bt {
        out.push_str("  Native Bluetooth · no port matching\n");
        if pair.is_some() {
            out.push_str("  Shortcut Remote descriptor verified · read access required for keyboard and shared HID · separate USB selection\n");
        }
    }
    match &pointer {
        Err(e) => writeln!(out, "  Cannot isolate mouse: {e}").unwrap(),
        Ok(Some(i)) => writeln!(
            out,
            "  USB mouse · live grab only {} · uinput={} · X/Y unchanged",
            i.node.display(),
            access(Path::new("/dev/uinput"), libc::R_OK | libc::W_OK)
        )
        .unwrap(),
        _ => (),
    }
    match &keyboard {
        Err(e) => writeln!(out, "  Cannot isolate keyboard: {e}").unwrap(),
        Ok(Some(i)) => writeln!(
            out,
            "  USB keyboard · live grab only {} · uinput={} · unmapped keys pass through",
            i.node.display(),
            access(Path::new("/dev/uinput"), libc::R_OK | libc::W_OK)
        )
        .unwrap(),
        _ => (),
    }
    match &d.identification {
        Identification::Ambiguous if d.identity.candidate().is_none() => {
            out.push_str("  Insufficient identity information\n")
        }
        Identification::Ambiguous => out.push_str("  Ambiguous identity · selection paused\n"),
        Identification::Candidate(candidate) => {
            match &candidate.evidence {
                Evidence::BluetoothObservation(_) => out.push_str(
                    "  HID_UNIQ matches input uniq · unique in scan · address may change after re-pairing\n",
                ),
                Evidence::Serial(_) => {
                    out.push_str("  Serial-based identity · unique in this scan\n")
                }
                Evidence::Location(path) => {
                    writeln!(
                        out,
                        "  Location-based match · {} · identifies a port, not a unit",
                        path.escape_debug()
                    )
                    .unwrap();
                    if crate::hardware::driver(d).is_ok() {
                        writeln!(out,"  Explicit enrollment: afsun devices enable {} --allow-location-identity",id(d).unwrap()).unwrap();
                    }
                }
            }
        }
    }
    let mut required_raw = None;
    if let Some((_, hid)) = pair {
        required_raw = raw_node(hid).ok();
        writeln!(
            out,
            "  Shortcut remote · uinput={}",
            access(Path::new("/dev/uinput"), libc::R_OK | libc::W_OK)
        )
        .unwrap();
        if required_raw.is_none() {
            out.push_str("  HID reports unavailable or ambiguous\n");
        }
    }
    for i in &d.interfaces {
        let role = if matches!(&pointer,Ok(Some(m)) if m.node==i.node) {
            "Mouse (live grab target)"
        } else if pair.is_some_and(|(node, _)| node == &i.node)
            || matches!(&keyboard,Ok(Some(k)) if k.node==i.node)
        {
            "Keyboard (live grab target)"
        } else {
            "Unknown"
        };
        writeln!(
            out,
            "  {}  evdev · {role} · {}  read={}  {}",
            i.node.display(),
            capabilities(i),
            access(&i.node, libc::R_OK),
            i.name.as_deref().unwrap_or("Unknown").escape_debug()
        )
        .unwrap();
    }
    for (node, parent) in raw {
        if parent.starts_with(&d.parent)
            && d.function.is_none_or(|role| {
                role != crate::hardware::receiver::Function::Other
                    && d.interfaces.iter().any(|i| i.sysfs.starts_with(parent))
            })
        {
            let role = if bt && required_raw.as_ref() == Some(node) {
                "Shared remote HID (report 6)"
            } else if required_raw.as_ref() == Some(node) {
                "Remote reports"
            } else {
                "Unknown"
            };
            writeln!(
                out,
                "  {}  hidraw · {role}  read={}",
                node.display(),
                access(node, libc::R_OK)
            )
            .unwrap();
        }
    }
}

pub fn discovery(snapshot: &Inventory, root: &Path) -> String {
    discovery_with_config(snapshot, root, None)
}

pub fn discovery_with_config(snapshot: &Inventory, root: &Path, cfg: Option<&Config>) -> String {
    let raw = raw_nodes(root);
    let mut out = String::new();
    let mut parents = BTreeSet::new();
    for d in &snapshot.devices {
        receiver_heading(d, &mut parents, &mut out);
        describe(d, &raw, &mut out);
        let saved = id(d).and_then(|key| {
            cfg.and_then(|config| {
                config
                    .devices
                    .iter()
                    .flatten()
                    .find(|saved| saved.id == key)
            })
        });
        append_remote_capabilities(
            &mut out,
            d,
            saved.map_or(super::RemoteMode::StandardHid, |device| device.remote_mode),
            if saved.is_some() {
                "configured mode; interface currently discovered"
            } else {
                "Standard HID default; not enrolled"
            },
        );
    }
    for (path, parent) in raw {
        if !snapshot
            .devices
            .iter()
            .any(|d| parent.starts_with(&d.parent))
            && is_remote(&parent)
        {
            writeln!(
                out,
                "Unknown  USB  Unknown\n  {}  hidraw · Unknown",
                path.display()
            )
            .unwrap();
        }
    }
    if out.is_empty() {
        out.push_str("No input devices found\n");
    }
    if !snapshot.issues.is_empty() {
        writeln!(out, "{} incomplete sysfs entries", snapshot.issues.len()).unwrap();
    }
    out
}

fn preferences(out: &mut String, cfg: &Config, saved: Option<&SavedDevice>) {
    if let Some(s) = saved {
        let effective = s.configuration(cfg);
        let profile = effective
            .profiles
            .iter()
            .find(|p| p.name == effective.active_profile);
        let group = profile.map(|p| p.group.as_str()).unwrap_or("unknown");
        let group_source = if s.group.is_some() {
            "device override"
        } else {
            "profile inherited"
        };
        let dial = profile.map(|p| p.mode.as_str()).unwrap_or("unknown");
        let dial_source = if s.dial.is_some() {
            "device override"
        } else {
            "profile inherited"
        };
        let (reversal, source) = if s.driver == Mouse::ID {
            (
                effective.wheel_reversal_ms,
                if s.reversal_ms.is_some() {
                    "device override"
                } else if cfg.wheel_reversal_is_default {
                    "application default"
                } else {
                    "shared configuration"
                },
            )
        } else if s.driver == RemoteDriver::ID || s.driver == RemoteDriver::BLUETOOTH_ID {
            (
                profile.map(|p| p.dial_reversal_ms).unwrap_or_default(),
                if s.reversal_ms.is_some() {
                    "device override"
                } else if profile.is_some_and(|p| p.dial_reversal_is_default) {
                    "application default"
                } else {
                    "profile value"
                },
            )
        } else {
            (0, "not applicable")
        };
        writeln!(
            out,
            "  {}  policy={}  profile={}  group={} ({})  dial={} ({})  reversal_ms={} source={}  bindings={}  saved name={}",
            if s.enabled { "enabled" } else { "disabled" },
            match s.identity_policy {
                IdentityPolicy::Serial => "serial",
                IdentityPolicy::Bluetooth => "bluetooth",
                IdentityPolicy::Location => "location",
            },
            s.profile,
            group,
            group_source,
            if s.driver == RemoteDriver::ID || s.driver == RemoteDriver::BLUETOOTH_ID {
                dial
            } else {
                "not applicable"
            },
            dial_source,
            if source == "not applicable" { "not applicable".into() } else { format!("{reversal} ms") },
            source,
            s.bindings.len(),
            s.name
        )
        .unwrap();
        if s.driver == RemoteDriver::ID || s.driver == RemoteDriver::BLUETOOTH_ID {
            writeln!(
                out,
                "  driver_mode={}{}",
                match s.remote_mode {
                    super::RemoteMode::StandardHid => "standard-hid",
                    super::RemoteMode::Vendor => "vendor",
                },
                if s.remote_mode == super::RemoteMode::Vendor {
                    " · K11 available"
                } else {
                    ""
                }
            )
            .unwrap();
        }
        let selectable = if s.profile_order.is_empty() {
            cfg.profiles
                .iter()
                .map(|profile| profile.name.clone())
                .collect::<Vec<_>>()
        } else {
            s.profile_order.clone()
        };
        writeln!(
            out,
            "  available_profiles={} (active saved={})",
            selectable.join(", "),
            s.profile
        )
        .unwrap();
        for (control, action) in &s.bindings {
            writeln!(out, "    device binding override {control} -> {action}").unwrap();
        }
        for (control, macro_) in &s.macros {
            writeln!(
                out,
                "    device macro override {control}:\n{}",
                super::macro_description(macro_)
            )
            .unwrap();
        }
        for (profile_name, override_) in &s.profile_overrides {
            let mut details = Vec::new();
            if !override_.bindings.is_empty() {
                details.push(format!("{} bindings", override_.bindings.len()));
            }
            if !override_.repeat.is_empty() {
                details.push(format!("{} repeat policies", override_.repeat.len()));
            }
            if !override_.cycles.is_empty() || !override_.disabled_cycles.is_empty() {
                details.push(format!(
                    "{} cycle settings",
                    override_.cycles.len() + override_.disabled_cycles.len()
                ));
            }
            if !override_.macros.is_empty() {
                details.push(format!("{} macros", override_.macros.len()));
            }
            if let Some(group) = &override_.group {
                details.push(format!("group={group}"));
            }
            if let Some(dial) = &override_.dial {
                details.push(format!("dial={dial}"));
            }
            if let Some(ms) = override_.reversal_ms {
                details.push(format!("reversal_ms={ms}"));
            }
            writeln!(
                out,
                "    device-profile override {profile_name}: {}",
                if details.is_empty() {
                    "empty".into()
                } else {
                    details.join(", ")
                }
            )
            .unwrap();
            for (control, action) in &override_.bindings {
                writeln!(out, "      {control} -> {action}").unwrap();
            }
            for (control, macro_) in &override_.macros {
                writeln!(
                    out,
                    "      {control} macro:\n{}",
                    super::macro_description(macro_)
                )
                .unwrap();
            }
        }
        for (control, repeat) in &s.repeat {
            writeln!(
                out,
                "    device repeat override {control} enabled={} delay_ms={} interval_ms={}",
                repeat.repeat_enabled, repeat.repeat_delay_ms, repeat.repeat_interval_ms
            )
            .unwrap();
        }
    } else {
        out.push_str("  disabled  profile=none  unsaved\n");
    }
}

pub fn listing(
    cfg: &Config,
    snapshot: &Inventory,
    filter: Option<&str>,
    root: &Path,
) -> Result<String> {
    let raw = raw_nodes(root);
    let mut out = String::new();
    let mut seen = BTreeSet::new();
    let mut parents = BTreeSet::new();
    for (index, d) in snapshot.devices.iter().enumerate() {
        let key = id(d).unwrap_or_else(|| format!("unknown-{}", index + 1));
        if filter.is_some_and(|f| f != key) {
            continue;
        }
        let saved = cfg.devices.iter().flatten().find(|s| s.id == key);
        receiver_heading(d, &mut parents, &mut out);
        writeln!(out, "{key}  connected").unwrap();
        describe(d, &raw, &mut out);
        append_remote_capabilities(
            &mut out,
            d,
            saved.map_or(super::RemoteMode::StandardHid, |device| device.remote_mode),
            if saved.is_some() {
                "configured mode; interface currently discovered"
            } else {
                "Standard HID default; not enrolled"
            },
        );
        preferences(&mut out, cfg, saved);
        if filter.is_some()
            && let Some(saved) = saved
        {
            effective_binding_details(&mut out, cfg, saved);
        }
        seen.insert(key);
    }
    for s in cfg.devices.iter().flatten() {
        if !seen.contains(&s.id) && filter.is_none_or(|f| f == s.id) {
            writeln!(
                out,
                "{}  disconnected  {}  {}  driver={}  capabilities=Unknown  access=Unknown",
                s.id,
                s.name,
                transport(s.id.get(..4).and_then(|v| u16::from_str_radix(v, 16).ok())),
                s.driver
            )
            .unwrap();
            if s.driver == RemoteDriver::ID || s.driver == RemoteDriver::BLUETOOTH_ID {
                writeln!(
                    out,
                    "  Configured remote controls · {} · disconnected; runtime controls unavailable",
                    crate::devices::remote_controls(s.remote_mode)
                )
                .unwrap();
            }
            preferences(&mut out, cfg, Some(s));
            if filter.is_some() {
                effective_binding_details(&mut out, cfg, s);
            }
        }
    }
    if out.is_empty() && filter.is_some() {
        return Err("unknown device ID".into());
    }
    let mode = if cfg.devices.is_some() {
        "managed"
    } else {
        "legacy (single remote automatic, no saved selections)"
    };
    if out.is_empty() {
        out.push_str("No input devices found\n");
    }
    if !snapshot.issues.is_empty() {
        writeln!(out, "{} incomplete sysfs entries", snapshot.issues.len()).unwrap();
    }
    Ok(format!("mode={mode}\n{out}"))
}

fn effective_binding_details(out: &mut String, cfg: &Config, saved: &SavedDevice) {
    let effective = saved.configuration(cfg);
    let Some(profile) = effective
        .profiles
        .iter()
        .find(|profile| profile.name == effective.active_profile)
    else {
        return;
    };
    let Some(group) = profile
        .groups
        .iter()
        .find(|group| group.name == profile.group)
    else {
        return;
    };
    let override_ = saved.profile_overrides.get(&profile.name);
    let mut controls = BTreeSet::new();
    controls.extend(group.buttons.keys().cloned());
    controls.extend(group.cycles.keys().cloned());
    controls.extend(group.macros.keys().cloned());
    controls.extend(saved.bindings.keys().cloned());
    controls.extend(saved.cycles.keys().cloned());
    controls.extend(saved.macros.keys().cloned());
    if let Some(override_) = override_ {
        controls.extend(override_.bindings.keys().cloned());
        controls.extend(override_.cycles.keys().cloned());
        controls.extend(override_.macros.keys().cloned());
    }
    if controls.is_empty() {
        return;
    }
    writeln!(
        out,
        "  Effective bindings · profile={} · group={}",
        profile.name, group.name
    )
    .unwrap();
    for control in controls {
        if control == "DIAL_PRESS" && saved.remote_mode != super::RemoteMode::Vendor {
            continue;
        }
        if let Some(macro_) = group.macros.get(&control) {
            let source = if override_.is_some_and(|item| item.macros.contains_key(&control)) {
                "device/profile"
            } else if saved.macros.contains_key(&control) {
                "device/all profiles"
            } else {
                "shared profile"
            };
            writeln!(
                out,
                "    {control} = sequential macro [{source}]\n{}",
                super::macro_description(macro_)
            )
            .unwrap();
            continue;
        }
        let profile_cycle = override_.and_then(|item| item.cycles.get(&control));
        let global_cycle = saved.cycles.get(&control);
        let shared_cycle = group.cycles.get(&control);
        let profile_disabled =
            override_.is_some_and(|item| item.disabled_cycles.contains(&control));
        let global_disabled = saved.disabled_cycles.contains(&control);
        if let Some(actions) = profile_cycle {
            writeln!(
                out,
                "    {control} = {}  [device/profile]",
                actions.join(" → ")
            )
            .unwrap();
        } else if let Some(actions) = global_cycle {
            writeln!(
                out,
                "    {control} = {}  [device/all profiles]",
                actions.join(" → ")
            )
            .unwrap();
        } else if !profile_disabled
            && !global_disabled
            && let Some(actions) = shared_cycle
        {
            writeln!(
                out,
                "    {control} = {}  [shared profile]",
                actions.join(" → ")
            )
            .unwrap();
        } else {
            let (action, source) =
                if let Some(action) = override_.and_then(|item| item.bindings.get(&control)) {
                    (action.as_str(), "device/profile")
                } else if let Some(action) = saved.bindings.get(&control) {
                    (action.as_str(), "device/all profiles")
                } else if let Some(action) = group.buttons.get(&control) {
                    (action.as_str(), "shared profile")
                } else {
                    continue;
                };
            writeln!(out, "    {control} = {action}  [{source}]").unwrap();
        }
    }
}

pub(super) fn mouse_preview(d: &Device, cfg: &Config) -> Result<String> {
    use crate::{
        engine::{Engine, mouse::direction},
        hardware::inventory::Control,
    };
    let i = mouse::interface(d)?.ok_or("no verified mouse")?;
    let engine = Engine::new(cfg.clone());
    let (p, g, _) = engine.indices();
    let bindings = &cfg.profiles[p].groups[g].buttons;
    let mut out = format!(
        "Mouse preview · no grab or execution\n{} read={} (live grab target) · /dev/uinput read/write={}\nX/Y pass through unchanged · reversal filter {} ms on native and mapped wheels (0 disables)\n",
        i.node.display(),
        access(&i.node, libc::R_OK),
        access(Path::new("/dev/uinput"), libc::R_OK | libc::W_OK),
        cfg.wheel_reversal_ms
    );
    let mut controls = BTreeSet::new();
    for key in i.capabilities.keys_and_buttons.as_ref().unwrap() {
        if let Control::Button(n) = key {
            controls.insert(format!("{:?}", evdev::KeyCode(*n)));
        }
    }
    for &axis in i.capabilities.relative_axes.as_ref().unwrap() {
        if axis > 1 {
            for sign in [-1, 1] {
                controls.insert(direction(axis, sign).into());
            }
        }
    }
    for key in controls {
        writeln!(
            out,
            "{key} -> {}",
            bindings
                .get(&key)
                .map(String::as_str)
                .unwrap_or("pass through")
        )?;
    }
    Ok(out)
}
