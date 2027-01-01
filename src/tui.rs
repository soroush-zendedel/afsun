//! Terminal presentation layer for the existing CLI, daemon IPC, configuration,
//! and permission operations. This module owns no hardware or remapping logic.
use crate::{cli, daemon, permissions, wizard};
use afsun::{Result, config::Config, hardware::inventory::Driver as _};
use std::{
    io::{self, Write},
    os::fd::AsRawFd,
};

const DASHBOARD: &[&str] = &[
    "Devices",
    "Profiles & Groups",
    "Bindings",
    "Permissions",
    "Service Management",
    "Commands & Scripts",
    "Diagnostics",
    "Settings",
    "Exit",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuAction {
    Continue,
    Select(usize),
    Cancel,
}

fn navigate(selected: usize, key: wizard::TerminalKey, len: usize) -> (usize, MenuAction) {
    match key {
        wizard::TerminalKey::Up if selected > 0 => (selected - 1, MenuAction::Continue),
        wizard::TerminalKey::Down | wizard::TerminalKey::Tab if selected + 1 < len => {
            (selected + 1, MenuAction::Continue)
        }
        wizard::TerminalKey::Enter if len > 0 => (selected, MenuAction::Select(selected)),
        wizard::TerminalKey::Escape
        | wizard::TerminalKey::CtrlC
        | wizard::TerminalKey::Char('q') => (selected, MenuAction::Cancel),
        _ => (selected, MenuAction::Continue),
    }
}

fn visible_window(selected: usize, len: usize, available_rows: usize) -> std::ops::Range<usize> {
    let visible = available_rows.max(1).min(len);
    let start = selected
        .saturating_sub(visible / 2)
        .min(len.saturating_sub(visible));
    start..start + visible
}

fn color() -> bool {
    std::env::var_os("NO_COLOR").is_none()
        && std::env::var("TERM").is_ok_and(|term| term != "dumb")
        && unsafe { libc::isatty(io::stdout().as_raw_fd()) } == 1
}

fn terminal_size() -> (usize, usize) {
    let mut size = libc::winsize {
        ws_row: 24,
        ws_col: 80,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let result = unsafe {
        libc::ioctl(
            io::stdout().as_raw_fd(),
            libc::TIOCGWINSZ,
            &mut size as *mut libc::winsize,
        )
    };
    if result == 0 && size.ws_row > 0 && size.ws_col > 0 {
        (size.ws_row as usize, size.ws_col as usize)
    } else {
        (24, 80)
    }
}

fn menu(title: &str, hint: impl AsRef<str>, items: &[String]) -> io::Result<Option<usize>> {
    let mut selected = 0;
    menu_with_selection(title, hint, items, &mut selected)
}

fn menu_with_selection(
    title: &str,
    hint: impl AsRef<str>,
    items: &[String],
    selected: &mut usize,
) -> io::Result<Option<usize>> {
    if items.is_empty() {
        return Ok(None);
    }
    let _raw = wizard::RawTerminal::enter()?;
    let mut input = wizard::TerminalInput::new(io::stdin().as_raw_fd());
    let hint = hint.as_ref();
    *selected = (*selected).min(items.len() - 1);
    loop {
        let (rows, cols) = terminal_size();
        let ansi = color();
        print!("\x1b[2J\x1b[H");
        if ansi {
            println!("\x1b[1;36mAFSUN\x1b[0m  ·  {title}");
        } else {
            println!("AFSUN  /  {title}");
        }
        println!("{hint}\n");
        let visible = visible_window(*selected, items.len(), rows.saturating_sub(7));
        for (index, item) in items
            .iter()
            .enumerate()
            .skip(visible.start)
            .take(visible.len())
        {
            let marker = if index == *selected { ">" } else { " " };
            let text = if item.chars().count() > cols.saturating_sub(5) {
                let keep = cols.saturating_sub(8).max(1);
                format!("{}…", item.chars().take(keep).collect::<String>())
            } else {
                item.clone()
            };
            if ansi && index == *selected {
                println!(
                    "\x1b[7m {marker} {text:<width$}\x1b[0m",
                    width = cols.saturating_sub(4)
                );
            } else {
                println!(" {marker} {text}");
            }
        }
        println!("\n↑/↓ or Tab move · Enter select · Esc back · Ctrl+C quit");
        io::stdout().flush()?;
        if let Some(key) = input.next(std::time::Duration::from_secs(30))? {
            let (next, action) = navigate(*selected, key, items.len());
            *selected = next;
            match action {
                MenuAction::Continue => {}
                MenuAction::Select(index) => return Ok(Some(index)),
                MenuAction::Cancel => return Ok(None),
            }
        }
    }
}

fn line(prompt: &str) -> io::Result<Option<String>> {
    wizard::line(prompt)
}

fn confirm(prompt: &str) -> io::Result<bool> {
    Ok(wizard::yes_no(&format!("{prompt} [y/N]: "))?.unwrap_or(false))
}

fn pause() {
    let _ = line("\nPress Enter to return (Escape also returns): ");
}

fn show(title: &str, body: impl AsRef<str>) {
    println!("\n{title}\n{}", body.as_ref());
    pause();
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct InventoryRecord {
    id: String,
    name: String,
    kind: String,
    transport: String,
    driver: Option<String>,
    capabilities: String,
    permission_available: bool,
    ambiguous: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DeviceRow {
    id: String,
    name: String,
    kind: String,
    transport: String,
    state: String,
    capabilities: String,
    driver: Option<String>,
    saved: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct BindingRow {
    control: String,
    action: String,
    kind: String,
    source: String,
    repeat: String,
    repeat_source: String,
    cycle_actions: Vec<String>,
    macro_definition: Option<afsun::config::MacroDefinition>,
    cycle_repeat: afsun::config::CycleRepeatPolicy,
    cycle_repeat_source: String,
}

fn binding_source_label(scope: &str, profile: &str, detail: Option<&str>) -> String {
    let base = match scope {
        "profile" => format!("Device: {profile}"),
        "device" => "Device: all profiles".into(),
        "shared" => format!("Shared: {profile}"),
        _ => "Native".into(),
    };
    match detail {
        Some(detail) => format!("{base} ({detail})"),
        None => base,
    }
}

fn choose_binding_scope(
    device: &DeviceRow,
    viewed_profile: &str,
    active_profile: Option<&str>,
    default_scope: &str,
) -> Result<Option<&'static str>> {
    let choices = vec![
        format!("This device / {viewed_profile} (recommended)"),
        "This device / all profiles".into(),
        format!("Shared profile / {viewed_profile}"),
    ];
    let active = active_profile.map_or_else(
        || "runtime profile unavailable".to_owned(),
        |profile| format!("active runtime profile: {profile}"),
    );
    let mut selected = match default_scope {
        "device" => 1,
        "shared" => 2,
        _ => 0,
    };
    let Some(choice) = menu_with_selection(
        &format!("Devices / {} / Save binding to", device.name),
        format!("viewed profile: {viewed_profile} · {active}"),
        &choices,
        &mut selected,
    )?
    else {
        return Ok(None);
    };
    Ok(Some(binding_scope_choice(choice)))
}

fn binding_scope_choice(choice: usize) -> &'static str {
    match choice {
        0 => "profile",
        1 => "device",
        _ => "shared",
    }
}

fn binding_is_cycle(binding: &BindingRow) -> bool {
    binding.kind.starts_with("Cycle") || binding.source.contains("cycle disabled")
}

fn binding_is_macro(binding: &BindingRow) -> bool {
    binding.macro_definition.is_some()
}

fn binding_destination_label(scope: &str, profile: &str) -> String {
    match scope {
        "profile" => format!("This device / {profile}"),
        "device" => "This device / all profiles".into(),
        "shared" => format!("Shared profile / {profile}"),
        _ => "Native behavior".into(),
    }
}

fn shared_affected_devices(cfg: &Config, profile: &str, group: &str) -> Vec<String> {
    cfg.devices
        .iter()
        .flatten()
        .filter(|saved| {
            let assigned = saved.profile_order.is_empty()
                || saved.profile_order.iter().any(|name| name == profile);
            let definition = cfg
                .profiles
                .iter()
                .find(|candidate| candidate.name == profile);
            let effective_group = saved
                .profile_overrides
                .get(profile)
                .and_then(|override_| override_.group.as_deref())
                .or(saved.group.as_deref())
                .or_else(|| definition.map(|definition| definition.group.as_str()));
            assigned && effective_group == Some(group)
        })
        .map(|saved| saved.name.clone())
        .collect()
}

fn binding_scope_command(
    scope: &str,
    device_id: &str,
    profile: &str,
    group: &str,
    control: &str,
    is_cycle: bool,
    disable: bool,
) -> Vec<String> {
    match (scope, is_cycle, disable) {
        ("profile", true, true) => vec![
            "profile-cycle".into(),
            device_id.into(),
            profile.into(),
            control.into(),
            "disable".into(),
        ],
        ("device", true, true) => vec![
            "cycle".into(),
            device_id.into(),
            control.into(),
            "disable".into(),
        ],
        ("profile", _, true) => vec![
            "profile-disable-binding".into(),
            device_id.into(),
            profile.into(),
            control.into(),
        ],
        ("shared", _, true) => vec![
            "shared-disable-binding".into(),
            profile.into(),
            group.into(),
            control.into(),
        ],
        (_, _, true) => vec!["disable-binding".into(), device_id.into(), control.into()],
        ("profile", true, false) => vec![
            "profile-cycle".into(),
            device_id.into(),
            profile.into(),
            control.into(),
            "inherit".into(),
        ],
        ("shared", true, false) => vec![
            "cycle".into(),
            profile.into(),
            group.into(),
            control.into(),
            "clear".into(),
        ],
        (_, true, false) => vec![
            "cycle".into(),
            device_id.into(),
            control.into(),
            "inherit".into(),
        ],
        ("profile", false, false) => vec![
            "profile-unbind".into(),
            device_id.into(),
            profile.into(),
            control.into(),
        ],
        ("shared", false, false) => vec![
            "shared-unbind".into(),
            profile.into(),
            group.into(),
            control.into(),
        ],
        (_, false, false) => vec!["unbind".into(), device_id.into(), control.into()],
    }
}

fn control_supported(driver: &str, control: &str) -> bool {
    match driver {
        afsun::hardware::RemoteDriver::ID | afsun::hardware::RemoteDriver::BLUETOOTH_ID => {
            afsun::config::button(control) || matches!(control, "+" | "-")
        }
        afsun::hardware::keyboard::Keyboard::ID => afsun::config::keyboard_key(control),
        afsun::hardware::mouse::Mouse::ID => afsun::config::mouse_control(control),
        _ => false,
    }
}

fn binding_rows_for_profile(
    cfg: &Config,
    id: &str,
    selected_profile: Option<&str>,
) -> Result<Vec<BindingRow>> {
    use std::collections::BTreeSet;
    let saved = cfg
        .devices
        .iter()
        .flatten()
        .find(|device| device.id == id)
        .ok_or("device is not saved")?;
    let profile_name = selected_profile.unwrap_or(&saved.profile);
    let profile = cfg
        .profiles
        .iter()
        .find(|profile| profile.name == profile_name)
        .ok_or("device profile is unavailable")?;
    let profile_override = saved.profile_overrides.get(profile_name);
    let group_name = profile_override
        .and_then(|override_| override_.group.as_deref())
        .or(saved.group.as_deref())
        .unwrap_or(&profile.group);
    let group = profile
        .groups
        .iter()
        .find(|group| group.name == group_name)
        .ok_or("device group is unavailable")?;
    let mut effective = saved.configuration(cfg);
    effective.active_profile = profile_name.to_owned();
    let effective_profile = effective
        .profiles
        .iter()
        .find(|candidate| candidate.name == effective.active_profile)
        .ok_or("effective profile is unavailable")?;
    let effective_group = effective_profile
        .groups
        .iter()
        .find(|candidate| candidate.name == effective_profile.group)
        .ok_or("effective group is unavailable")?;
    let mut controls = BTreeSet::new();
    controls.extend(group.buttons.keys().cloned());
    controls.extend(group.cycles.keys().cloned());
    controls.extend(group.repeat.keys().cloned());
    controls.extend(group.cycle_repeat.keys().cloned());
    controls.extend(group.macros.keys().cloned());
    controls.extend(saved.bindings.keys().cloned());
    controls.extend(saved.cycles.keys().cloned());
    controls.extend(saved.macros.keys().cloned());
    controls.extend(saved.disabled_cycles.iter().cloned());
    controls.extend(saved.repeat.keys().cloned());
    controls.extend(saved.cycle_repeat.keys().cloned());
    if let Some(override_) = profile_override {
        controls.extend(override_.bindings.keys().cloned());
        controls.extend(override_.repeat.keys().cloned());
        controls.extend(override_.cycles.keys().cloned());
        controls.extend(override_.macros.keys().cloned());
        controls.extend(override_.cycle_repeat.keys().cloned());
        controls.extend(override_.disabled_cycles.iter().cloned());
    }
    if saved.driver == afsun::hardware::RemoteDriver::ID
        || saved.driver == afsun::hardware::RemoteDriver::BLUETOOTH_ID
    {
        if saved.remote_mode == afsun::devices::RemoteMode::Vendor {
            controls.insert("DIAL_PRESS".into());
        }
        controls.extend(["+".to_owned(), "-".to_owned()]);
    }
    let remote_driver = saved.driver == afsun::hardware::RemoteDriver::ID
        || saved.driver == afsun::hardware::RemoteDriver::BLUETOOTH_ID;
    controls.retain(|control| {
        control_supported(&saved.driver, control)
            || (control == "DIAL_PRESS"
                && remote_driver
                && saved.remote_mode == afsun::devices::RemoteMode::Vendor)
    });

    Ok(controls
        .into_iter()
        .map(|control| {
            let cycle_actions = effective_group
                .cycles
                .get(&control)
                .cloned()
                .unwrap_or_default();
            let macro_definition = effective_group.macros.get(&control).cloned();
            let profile_cycle_disabled = profile_override
                .is_some_and(|override_| override_.disabled_cycles.contains(&control));
            let cycle_disabled = profile_cycle_disabled || saved.disabled_cycles.contains(&control);
            let cycle_source = if cycle_disabled {
                if profile_cycle_disabled {
                    binding_source_label("profile", profile_name, Some("cycle disabled"))
                } else {
                    binding_source_label("device", profile_name, Some("cycle disabled"))
                }
            } else if profile_override
                .is_some_and(|override_| override_.cycles.contains_key(&control))
            {
                binding_source_label("profile", profile_name, None)
            } else if saved.cycles.contains_key(&control) {
                binding_source_label("device", profile_name, None)
            } else if group.cycles.contains_key(&control) {
                binding_source_label("shared", profile_name, None)
            } else {
                "None".into()
            };
            let ordinary_action = match control.as_str() {
                "+" => effective_profile
                    .modes
                    .iter()
                    .find(|mode| mode.name == effective_profile.mode)
                    .map(|mode| mode.clockwise.as_str()),
                "-" => effective_profile
                    .modes
                    .iter()
                    .find(|mode| mode.name == effective_profile.mode)
                    .map(|mode| mode.counterclockwise.as_str()),
                _ => effective_group.buttons.get(&control).map(String::as_str),
            };
            let cycle_active = !cycle_actions.is_empty() && !cycle_disabled;
            let macro_source = if profile_override
                .is_some_and(|override_| override_.macros.contains_key(&control))
            {
                binding_source_label("profile", profile_name, None)
            } else if saved.macros.contains_key(&control) {
                binding_source_label("device", profile_name, None)
            } else if group.macros.contains_key(&control) {
                binding_source_label("shared", profile_name, None)
            } else {
                "None".into()
            };
            let (action, source, kind) = if let Some(definition) = &macro_definition {
                (
                    format!("Macro · {} steps", definition.steps.len()),
                    macro_source,
                    "Macro".to_owned(),
                )
            } else if cycle_active {
                (
                    cycle_actions.join(" → "),
                    cycle_source.clone(),
                    "Cycle".to_owned(),
                )
            } else if profile_override
                .is_some_and(|override_| override_.bindings.contains_key(&control))
            {
                let action = ordinary_action.unwrap_or("disabled");
                (
                    if action == "disabled" {
                        "Disabled"
                    } else {
                        action
                    }
                    .to_owned(),
                    binding_source_label("profile", profile_name, None),
                    if action == "disabled" {
                        "Disabled"
                    } else {
                        "Single"
                    }
                    .to_owned(),
                )
            } else if saved.bindings.contains_key(&control) {
                let action = ordinary_action.unwrap_or("disabled");
                (
                    if action == "disabled" {
                        "Disabled"
                    } else {
                        action
                    }
                    .to_owned(),
                    binding_source_label("device", profile_name, None),
                    if action == "disabled" {
                        "Disabled"
                    } else {
                        "Single"
                    }
                    .to_owned(),
                )
            } else if let Some(action) = ordinary_action {
                (
                    if action == "disabled" {
                        "Disabled"
                    } else {
                        action
                    }
                    .to_owned(),
                    if cycle_disabled && !saved.bindings.contains_key(&control) {
                        binding_source_label("device", profile_name, Some("cycle disabled"))
                    } else {
                        binding_source_label("shared", profile_name, None)
                    },
                    if action == "disabled" {
                        "Disabled"
                    } else {
                        "Single"
                    }
                    .to_owned(),
                )
            } else if matches!(
                saved.driver.as_str(),
                afsun::hardware::keyboard::Keyboard::ID | afsun::hardware::mouse::Mouse::ID
            ) {
                (
                    "Native passthrough".into(),
                    if cycle_disabled {
                        binding_source_label("device", profile_name, Some("cycle disabled"))
                    } else {
                        "Native".into()
                    },
                    "Passthrough".into(),
                )
            } else {
                ("Unbound".into(), "None".into(), "Unbound".into())
            };
            let repeat_policy = profile_override
                .and_then(|override_| override_.repeat.get(&control))
                .or_else(|| saved.repeat.get(&control))
                .copied()
                .or_else(|| group.repeat.get(&control).copied());
            let repeat_source = if profile_override
                .is_some_and(|override_| override_.repeat.contains_key(&control))
            {
                binding_source_label("profile", profile_name, None)
            } else if saved.repeat.contains_key(&control) {
                binding_source_label("device", profile_name, None)
            } else if group.repeat.contains_key(&control) {
                binding_source_label("shared", profile_name, None)
            } else {
                "Application default".into()
            };
            let repeat = repeat_policy.map_or_else(
                || "Off".into(),
                |policy| {
                    if policy.repeat_enabled {
                        format!(
                            "Hold · {} / {} ms",
                            policy.repeat_delay_ms, policy.repeat_interval_ms
                        )
                    } else {
                        "Off".into()
                    }
                },
            );
            let cycle_repeat = profile_override
                .and_then(|override_| override_.cycle_repeat.get(&control))
                .or_else(|| saved.cycle_repeat.get(&control))
                .copied()
                .or_else(|| group.cycle_repeat.get(&control).copied())
                .unwrap_or_default();
            let cycle_repeat_source = if profile_override
                .is_some_and(|override_| override_.cycle_repeat.contains_key(&control))
            {
                binding_source_label("profile", profile_name, None)
            } else if saved.cycle_repeat.contains_key(&control) {
                binding_source_label("device", profile_name, None)
            } else if group.cycle_repeat.contains_key(&control) {
                binding_source_label("shared", profile_name, None)
            } else {
                "Application default".into()
            };
            let command_binding = action.starts_with("bash:");
            let action = command_display(&action).unwrap_or(action);
            let kind = if command_binding {
                "Command".into()
            } else if cycle_active {
                format!(
                    "Cycle · {}",
                    match cycle_repeat.mode {
                        afsun::config::CycleRepeatMode::Native => "Native Repeat",
                        afsun::config::CycleRepeatMode::None => "No Repeat",
                        afsun::config::CycleRepeatMode::Cycle => "Cycle Repeat",
                    }
                )
            } else if repeat.starts_with("Hold") {
                "Hold Repeat".into()
            } else {
                kind
            };
            BindingRow {
                control,
                action,
                kind,
                source,
                repeat,
                repeat_source,
                cycle_actions,
                macro_definition,
                cycle_repeat,
                cycle_repeat_source,
            }
        })
        .collect())
}

fn command_display(action: &str) -> Option<String> {
    action
        .strip_prefix("bash:")
        .map(|name| format!("Run: {name}"))
}

fn binding_label(row: &BindingRow, width: usize) -> String {
    let action_width = width.saturating_sub(53).max(10);
    let fit = |text: &str, len: usize| {
        if text.chars().count() > len {
            format!(
                "{}…",
                text.chars().take(len.saturating_sub(1)).collect::<String>()
            )
        } else {
            format!("{text:<len$}")
        }
    };
    format!(
        "{}  {}  {}  {}",
        fit(&row.control, 13),
        fit(&row.action, action_width),
        fit(&row.kind, 14),
        fit(&row.source, 20)
    )
}

fn global_binding_rows(cfg: &Config, id: &str, profile: &str) -> Result<Vec<BindingRow>> {
    use std::collections::BTreeSet;
    let saved = cfg
        .devices
        .iter()
        .flatten()
        .find(|device| device.id == id)
        .ok_or("device is not saved")?;
    let effective = binding_rows_for_profile(cfg, id, Some(profile))?;
    let mut controls = BTreeSet::new();
    controls.extend(saved.bindings.keys().cloned());
    controls.extend(saved.cycles.keys().cloned());
    controls.extend(saved.disabled_cycles.iter().cloned());
    controls.extend(saved.repeat.keys().cloned());
    controls.extend(saved.cycle_repeat.keys().cloned());
    controls.extend(saved.macros.keys().cloned());
    Ok(controls
        .into_iter()
        .map(|control| {
            let mut row = effective
                .iter()
                .find(|row| row.control == control)
                .cloned()
                .unwrap_or_else(|| BindingRow {
                    control: control.clone(),
                    action: "Unbound".into(),
                    kind: "Unbound".into(),
                    source: binding_source_label("device", profile, None),
                    repeat: "Off".into(),
                    repeat_source: "Application default".into(),
                    cycle_actions: Vec::new(),
                    macro_definition: None,
                    cycle_repeat: Default::default(),
                    cycle_repeat_source: "Application default".into(),
                });
            row.source = binding_source_label("device", profile, None);
            if let Some(definition) = saved.macros.get(&control) {
                row.action = format!("Macro · {} steps", definition.steps.len());
                row.kind = "Macro".into();
                row.macro_definition = Some(definition.clone());
            }
            if let Some(actions) = saved.cycles.get(&control)
                && !saved.disabled_cycles.contains(&control)
            {
                row.action = actions.join(" → ");
                row.kind = format!(
                    "Cycle · {}",
                    match row.cycle_repeat.mode {
                        afsun::config::CycleRepeatMode::Native => "Native Repeat",
                        afsun::config::CycleRepeatMode::None => "No Repeat",
                        afsun::config::CycleRepeatMode::Cycle => "Cycle Repeat",
                    }
                );
                row.cycle_actions = actions.clone();
            } else if let Some(action) = saved.bindings.get(&control) {
                row.action = if action == "disabled" {
                    "Disabled".into()
                } else {
                    action.clone()
                };
                row.kind = if action == "disabled" {
                    "Disabled".into()
                } else {
                    "Single".into()
                };
                row.cycle_actions.clear();
            } else if saved.disabled_cycles.contains(&control) {
                row.source = binding_source_label("device", profile, Some("cycle disabled"));
                row.cycle_actions.clear();
            }
            if let Some(policy) = saved.repeat.get(&control) {
                row.repeat = if policy.repeat_enabled {
                    format!(
                        "Hold · {} / {} ms",
                        policy.repeat_delay_ms, policy.repeat_interval_ms
                    )
                } else {
                    "Off".into()
                };
                row.repeat_source = binding_source_label("device", profile, None);
            }
            if let Some(policy) = saved.cycle_repeat.get(&control) {
                row.cycle_repeat = *policy;
                row.cycle_repeat_source = binding_source_label("device", profile, None);
            }
            row
        })
        .collect())
}

fn global_binding_browser(
    device: &DeviceRow,
    profile: &str,
    active_profile: Option<&str>,
) -> Result<()> {
    let mut selected = 0;
    loop {
        let cfg = Config::load(&cli::path()?)?;
        let rows = global_binding_rows(&cfg, &device.id, profile)?;
        let mut items = rows
            .iter()
            .map(|row| binding_label(row, terminal_size().1))
            .collect::<Vec<_>>();
        let count = items.len();
        items.push("Add a global device binding".into());
        items.push("Back".into());
        let Some(index) = menu_with_selection(
            &format!("Devices / {} / Global bindings", device.name),
            format!(
                "Global device overrides apply across profiles · viewed: {profile} · active: {}",
                active_profile.unwrap_or("unavailable")
            ),
            &items,
            &mut selected,
        )?
        else {
            return Ok(());
        };
        if index == count {
            let unconfigured = supported_unconfigured_controls(device, &rows)?;
            if unconfigured.is_empty() {
                show("Global bindings", "No additional verified controls.");
                continue;
            }
            let labels = unconfigured
                .iter()
                .map(|control| wizard::friendly_control(control))
                .collect::<Vec<_>>();
            if let Some(selected) = menu(
                &format!("Devices / {} / Add global binding", device.name),
                "This device-wide binding will apply in every assigned profile",
                &labels,
            )? {
                let blank = BindingRow {
                    control: unconfigured[selected].clone(),
                    action: "Native passthrough".into(),
                    kind: "Passthrough".into(),
                    source: "Native".into(),
                    repeat: "Off".into(),
                    repeat_source: "Application default".into(),
                    cycle_actions: Vec::new(),
                    macro_definition: None,
                    cycle_repeat: Default::default(),
                    cycle_repeat_source: "Application default".into(),
                };
                binding_editor(device, &blank, profile, active_profile, "device")?;
            }
            continue;
        }
        if index > count {
            return Ok(());
        }
        binding_editor(device, &rows[index], profile, active_profile, "device")?;
    }
}

fn device_overview(row: &DeviceRow, cfg: &Config) -> Result<String> {
    let reversal_applicable = row.driver.as_deref().is_some_and(|driver| {
        driver == afsun::hardware::mouse::Mouse::ID
            || driver == afsun::hardware::RemoteDriver::ID
            || driver == afsun::hardware::RemoteDriver::BLUETOOTH_ID
    });
    let runtime = daemon::active_device_settings(&row.id, reversal_applicable)
        .ok()
        .flatten();
    device_overview_data(row, cfg, runtime.as_ref())
}

fn device_overview_data(
    row: &DeviceRow,
    cfg: &Config,
    runtime: Option<&daemon::RuntimeDeviceSettings>,
) -> Result<String> {
    let Some(saved) = cfg
        .devices
        .iter()
        .flatten()
        .find(|saved| saved.id == row.id)
    else {
        return Ok(format!(
            "{} · {}\n{} · {}\nNot enrolled. No configuration is saved for this device.",
            row.name, row.kind, row.transport, row.state
        ));
    };
    let active_profile =
        runtime.map_or(saved.profile.as_str(), |settings| settings.profile.as_str());
    let profile = cfg
        .profiles
        .iter()
        .find(|profile| profile.name == active_profile)
        .ok_or("device profile is unavailable")?;
    let effective = saved.configuration(cfg);
    let effective_profile = effective
        .profiles
        .iter()
        .find(|profile| profile.name == effective.active_profile)
        .ok_or("effective profile is unavailable")?;
    let profile_override = saved.profile_overrides.get(active_profile);
    let group = runtime
        .map(|settings| settings.group.as_str())
        .unwrap_or(&effective_profile.group);
    let dial = runtime
        .map(|settings| settings.dial.as_str())
        .unwrap_or(&effective_profile.mode);
    let reversal = if saved.driver == afsun::hardware::mouse::Mouse::ID {
        saved.reversal_ms.map_or_else(
            || {
                format!(
                    "{} ms · {}",
                    runtime
                        .and_then(|settings| settings.reversal_ms)
                        .or_else(|| profile_override.and_then(|override_| override_.reversal_ms))
                        .unwrap_or(cfg.wheel_reversal_ms),
                    if cfg.wheel_reversal_is_default {
                        "application default"
                    } else {
                        "saved application setting"
                    }
                )
            },
            |value| format!("{value} ms · device override"),
        )
    } else if saved.driver == afsun::hardware::RemoteDriver::ID
        || saved.driver == afsun::hardware::RemoteDriver::BLUETOOTH_ID
    {
        saved.reversal_ms.map_or_else(
            || {
                format!(
                    "{} ms · {}",
                    runtime
                        .and_then(|settings| settings.reversal_ms)
                        .or(saved.reversal_ms)
                        .or_else(|| profile_override.and_then(|override_| override_.reversal_ms))
                        .unwrap_or(profile.dial_reversal_ms),
                    if profile_override.is_some_and(|override_| override_.reversal_ms.is_some()) {
                        "device-profile override"
                    } else if saved.reversal_ms.is_some() {
                        "device override"
                    } else if profile.dial_reversal_is_default {
                        "application default"
                    } else {
                        "inherited profile"
                    }
                )
            },
            |value| format!("{value} ms · device override"),
        )
    } else {
        "Not applicable".into()
    };
    let custom = [
        saved.bindings.keys().collect::<Vec<_>>(),
        saved.cycles.keys().collect::<Vec<_>>(),
        saved.repeat.keys().collect::<Vec<_>>(),
        saved.cycle_repeat.keys().collect::<Vec<_>>(),
        saved.disabled_cycles.iter().collect::<Vec<_>>(),
    ]
    .into_iter()
    .flatten()
    .collect::<std::collections::BTreeSet<_>>()
    .len();
    let profile_custom = profile_override.map_or(0, |override_| {
        override_.bindings.len()
            + override_.cycles.len()
            + override_.repeat.len()
            + override_.cycle_repeat.len()
            + override_.disabled_cycles.len()
    });
    let mut lines = vec![
        format!("{} · {}", row.name, row.kind),
        format!("{} · {}", row.transport, row.state),
        format!(
            "Active profile: {} · device selection",
            effective_profile.name
        ),
        format!(
            "Group: {} · {}",
            group,
            if profile_override.is_some_and(|override_| override_.group.is_some()) {
                "device-profile override"
            } else if saved.group.is_some() {
                "device override"
            } else {
                "inherited"
            }
        ),
        format!(
            "Custom binding overrides: {} device-wide · {profile_custom} in this profile",
            custom
        ),
    ];
    let profiles = if saved.profile_order.is_empty() {
        cfg.profiles
            .iter()
            .map(|profile| profile.name.clone())
            .collect::<Vec<_>>()
    } else {
        saved.profile_order.clone()
    };
    lines.push(format!("Available profiles: {}", profiles.join(", ")));
    if saved.driver == afsun::hardware::RemoteDriver::ID
        || saved.driver == afsun::hardware::RemoteDriver::BLUETOOTH_ID
    {
        lines.push(format!(
            "Driver mode: {}{}",
            match saved.remote_mode {
                afsun::devices::RemoteMode::StandardHid => "Standard HID",
                afsun::devices::RemoteMode::Vendor => "Vendor Mode",
            },
            if saved.remote_mode == afsun::devices::RemoteMode::Vendor {
                " · K11 center available"
            } else {
                ""
            }
        ));
    }
    if let Some(runtime) = runtime {
        lines.push(format!(
            "Active runtime: profile {} · group {}",
            runtime.profile, runtime.group
        ));
        if saved.driver == afsun::hardware::RemoteDriver::ID
            || saved.driver == afsun::hardware::RemoteDriver::BLUETOOTH_ID
        {
            lines.push(format!(
                "Active dial mode: {} · reversal: {}",
                runtime.dial,
                runtime
                    .reversal_ms
                    .map_or_else(|| "not applicable".into(), |ms| format!("{ms} ms"))
            ));
        } else if saved.driver == afsun::hardware::mouse::Mouse::ID {
            lines.push(format!(
                "Active wheel reversal: {}",
                runtime
                    .reversal_ms
                    .map_or_else(|| "not applicable".into(), |ms| format!("{ms} ms"))
            ));
        }
    } else {
        lines.push("Active runtime: unavailable · saved settings shown above".into());
    }
    if saved.driver == afsun::hardware::RemoteDriver::ID
        || saved.driver == afsun::hardware::RemoteDriver::BLUETOOTH_ID
    {
        lines.push(format!(
            "Dial mode: {} · {}",
            dial,
            if saved.dial.is_some() {
                "device override"
            } else {
                "inherited"
            }
        ));
        lines.push(format!("Dial reversal: {reversal}"));
    } else if saved.driver == afsun::hardware::mouse::Mouse::ID {
        lines.push(format!("Wheel reversal: {reversal}"));
    }
    lines.push(format!("Capabilities: {}", row.capabilities));
    Ok(lines.join("\n"))
}

fn device_actions(row: &DeviceRow) -> Vec<String> {
    let remote = row.driver.as_deref().is_some_and(|driver| {
        driver == afsun::hardware::RemoteDriver::ID
            || driver == afsun::hardware::RemoteDriver::BLUETOOTH_ID
    });
    let has_filter = remote || row.driver.as_deref() == Some(afsun::hardware::mouse::Mouse::ID);
    let mut choices = Vec::new();
    if row.saved {
        choices.push("Manage profiles".into());
        choices.push("Manage bindings".into());
        if row.state == "active" {
            choices.push("Detect and remap a control".into());
        }
        choices.extend(["Select profile".into(), "Select group".into()]);
        if has_filter {
            choices.push("Configure device settings".into());
        }
        if remote {
            choices.push("Select driver mode".into());
        }
        choices.push(if row.state.starts_with("disabled") {
            "Enable device".into()
        } else {
            "Disable device".into()
        });
        choices.extend(["Hardware information".into(), "Forget device".into()]);
    } else {
        choices.extend([
            "Enroll and enable this device".into(),
            "Hardware information".into(),
        ]);
    }
    if row.driver.is_some() {
        choices.push("External Access".into());
    }
    choices.push("Back".into());
    choices
}

fn path_access(path: &std::path::Path, mode: libc::c_int) -> bool {
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) else {
        return false;
    };
    unsafe { libc::access(path.as_ptr(), mode) == 0 }
}

fn record_from_device(
    device: &afsun::hardware::inventory::Device,
    remote_mode: afsun::devices::RemoteMode,
) -> Option<InventoryRecord> {
    use afsun::hardware::inventory::Identification;
    let id = afsun::devices::id(device)?;
    let driver = afsun::hardware::driver(device).ok().map(str::to_owned);
    let (kind, transport) = if let Some(function) = device.function {
        let kind = match function {
            afsun::hardware::receiver::Function::Keyboard => "Keyboard",
            afsun::hardware::receiver::Function::Mouse => "Mouse",
            afsun::hardware::receiver::Function::Other => "Unsupported receiver interface",
        };
        (kind.to_owned(), "USB wireless receiver".to_owned())
    } else if driver.as_deref() == Some(afsun::hardware::RemoteDriver::BLUETOOTH_ID) {
        ("Shortcut remote".into(), "Bluetooth".into())
    } else {
        let kind = match driver.as_deref() {
            Some(afsun::hardware::keyboard::Keyboard::ID) => "Keyboard",
            Some(afsun::hardware::mouse::Mouse::ID) => "Mouse",
            Some(afsun::hardware::RemoteDriver::ID) => "Shortcut remote",
            _ => "Unsupported input",
        };
        let transport = match device.identity.bus {
            Some(3) => "USB",
            Some(5) => "Bluetooth",
            Some(6) => "Virtual",
            _ => "Unknown transport",
        };
        (kind.to_owned(), transport.to_owned())
    };
    let capabilities = match driver.as_deref() {
        Some(afsun::hardware::RemoteDriver::ID | afsun::hardware::RemoteDriver::BLUETOOTH_ID) => {
            format!(
                "{} · Standard HID default",
                afsun::devices::remote_controls(afsun::devices::RemoteMode::StandardHid)
            )
        }
        Some(afsun::hardware::keyboard::Keyboard::ID) => {
            "keyboard keys · verified typing interface".into()
        }
        Some(afsun::hardware::mouse::Mouse::ID) => {
            let wheels = device
                .interfaces
                .iter()
                .filter_map(|i| i.capabilities.wheels())
                .flatten()
                .count();
            format!("verified buttons · {wheels} wheel axes · pointer passthrough")
        }
        _ => "Unsupported".into(),
    };
    let permission_available = match driver.as_deref() {
        Some(afsun::hardware::RemoteDriver::ID | afsun::hardware::RemoteDriver::BLUETOOTH_ID) => {
            let input_ok = afsun::hardware::RemoteDriver::managed_interface(device)
                .is_ok_and(|(event, _)| path_access(&event, libc::R_OK));
            let transport_ok = match remote_mode {
                afsun::devices::RemoteMode::StandardHid => {
                    afsun::hardware::RemoteDriver::managed_interface(device)
                        .is_ok_and(|(_, hid)| path_access(&hid, libc::R_OK))
                }
                afsun::devices::RemoteMode::Vendor if device.identity.bus == Some(3) => {
                    afsun::hardware::vendor::verified_usb_vendor_interface(device)
                        .is_ok_and(|(hid, _)| path_access(&hid, libc::R_OK | libc::W_OK))
                }
                afsun::devices::RemoteMode::Vendor if device.identity.bus == Some(5) => {
                    afsun::hardware::RemoteDriver::bluetooth_keyboard_node(device)
                        .is_ok_and(|event| path_access(&event, libc::R_OK))
                }
                afsun::devices::RemoteMode::Vendor => false,
            };
            input_ok
                && transport_ok
                && path_access(std::path::Path::new("/dev/uinput"), libc::R_OK | libc::W_OK)
        }
        Some(afsun::hardware::keyboard::Keyboard::ID) => {
            afsun::hardware::keyboard::interface(device)
                .ok()
                .flatten()
                .is_some_and(|interface| {
                    path_access(&interface.node, libc::R_OK)
                        && path_access(std::path::Path::new("/dev/uinput"), libc::R_OK | libc::W_OK)
                })
        }
        Some(afsun::hardware::mouse::Mouse::ID) => afsun::hardware::mouse::interface(device)
            .ok()
            .flatten()
            .is_some_and(|interface| {
                path_access(&interface.node, libc::R_OK)
                    && path_access(std::path::Path::new("/dev/uinput"), libc::R_OK | libc::W_OK)
            }),
        _ => false,
    };
    Some(InventoryRecord {
        id,
        name: afsun::devices::name(device),
        kind,
        transport,
        driver,
        capabilities,
        permission_available,
        ambiguous: device.identification == Identification::Ambiguous,
    })
}

fn inventory_records(
    saved_ids: &std::collections::BTreeSet<String>,
    remote_modes: &std::collections::BTreeMap<String, afsun::devices::RemoteMode>,
) -> Result<(Vec<InventoryRecord>, Vec<String>)> {
    let inventory = afsun::hardware::inventory::scan()?;
    let mut records = std::collections::BTreeMap::<String, InventoryRecord>::new();
    let mut details = Vec::new();
    for device in &inventory.devices {
        let identity = afsun::devices::id(device);
        let driver = afsun::hardware::driver(device).ok();
        let supported = driver.is_some();
        let name = afsun::devices::name(device);
        let bus = match device.identity.bus {
            Some(3) => "USB",
            Some(5) => "Bluetooth",
            Some(6) => "Virtual",
            _ => "Unknown",
        };
        let model = match (device.identity.vendor, device.identity.product) {
            (Some(vendor), Some(product)) => format!("{vendor:04x}:{product:04x}"),
            _ => "unknown model".into(),
        };
        let key = identity.as_deref().unwrap_or("identity unavailable");
        details.push(format!(
            "{name} · {bus} · {model} · {} · identity={key}",
            driver.unwrap_or("unsupported")
        ));
        for interface in &device.interfaces {
            details.push(format!(
                "  {} · {} · {:?}",
                interface.name.as_deref().unwrap_or("Unknown interface"),
                interface.node.display(),
                interface.capabilities
            ));
        }
        let ambiguous = matches!(
            &device.identification,
            afsun::hardware::inventory::Identification::Ambiguous
        );
        let is_saved_identity = identity.as_ref().is_some_and(|id| saved_ids.contains(id));
        if !supported && !(identity.is_some() && ambiguous) && !is_saved_identity {
            continue;
        }
        let mode = identity
            .as_ref()
            .and_then(|id| remote_modes.get(id))
            .copied()
            .unwrap_or_default();
        let Some(record) = record_from_device(device, mode) else {
            if let Some(id) = identity.filter(|_| ambiguous || is_saved_identity) {
                records.entry(id.clone()).or_insert(InventoryRecord {
                    id,
                    name,
                    kind: if ambiguous {
                        "Ambiguous device"
                    } else {
                        "Unsupported interface"
                    }
                    .into(),
                    transport: bus.into(),
                    driver: None,
                    capabilities: if ambiguous {
                        "Unknown · identity ambiguous"
                    } else {
                        "Capabilities no longer verify"
                    }
                    .into(),
                    permission_available: false,
                    ambiguous,
                });
            }
            continue;
        };
        if let Some(previous) = records.get_mut(&record.id) {
            previous.ambiguous = true;
            previous.permission_available = false;
        } else {
            records.insert(record.id.clone(), record);
        }
    }
    for (path, _) in inventory.issues {
        details.push(format!("Incomplete sysfs entry · {}", path.display()));
    }
    Ok((records.into_values().collect(), details))
}

fn reconcile_devices(
    inventory: &[InventoryRecord],
    saved: &[afsun::devices::SavedDevice],
    runtime: &[daemon::ManagedDeviceState],
    daemon_running: bool,
) -> Vec<DeviceRow> {
    use std::collections::{BTreeMap, BTreeSet};
    let mut unique = BTreeMap::<String, InventoryRecord>::new();
    for candidate in inventory {
        if let Some(previous) = unique.get_mut(&candidate.id) {
            previous.ambiguous = true;
            previous.permission_available = false;
        } else {
            unique.insert(candidate.id.clone(), candidate.clone());
        }
    }
    let runtime = runtime
        .iter()
        .map(|device| (device.id.as_str(), device))
        .collect::<BTreeMap<_, _>>();
    let saved = saved
        .iter()
        .map(|device| (device.id.as_str(), device))
        .collect::<BTreeMap<_, _>>();
    let mut rows = BTreeMap::<String, DeviceRow>::new();
    let mut seen_saved = BTreeSet::new();
    for device in unique.values() {
        let Some(configured) = saved.get(device.id.as_str()).copied() else {
            if device.driver.is_some() {
                rows.insert(
                    device.id.clone(),
                    DeviceRow {
                        id: device.id.clone(),
                        name: device.name.clone(),
                        kind: device.kind.clone(),
                        transport: device.transport.clone(),
                        state: if device.permission_available {
                            "unmanaged".into()
                        } else {
                            "unmanaged · permission required".into()
                        },
                        capabilities: device.capabilities.clone(),
                        driver: device.driver.clone(),
                        saved: false,
                    },
                );
            }
            continue;
        };
        seen_saved.insert(device.id.clone());
        let live = runtime.get(device.id.as_str()).copied();
        let state = if device.ambiguous {
            "paused · ambiguous identity".into()
        } else if device.driver.as_deref() != Some(configured.driver.as_str()) {
            "paused · verified interface changed".into()
        } else if !configured.enabled {
            "disabled · connected".into()
        } else if let Some(live) = live.filter(|live| live.state == "connected") {
            let _ = live;
            "active".into()
        } else if let Some(live) = live.filter(|live| live.state.starts_with("paused")) {
            if live.state.to_ascii_lowercase().contains("permission")
                || live.state.to_ascii_lowercase().contains("denied")
            {
                "permission required".into()
            } else {
                live.state.clone()
            }
        } else if !device.permission_available {
            "permission required".into()
        } else if daemon_running {
            "paused · session not active".into()
        } else {
            "enabled · daemon stopped".into()
        };
        rows.insert(
            device.id.clone(),
            DeviceRow {
                id: device.id.clone(),
                name: configured.name.clone(),
                kind: device.kind.clone(),
                transport: device.transport.clone(),
                state,
                capabilities: if configured.remote_mode == afsun::devices::RemoteMode::Vendor
                    && (configured.driver == afsun::hardware::RemoteDriver::ID
                        || configured.driver == afsun::hardware::RemoteDriver::BLUETOOTH_ID)
                {
                    format!(
                        "{} · Vendor Mode",
                        afsun::devices::remote_controls(afsun::devices::RemoteMode::Vendor)
                    )
                } else {
                    device.capabilities.clone()
                },
                driver: device.driver.clone(),
                saved: true,
            },
        );
    }
    for configured in saved.values() {
        if seen_saved.contains(&configured.id) {
            continue;
        }
        let live = runtime.get(configured.id.as_str()).copied();
        let state = if !configured.enabled {
            "disabled · disconnected".into()
        } else if let Some(live) = live.filter(|live| live.state.starts_with("paused")) {
            live.state.clone()
        } else {
            "disconnected".into()
        };
        let transport = if configured.id.starts_with("0005-") {
            "Bluetooth"
        } else if configured.id.starts_with("0003-062a-4101-") {
            "USB wireless receiver"
        } else if configured.id.starts_with("0003-") {
            "USB"
        } else {
            "Unknown"
        };
        let kind = match configured.driver.as_str() {
            afsun::hardware::keyboard::Keyboard::ID => "Keyboard",
            afsun::hardware::mouse::Mouse::ID => "Mouse",
            afsun::hardware::RemoteDriver::ID | afsun::hardware::RemoteDriver::BLUETOOTH_ID => {
                "Shortcut remote"
            }
            _ => "Input device",
        };
        rows.insert(
            configured.id.clone(),
            DeviceRow {
                id: configured.id.clone(),
                name: configured.name.clone(),
                kind: kind.into(),
                transport: transport.into(),
                state,
                capabilities: if configured.driver == afsun::hardware::RemoteDriver::ID
                    || configured.driver == afsun::hardware::RemoteDriver::BLUETOOTH_ID
                {
                    format!(
                        "Configured controls: {} · runtime availability unavailable",
                        afsun::devices::remote_controls(configured.remote_mode)
                    )
                } else {
                    "Saved · currently unavailable".into()
                },
                driver: Some(configured.driver.clone()),
                saved: true,
            },
        );
    }
    rows.into_values().collect()
}

fn status_summary() -> (String, usize, usize, usize, bool) {
    let inventory = inventory_records(
        &std::collections::BTreeSet::new(),
        &std::collections::BTreeMap::new(),
    )
    .map(|(records, _)| records)
    .unwrap_or_default();
    let runtime = daemon::managed_device_states().unwrap_or_default();
    let running = daemon::status_readonly().is_ok();
    let active = runtime
        .iter()
        .filter(|device| device.state == "connected")
        .count();
    let paused = runtime
        .iter()
        .filter(|device| device.state.starts_with("paused"))
        .count();
    let connected = inventory
        .iter()
        .filter(|device| device.driver.is_some() && !device.ambiguous)
        .count();
    let service = if running {
        "Service running"
    } else {
        "Service stopped · daemon unavailable"
    };
    (
        format!("{service} · {active} active · {connected} supported connected devices"),
        active,
        paused,
        connected,
        running,
    )
}

fn device_rows() -> Result<Vec<DeviceRow>> {
    let path = cli::path()?;
    let cfg = if path.exists() {
        Config::load(&path)?
    } else {
        Config::initial()?
    };
    let saved_ids = cfg
        .devices
        .iter()
        .flatten()
        .map(|device| device.id.clone())
        .collect::<std::collections::BTreeSet<_>>();
    let remote_modes = cfg
        .devices
        .iter()
        .flatten()
        .map(|device| (device.id.clone(), device.remote_mode))
        .collect::<std::collections::BTreeMap<_, _>>();
    let (inventory, _) = inventory_records(&saved_ids, &remote_modes)?;
    let runtime = daemon::managed_device_states().unwrap_or_default();
    Ok(reconcile_devices(
        &inventory,
        cfg.devices.as_deref().unwrap_or_default(),
        &runtime,
        daemon::status_readonly().is_ok(),
    ))
}

fn device_browser() -> Result<()> {
    let mut selected = 0;
    loop {
        let rows = match device_rows() {
            Ok(rows) => rows,
            Err(error) => {
                show("Devices unavailable", error.to_string());
                return Ok(());
            }
        };
        let mut labels = rows.iter().map(row_label).collect::<Vec<_>>();
        labels.push("Detailed inventory · include unsupported interfaces".into());
        labels.push("Back".into());
        let Some(index) = menu_with_selection(
            "Devices",
            "Name · type · connection · state · IDs and capabilities are in details",
            &labels,
            &mut selected,
        )?
        else {
            return Ok(());
        };
        if index == rows.len() {
            let (_, detail) = inventory_records(
                &std::collections::BTreeSet::new(),
                &std::collections::BTreeMap::new(),
            )?;
            show("Detailed input inventory", detail.join("\n"));
            continue;
        }
        if index == rows.len() + 1 {
            return Ok(());
        }
        device_detail(&rows[index])?;
    }
}

fn row_label(row: &DeviceRow) -> String {
    row_label_at_width(row, terminal_size().1)
}

fn row_label_at_width(row: &DeviceRow, terminal_width: usize) -> String {
    let columns = terminal_width.saturating_sub(6).max(24);
    let fit = |text: &str, width: usize| {
        if text.chars().count() > width {
            format!(
                "{}…",
                text.chars()
                    .take(width.saturating_sub(1))
                    .collect::<String>()
            )
        } else {
            format!("{text:<width$}")
        }
    };
    let state_width = row.state.chars().count().clamp(8, 22);
    if terminal_width < 68 {
        let state_width = state_width.min(columns / 2).max(8);
        let name_width = columns.saturating_sub(state_width + 3).max(6);
        return format!(
            "{} · {}",
            fit(&row.name, name_width),
            fit(&row.state, state_width)
        );
    }
    let kind_width = row.kind.chars().count().clamp(6, 16);
    let transport_width = row.transport.chars().count().clamp(5, 14);
    let name_width = columns
        .saturating_sub(state_width + kind_width + transport_width + 3)
        .max(6);
    format!(
        "{} {} {} {}",
        fit(&row.name, name_width),
        fit(&row.kind, kind_width),
        fit(&row.transport, transport_width),
        fit(&row.state, state_width)
    )
}

fn device_detail(row: &DeviceRow) -> Result<()> {
    let id = row.id.as_str();
    let initial = row.clone();
    let mut selected = 0;
    loop {
        let current = device_rows()
            .ok()
            .and_then(|rows| rows.into_iter().find(|candidate| candidate.id == id))
            .unwrap_or_else(|| initial.clone());
        let choices = device_actions(&current);
        let config_path = cli::path()?;
        let cfg = if config_path.exists() {
            Config::load(&config_path)?
        } else {
            Config::initial()?
        };
        let overview = device_overview(&current, &cfg)?;
        let Some(choice) = menu_with_selection(
            &format!("Devices / {}", current.name),
            &overview,
            &choices,
            &mut selected,
        )?
        else {
            return Ok(());
        };
        if choices[choice] == "Back" {
            return Ok(());
        }
        let result = match choices[choice].as_str() {
            "External Access" => {
                external_screen(&current)?;
                continue;
            }
            "Manage profiles" => {
                device_profiles_screen(&current)?;
                continue;
            }
            "Manage bindings" => {
                binding_browser(&current)?;
                continue;
            }
            "Detect and remap a control" => {
                wizard::run_for_device(Some(id))?;
                continue;
            }
            "Hardware information" => {
                hardware_screen(&current)?;
                continue;
            }
            "Enroll and enable this device" => {
                if !confirm(&format!(
                    "Save and enable {}? Newly discovered hardware will be managed only after this confirmation.",
                    current.name
                ))? {
                    continue;
                }
                if current.id.contains("-p") {
                    if !confirm(
                        "This device needs location-based identity. Accept that same-model replacements at this port may be indistinguishable?",
                    )? {
                        continue;
                    }
                    daemon::device_command(
                        &cli::path()?,
                        &["enable", id, "--allow-location-identity"],
                    )
                } else {
                    daemon::device_command(&cli::path()?, &["enable", id])
                }
            }
            "Enable device" | "Disable device" | "Forget device" => {
                let op = match choices[choice].as_str() {
                    "Enable device" => "enable",
                    "Disable device" => "disable",
                    _ => "forget",
                };
                if !confirm(&format!("{op} {}?", current.name))? {
                    continue;
                }
                daemon::device_command(&cli::path()?, &[op, id])
            }
            "Select profile" => choose_profile(id),
            "Select group" => choose_named("group", id),
            "Configure device settings" => {
                device_settings_screen(&current)?;
                continue;
            }
            "Select driver mode" => {
                let saved = cfg
                    .devices
                    .as_ref()
                    .and_then(|devices| devices.iter().find(|saved| saved.id == id))
                    .ok_or("device is not saved")?;
                let options = vec!["Standard HID".into(), "Vendor Mode · enables K11".into()];
                let Some(mode) = menu(
                    &format!("Devices / {} / Driver mode", current.name),
                    "Changing mode releases this device session before opening the selected transport. Other devices remain active.",
                    &options,
                )?
                else {
                    continue;
                };
                let value = if mode == 0 { "standard-hid" } else { "vendor" };
                if saved.remote_mode
                    == if mode == 0 {
                        afsun::devices::RemoteMode::StandardHid
                    } else {
                        afsun::devices::RemoteMode::Vendor
                    }
                {
                    continue;
                }
                if !confirm(&format!(
                    "Switch {} to {}? Vendor Mode sends the verified temporary mode command and does not change firmware.",
                    current.name,
                    if mode == 0 {
                        "Standard HID"
                    } else {
                        "Vendor Mode"
                    }
                ))? {
                    continue;
                }
                daemon::device_command(&cli::path()?, &["driver-mode", id, value])
            }
            _ => Ok("No operation".into()),
        };
        match result {
            Ok(_) => show(
                "Device updated",
                "The existing validated device operation completed. The dashboard will refresh from saved and active runtime state.",
            ),
            Err(error) => show("Device operation failed", error.to_string()),
        }
    }
}

fn streaming_screen(parent: &str, id: &str) -> Result<()> {
    let title = format!("{parent} / Streaming");
    loop {
        let state = cli::external_status(Some(id))?
            .pop()
            .ok_or("missing device")?;
        let s = state.streaming;
        let items = [
            "Default streaming device",
            "English (US)",
            "Persian (ir/pes)",
            "Native speed",
            "Fixed rate",
            "Natural pace",
            "Stop on physical press",
            "Allow newline",
            "Allow Tab",
            "Refresh",
            "Revoke access",
            "Back",
        ]
        .map(String::from);
        let Some(choice) = menu(
            &title,
            format!(
                "{}\nDisconnect revokes · no automatic resume. Match the desktop layout.\nChanging layout or permissions ends an open text session.",
                state.describe()
            ),
            &items,
        )?
        else {
            return Ok(());
        };
        let toggle = |value| if value { "off" } else { "on" };
        let setting = match choice {
            0 => format!("default {}", toggle(s.default_device)),
            1 => "layout us".into(),
            2 => "layout fa".into(),
            3 => "native".into(),
            4 | 5 => {
                let Some(rate) = line("Characters per second (1–1000): ")? else {
                    continue;
                };
                if choice == 4 {
                    format!("fixed {rate}")
                } else {
                    let Some(pauses) = line(
                        "Variation % (0–50), word and sentence pauses (0–5000 ms), space separated: ",
                    )?
                    else {
                        continue;
                    };
                    format!("natural {rate} {pauses}")
                }
            }
            6 => {
                if !s.stop_on_press
                    && !confirm(
                        "Allow Afsun to observe presses on this device during an approved stream? This requires read access. No key contents are logged.",
                    )?
                {
                    continue;
                }
                format!("stop-on-press {}", toggle(s.stop_on_press))
            }
            7 => format!("newline {}", toggle(s.newline)),
            8 => format!("tab {}", toggle(s.tab)),
            9 => continue,
            10 => {
                if let Err(e) = cli::external(&["revoke", id]) {
                    show(&title, e.to_string())
                }
                continue;
            }
            _ => return Ok(()),
        };
        let mut args = vec!["streaming", id];
        args.extend(setting.split_whitespace());
        if let Err(e) = cli::external(&args) {
            show(&title, e.to_string())
        }
    }
}

fn external_screen(row: &DeviceRow) -> Result<()> {
    let title = format!("Devices / {} / External Access", row.name);
    let id = row.id.as_str();
    loop {
        let state = match cli::external_status(Some(id)) {
            Ok(mut rows) => rows.pop().ok_or("missing device status")?,
            Err(error) => {
                show(&title, error.to_string());
                return Ok(());
            }
        };
        let details = format!(
            "{}\nPointer · not implemented\nPhysical input reading and command API · denied\nGlobal keys can type commands in the focused application.",
            state.describe()
        );
        let toggle = if state.enabled {
            "Disable external access"
        } else {
            "Enable external keyboard"
        };
        let mut choices = vec![toggle.to_owned()];
        if state.enabled {
            choices.push("Streaming".into());
        }
        if state.approval.is_some() {
            choices.push("Authorize client".into());
        }
        if state.sessions > 0 || state.approval.is_some() {
            choices.push("Revoke access".into());
        }
        choices.extend(["Refresh state".into(), "Back".into()]);
        let Some(choice) = menu(&title, &details, &choices)? else {
            return Ok(());
        };
        let result = match choices[choice].as_str() {
            "Back" => return Ok(()),
            "Refresh state" => continue,
            "Streaming" => {
                streaming_screen(&title, id)?;
                continue;
            }
            "Authorize client" => {
                let code = state.approval.as_deref().unwrap();
                if !confirm(&format!(
                    "Approve global keyboard output only if your intended client shows {code}?"
                ))? {
                    continue;
                }
                cli::external(&["approve", id, code])
            }
            "Revoke access" => cli::external(&["revoke", id]),
            _ if state.enabled => cli::external(&["disable", id]),
            _ => {
                if !confirm(
                    "Save this identity for external keyboard approval? Each client requires confirmation. New devices start with remapping disabled.",
                )? {
                    continue;
                }
                if id.contains("-p") {
                    if !confirm(
                        "Accept that same-model replacements at this USB port may be indistinguishable?",
                    )? {
                        continue;
                    }
                    cli::external(&["enable", id, "--allow-location-identity"])
                } else {
                    cli::external(&["enable", id])
                }
            }
        };
        if let Err(error) = result {
            show(&title, error.to_string());
        }
    }
}

fn device_profiles_screen(row: &DeviceRow) -> Result<()> {
    loop {
        let path = cli::path()?;
        let cfg = Config::load(&path)?;
        let device = cfg
            .devices
            .iter()
            .flatten()
            .find(|device| device.id == row.id)
            .ok_or("device is not saved")?;
        let assigned = if device.profile_order.is_empty() {
            cfg.profiles
                .iter()
                .map(|profile| profile.name.clone())
                .collect::<Vec<_>>()
        } else {
            device.profile_order.clone()
        };
        let active = daemon::active_device_settings(
            &row.id,
            row.driver.as_deref().is_some_and(|driver| {
                driver == afsun::hardware::RemoteDriver::ID
                    || driver == afsun::hardware::RemoteDriver::BLUETOOTH_ID
            }),
        )?
        .map(|settings| settings.profile)
        .unwrap_or_else(|| device.profile.clone());
        let mut options = assigned
            .iter()
            .map(|name| format!("{}{}", if name == &active { "● " } else { "  " }, name))
            .collect::<Vec<_>>();
        options.extend([
            "Create profile".into(),
            "Duplicate profile".into(),
            "Add existing profile".into(),
            "Rename shared profile".into(),
            "Reorder profiles".into(),
            "Remove profile from device".into(),
            "Delete unused shared profile".into(),
            "Back".into(),
        ]);
        let Some(choice) = menu(
            &format!("Devices / {} / Profiles", row.name),
            format!(
                "Active profile: {active} · selected profile is device-local; shared definitions remain reusable"
            ),
            &options,
        )?
        else {
            return Ok(());
        };
        if choice < assigned.len() {
            if assigned[choice] != active
                && confirm(&format!("Activate {} for {}?", assigned[choice], row.name))?
            {
                match daemon::device_command(&path, &["profile", &row.id, &assigned[choice]]) {
                    Ok(_) => show(
                        "Profile selected",
                        format!("{} is now active on this device.", assigned[choice]),
                    ),
                    Err(error) => show("Profile selection failed", error.to_string()),
                }
            }
            continue;
        }
        match choice - assigned.len() {
            0 => {
                let Some(name) = line("New profile name: ")? else {
                    continue;
                };
                if confirm(&format!(
                    "Create shared profile {name} and add it only to {}?",
                    row.name
                ))? {
                    if let Err(error) = daemon::client(&format!("profile create {}", name.trim())) {
                        show("Profile creation failed", error.to_string());
                        continue;
                    }
                    if let Err(error) =
                        daemon::device_command(&path, &["profiles", &row.id, "add", name.trim()])
                    {
                        show("Profile assignment failed", error.to_string());
                    }
                }
            }
            1 => {
                let names = cfg
                    .profiles
                    .iter()
                    .map(|profile| profile.name.clone())
                    .collect::<Vec<_>>();
                let Some(source) = menu(
                    "Duplicate profile",
                    "The duplicate is not assigned to any device until explicitly added",
                    &names,
                )?
                else {
                    continue;
                };
                let Some(name) = line("New profile name: ")? else {
                    continue;
                };
                if confirm(&format!(
                    "Duplicate {} as {} and assign it to {}?",
                    names[source],
                    name.trim(),
                    row.name
                ))? {
                    if let Err(error) = daemon::client(&format!(
                        "profile duplicate {} {}",
                        names[source],
                        name.trim()
                    )) {
                        show("Profile duplication failed", error.to_string());
                        continue;
                    }
                    if let Err(error) =
                        daemon::device_command(&path, &["profiles", &row.id, "add", name.trim()])
                    {
                        show("Profile assignment failed", error.to_string());
                    }
                }
            }
            2 => {
                let names = cfg
                    .profiles
                    .iter()
                    .filter(|profile| !assigned.contains(&profile.name))
                    .map(|profile| profile.name.clone())
                    .collect::<Vec<_>>();
                if names.is_empty() {
                    show(
                        "Add existing profile",
                        "No unassigned shared profiles are available.",
                    );
                    continue;
                }
                if let Some(index) = menu(
                    "Add existing profile",
                    "Only this device's selectable profile list changes",
                    &names,
                )? {
                    let _ = daemon::device_command(
                        &path,
                        &["profiles", &row.id, "add", &names[index]],
                    )?;
                }
            }
            3 => {
                let Some(old) = menu(
                    "Rename shared profile",
                    "This updates references on devices that use the shared profile",
                    &cfg.profiles
                        .iter()
                        .map(|profile| profile.name.clone())
                        .collect::<Vec<_>>(),
                )?
                else {
                    continue;
                };
                let old_name = &cfg.profiles[old].name;
                let Some(name) = line("New shared profile name: ")? else {
                    continue;
                };
                if confirm(&format!(
                    "Rename shared profile {old_name} to {}?",
                    name.trim()
                ))? {
                    match daemon::client(&format!("profile rename {old_name} {}", name.trim())) {
                        Ok(text) => show("Profile renamed", text),
                        Err(error) => show("Rename failed", error.to_string()),
                    }
                }
            }
            4 => {
                let Some(from) = line("Move profile from position: ")? else {
                    continue;
                };
                let Some(to) = line("Move profile to position: ")? else {
                    continue;
                };
                if confirm(&format!("Reorder profile sequence for {}?", row.name))? {
                    match daemon::device_command(
                        &path,
                        &["profiles", &row.id, "move", from.trim(), to.trim()],
                    ) {
                        Ok(text) => show("Profiles reordered", text),
                        Err(error) => show("Reorder failed", error.to_string()),
                    }
                }
            }
            5 => {
                let candidates = assigned
                    .iter()
                    .filter(|name| **name != active)
                    .cloned()
                    .collect::<Vec<_>>();
                if let Some(index) = menu(
                    "Remove profile from device",
                    "This does not delete the shared profile; the active profile cannot be removed",
                    &candidates,
                )? && confirm(&format!(
                    "Remove {} from {}'s selectable profiles?",
                    candidates[index], row.name
                ))? {
                    match daemon::device_command(
                        &path,
                        &["profiles", &row.id, "remove", &candidates[index]],
                    ) {
                        Ok(text) => show("Profile removed from device", text),
                        Err(error) => show("Profile removal failed", error.to_string()),
                    }
                }
            }
            6 => {
                let names = cfg
                    .profiles
                    .iter()
                    .filter(|profile| {
                        !cfg.devices.iter().flatten().any(|device| {
                            device.profile == profile.name
                                || device
                                    .profile_order
                                    .iter()
                                    .any(|name| name == &profile.name)
                                || device.profile_overrides.contains_key(&profile.name)
                        })
                    })
                    .map(|profile| profile.name.clone())
                    .collect::<Vec<_>>();
                if names.is_empty() {
                    show(
                        "Delete shared profile",
                        "Every shared profile is currently referenced by a saved device.",
                    );
                    continue;
                }
                if let Some(index) = menu(
                    "Delete unused shared profile",
                    "Only unreferenced profile definitions can be deleted",
                    &names,
                )? && confirm(&format!(
                    "Permanently delete shared profile {}?",
                    names[index]
                ))? {
                    match daemon::client(&format!("profile delete {}", names[index])) {
                        Ok(text) => show("Profile deleted", text),
                        Err(error) => show("Profile deletion failed", error.to_string()),
                    }
                }
            }
            _ => return Ok(()),
        }
    }
}

fn profile_dial_mode_setup(row: &DeviceRow, inference_tolerance: bool, manual: bool) -> Result<()> {
    let (label, mode, command) = if manual {
        (
            "Manual Inference",
            afsun::devices::MANUAL_INFERENCE_DIAL_MODE,
            "profile-manual-dial-create",
        )
    } else if inference_tolerance {
        (
            "Inference Tolerance",
            afsun::devices::INFERENCE_TOLERANCE_DIAL_MODE,
            "profile-inference-dial-create",
        )
    } else {
        (
            "Typing Speed",
            afsun::devices::TYPING_SPEED_DIAL_MODE,
            "profile-dial-create",
        )
    };
    let path = cli::path()?;
    let cfg = if path.exists() {
        Config::load(&path)?
    } else {
        Config::initial()?
    };
    let saved = cfg
        .devices
        .as_ref()
        .and_then(|devices| devices.iter().find(|device| device.id == row.id))
        .ok_or("device is not saved")?;
    let profiles = if saved.profile_order.is_empty() {
        cfg.profiles
            .iter()
            .map(|profile| profile.name.clone())
            .collect::<Vec<_>>()
    } else {
        saved.profile_order.clone()
    };
    let mut choices = profiles.clone();
    choices.push("Cancel".into());
    let Some(index) = menu(
        &format!("Create {label} dial mode"),
        if manual {
            format!(
                "Add actions to one shared profile for {}. Clockwise: stream.token_step. Counterclockwise: unbound. Existing modes and bindings stay in place.",
                row.name
            )
        } else if inference_tolerance {
            format!(
                "Add actions to one shared profile for {}. Clockwise: stream.tolerance_up. Counterclockwise: stream.tolerance_down. Existing modes and bindings stay in place.",
                row.name
            )
        } else {
            format!(
                "Add actions to one shared profile for {}. Existing modes and bindings stay in place.",
                row.name
            )
        },
        &choices,
    )?
    else {
        return Ok(());
    };
    let Some(profile) = profiles.get(index) else {
        return Ok(());
    };

    match daemon::device_command(&path, &[command, &row.id, profile]) {
        Ok(message) => show(&format!("{label} mode ready"), message),
        Err(error) => {
            show(&format!("{label} mode preserved"), error.to_string());
            return Ok(());
        }
    }

    let refreshed = Config::load(&path)?;
    let saved = refreshed
        .devices
        .as_ref()
        .and_then(|devices| devices.iter().find(|device| device.id == row.id))
        .ok_or("device is not saved")?;
    let mut conflicts = Vec::new();
    for control in ["+", "-"] {
        if let Some(action) = saved.bindings.get(control) {
            conflicts.push(("device-wide", control, action.as_str()));
        }
        if let Some(action) = saved
            .profile_overrides
            .get(profile)
            .and_then(|override_| override_.bindings.get(control))
        {
            conflicts.push(("profile-specific", control, action.as_str()));
        }
    }
    if !conflicts.is_empty() {
        let details = conflicts
            .iter()
            .map(|(scope, control, action)| format!("{scope} {control} → {action}"))
            .collect::<Vec<_>>()
            .join("\n");
        show(
            "Existing dial overrides take precedence",
            format!("The new mode is intact, but these overrides shadow its actions:\n{details}"),
        );
        let summary = conflicts
            .iter()
            .map(|(scope, control, _)| format!("{scope} {control}"))
            .collect::<Vec<_>>()
            .join(", ");
        if !confirm(&format!(
            "Remove {summary} so this device uses profile dial actions? This changes those controls across this device's dial modes."
        ))? {
            show(
                "Overrides preserved",
                format!(
                    "{label} was created but not selected. Reopen this option to resolve the listed overrides and select the mode."
                ),
            );
            return Ok(());
        }
        for (scope, control, _) in conflicts {
            let result = if scope == "device-wide" {
                daemon::device_command(&path, &["unbind", &row.id, control])
            } else {
                daemon::device_command(&path, &["profile-unbind", &row.id, profile, control])
            };
            if let Err(error) = result {
                show("Override resolution stopped", error.to_string());
                return Ok(());
            }
        }
    }

    if confirm(&format!(
        "Select {label} for {} when it uses profile {profile}?",
        row.name
    ))? {
        match daemon::device_command(&path, &["profile-setting", &row.id, profile, "dial", mode]) {
            Ok(message) => show(&format!("{label} selected"), message),
            Err(error) => show("Mode selection failed", error.to_string()),
        }
    }
    Ok(())
}

fn device_settings_screen(row: &DeviceRow) -> Result<()> {
    let remote = row.driver.as_deref().is_some_and(|driver| {
        driver == afsun::hardware::RemoteDriver::ID
            || driver == afsun::hardware::RemoteDriver::BLUETOOTH_ID
    });
    let mut options = Vec::new();
    if remote {
        options.push("Select dial mode".into());
        options.push("Create Typing Speed dial mode for profile".into());
        options.push("Create Inference Tolerance dial mode for profile".into());
        options.push("Create Manual Inference dial mode for profile".into());
    }
    if remote || row.driver.as_deref() == Some(afsun::hardware::mouse::Mouse::ID) {
        options.push("Configure reversal filter".into());
    }
    options.push("Configure a profile-specific setting".into());
    options.push("Back".into());
    loop {
        let Some(choice) = menu(
            &format!("Devices / {} / Settings", row.name),
            "Changes apply only to this saved device and update its active session immediately",
            &options,
        )?
        else {
            return Ok(());
        };
        match options[choice].as_str() {
            "Select dial mode" => match choose_named("dial", &row.id) {
                Ok(result) if result != "Cancelled" => {
                    show(
                        "Device setting saved",
                        "Dial mode was saved and applied to the active session.",
                    );
                }
                Ok(_) => {}
                Err(error) => show("Device setting failed", error.to_string()),
            },
            "Create Typing Speed dial mode for profile" => {
                profile_dial_mode_setup(row, false, false)?;
                return Ok(());
            }
            "Create Inference Tolerance dial mode for profile" => {
                profile_dial_mode_setup(row, true, false)?;
                return Ok(());
            }
            "Create Manual Inference dial mode for profile" => {
                profile_dial_mode_setup(row, false, true)?;
                return Ok(());
            }
            "Configure reversal filter" => {
                let Some(value) = line("Reversal window in ms, or 'inherit': ")? else {
                    continue;
                };
                if confirm(&format!("Apply reversal setting {value} to {}?", row.name))? {
                    match daemon::device_command(
                        &cli::path()?,
                        &["reversal-ms", &row.id, value.trim()],
                    ) {
                        Ok(_) => show(
                            "Device setting saved",
                            "The setting was validated, persisted, and applied where active.",
                        ),
                        Err(error) => show("Device setting failed", error.to_string()),
                    }
                }
            }
            "Configure a profile-specific setting" => {
                let path = cli::path()?;
                let cfg = Config::load(&path)?;
                let saved = cfg
                    .devices
                    .as_ref()
                    .and_then(|devices| devices.iter().find(|device| device.id == row.id))
                    .ok_or("device is not saved")?;
                let profiles = if saved.profile_order.is_empty() {
                    cfg.profiles
                        .iter()
                        .map(|profile| profile.name.clone())
                        .collect::<Vec<_>>()
                } else {
                    saved.profile_order.clone()
                };
                let Some(profile_index) = menu(
                    "Choose device profile",
                    "This edits saved settings without activating the profile",
                    &profiles,
                )?
                else {
                    continue;
                };
                let profile = &profiles[profile_index];
                let mut settings = vec!["Group".to_owned()];
                if remote {
                    settings.push("Dial mode".into());
                }
                if remote || row.driver.as_deref() == Some(afsun::hardware::mouse::Mouse::ID) {
                    settings.push("Reversal filter".into());
                }
                let Some(setting_index) = menu(
                    "Profile-specific setting",
                    format!("Device: {} · Profile: {profile}", row.name),
                    &settings,
                )?
                else {
                    continue;
                };
                let setting = match settings[setting_index].as_str() {
                    "Group" => "group",
                    "Dial mode" => "dial",
                    _ => "reversal-ms",
                };
                let value = if setting == "reversal-ms" {
                    line("Reversal window in ms, or 'inherit': ")?
                } else {
                    let definition = cfg
                        .profiles
                        .iter()
                        .find(|candidate| candidate.name == *profile)
                        .ok_or("profile is unavailable")?;
                    let values = if setting == "group" {
                        definition
                            .groups
                            .iter()
                            .map(|item| item.name.clone())
                            .collect::<Vec<_>>()
                    } else {
                        definition
                            .modes
                            .iter()
                            .map(|item| item.name.clone())
                            .collect::<Vec<_>>()
                    };
                    let mut values = values;
                    values.push("inherit".into());
                    menu(
                        "Choose setting",
                        format!("Device: {} · Profile: {profile}", row.name),
                        &values,
                    )?
                    .map(|index| values[index].clone())
                };
                if let Some(value) = value
                    && confirm(&format!(
                        "Set {setting} to {value} for {} in profile {profile}?",
                        row.name
                    ))?
                {
                    match daemon::device_command(
                        &path,
                        &["profile-setting", &row.id, profile, setting, value.trim()],
                    ) {
                        Ok(_) => show(
                            "Profile setting saved",
                            "The setting applies only when this device uses the selected profile.",
                        ),
                        Err(error) => show("Profile setting failed", error.to_string()),
                    }
                }
            }
            _ => return Ok(()),
        }
    }
}

fn hardware_screen(row: &DeviceRow) -> Result<()> {
    let inventory = match afsun::hardware::inventory::scan() {
        Ok(inventory) => inventory,
        Err(error) => {
            show("Hardware information unavailable", error.to_string());
            return Ok(());
        }
    };
    let Some(device) = inventory
        .devices
        .iter()
        .find(|device| afsun::devices::id(device).as_deref() == Some(row.id.as_str()))
    else {
        show(
            &format!("Devices / {} / Hardware", row.name),
            format!(
                "Device identity\n{}\n\nConnection and transport\n{}\n\nDriver\n{}\n\nRuntime state\n{}\n\nThe device is currently disconnected; saved identity and settings are retained.",
                row.id,
                row.transport,
                row.driver.as_deref().unwrap_or("Unknown"),
                row.state
            ),
        );
        return Ok(());
    };
    let driver = afsun::hardware::driver(device).ok();
    let required = driver
        .and_then(|driver| required_event_node(device, driver))
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();
    let mut interfaces = Vec::new();
    for interface in &device.interfaces {
        let role = if required.contains(&interface.node) {
            "Managed interface"
        } else {
            "Unmanaged sibling"
        };
        interfaces.push(format!(
            "{role}: {} · {} · {:?}",
            interface.name.as_deref().unwrap_or("Unknown interface"),
            interface.node.display(),
            interface.capabilities
        ));
    }
    let remote_mode = if row.capabilities.contains("Vendor Mode") {
        afsun::devices::RemoteMode::Vendor
    } else {
        afsun::devices::RemoteMode::StandardHid
    };
    if matches!(
        driver,
        Some(afsun::hardware::RemoteDriver::ID | afsun::hardware::RemoteDriver::BLUETOOTH_ID)
    ) {
        match remote_mode {
            afsun::devices::RemoteMode::StandardHid => {
                if let Ok((_, hidraw)) = afsun::hardware::RemoteDriver::managed_interface(device) {
                    interfaces.push(format!(
                        "Required Standard HID report interface: {} · read access",
                        hidraw.display()
                    ));
                }
            }
            afsun::devices::RemoteMode::Vendor if device.identity.bus == Some(3) => {
                if let Ok((hidraw, interface)) =
                    afsun::hardware::vendor::verified_usb_vendor_interface(device)
                {
                    interfaces.push(format!(
                        "Required Vendor Mode interface {interface}: {} · read/write access",
                        hidraw.display()
                    ));
                }
            }
            afsun::devices::RemoteMode::Vendor if device.identity.bus == Some(5) => {
                interfaces.push(
                    "Bluetooth Vendor Mode · verified BlueZ GATT session; no hidraw node required"
                        .into(),
                );
            }
            afsun::devices::RemoteMode::Vendor => {}
        }
    }
    let permission_status =
        record_from_device(device, remote_mode).is_some_and(|record| record.permission_available);
    let (identity_policy, config_summary) = cli::path()
        .ok()
        .and_then(|path| Config::load(&path).ok())
        .map_or_else(
            || ("Not enrolled".into(), "No saved configuration".into()),
            |cfg| {
                let policy = cfg
                    .devices
                    .iter()
                    .flatten()
                    .find(|saved| saved.id == row.id)
                    .map_or_else(
                        || "Not enrolled".into(),
                        |saved| format!("{:?}", saved.identity_policy),
                    );
                let overview =
                    device_overview_data(row, &cfg, None).unwrap_or_else(|error| error.to_string());
                (policy, overview)
            },
        );
    let body = format!(
        "Device identity\n{} · {}\n\nConnection and transport\n{}\n\nDriver\n{}\n\nRequired interfaces\n{}\n\nPermission status\n{}\n\nManageable controls\n{}\n\nEffective configuration\n{}\n\nRuntime state\n{}",
        row.id,
        identity_policy,
        row.transport,
        driver.unwrap_or("Unsupported"),
        if interfaces.is_empty() {
            "No verified interface".into()
        } else {
            interfaces.join("\n")
        },
        if permission_status {
            "Required interfaces and uinput accessible"
        } else {
            "Permission required or unavailable"
        },
        manageable_controls(row),
        config_summary,
        row.state
    );
    let options = vec![
        "Structured information".into(),
        "Advanced raw diagnostic output".into(),
    ];
    if let Some(selected) = menu(
        &format!("Devices / {} / Hardware", row.name),
        "Sibling interfaces are shown but remain unmanaged unless separately verified",
        &options,
    )? {
        if selected == 0 {
            show("Hardware information", body);
        } else {
            let raw = daemon::device_command(&cli::path()?, &["inspect", &row.id])
                .unwrap_or_else(|error| error.to_string());
            show("Advanced raw diagnostic output", raw);
        }
    }
    Ok(())
}

fn manageable_controls(row: &DeviceRow) -> String {
    match row.driver.as_deref() {
        Some(afsun::hardware::RemoteDriver::ID | afsun::hardware::RemoteDriver::BLUETOOTH_ID) => {
            let mode = if row.capabilities.contains("Vendor Mode") {
                afsun::devices::RemoteMode::Vendor
            } else {
                afsun::devices::RemoteMode::StandardHid
            };
            format!(
                "Configured controls: {}",
                afsun::devices::remote_controls(mode)
            )
        }
        Some(afsun::hardware::keyboard::Keyboard::ID) => {
            "Keyboard keys on the verified typing interface".into()
        }
        Some(afsun::hardware::mouse::Mouse::ID) => {
            "Mouse buttons and advertised wheel axes; pointer motion passes through".into()
        }
        _ => "No verified manageable controls".into(),
    }
}

fn required_event_node(
    device: &afsun::hardware::inventory::Device,
    driver: &str,
) -> Option<std::path::PathBuf> {
    match driver {
        afsun::hardware::RemoteDriver::ID | afsun::hardware::RemoteDriver::BLUETOOTH_ID => {
            afsun::hardware::RemoteDriver::managed_interface(device)
                .ok()
                .map(|(event, _)| event)
        }
        afsun::hardware::keyboard::Keyboard::ID => afsun::hardware::keyboard::interface(device)
            .ok()
            .flatten()
            .map(|interface| interface.node.clone()),
        afsun::hardware::mouse::Mouse::ID => afsun::hardware::mouse::interface(device)
            .ok()
            .flatten()
            .map(|interface| interface.node.clone()),
        _ => None,
    }
}

fn supported_unconfigured_controls(
    row: &DeviceRow,
    existing: &[BindingRow],
) -> Result<Vec<String>> {
    let inventory = afsun::hardware::inventory::scan()?;
    let Some(device) = inventory
        .devices
        .iter()
        .find(|device| afsun::devices::id(device).as_deref() == Some(row.id.as_str()))
    else {
        return Ok(Vec::new());
    };
    let Some(driver) = afsun::hardware::driver(device).ok() else {
        return Ok(Vec::new());
    };
    let Some(required_node) = required_event_node(device, driver) else {
        return Ok(Vec::new());
    };
    let mut controls = std::collections::BTreeSet::new();
    for interface in device
        .interfaces
        .iter()
        .filter(|interface| interface.node == required_node)
    {
        if let Some(codes) = &interface.capabilities.keys_and_buttons {
            for code in codes {
                let name = match code {
                    afsun::hardware::inventory::Control::Key(code)
                    | afsun::hardware::inventory::Control::Button(code) => {
                        format!("{:?}", evdev::KeyCode(*code))
                    }
                    _ => continue,
                };
                if control_supported(row.driver.as_deref().unwrap_or(""), &name) {
                    controls.insert(name);
                }
            }
        }
        if let Some(wheels) = interface.capabilities.wheels() {
            for wheel in wheels {
                match wheel {
                    afsun::hardware::inventory::Control::Wheel => {
                        controls.extend(["WHEEL_UP".into(), "WHEEL_DOWN".into()]);
                    }
                    afsun::hardware::inventory::Control::HorizontalWheel => {
                        controls.extend(["WHEEL_LEFT".into(), "WHEEL_RIGHT".into()]);
                    }
                    afsun::hardware::inventory::Control::Dial => {
                        controls.extend(["+".into(), "-".into()]);
                    }
                    _ => {}
                }
            }
        }
    }
    let existing = existing
        .iter()
        .map(|binding| binding.control.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    Ok(controls
        .into_iter()
        .filter(|control| !existing.contains(control.as_str()))
        .collect())
}

fn binding_browser(row: &DeviceRow) -> Result<()> {
    let mut selected = 0;
    let mut filter = String::new();
    let mut viewed_profile = None::<String>;
    loop {
        let path = cli::path()?;
        let cfg = if path.exists() {
            Config::load(&path)?
        } else {
            Config::initial()?
        };
        if viewed_profile.is_none() {
            viewed_profile = cfg
                .devices
                .iter()
                .flatten()
                .find(|device| device.id == row.id)
                .map(|device| device.profile.clone());
        }
        let profile_name = viewed_profile.as_deref().ok_or("device is not saved")?;
        let active_runtime_profile = daemon::managed_device_states().ok().and_then(|devices| {
            devices
                .into_iter()
                .find(|state| state.id == row.id)
                .map(|state| state.profile)
        });
        let all = binding_rows_for_profile(&cfg, &row.id, Some(profile_name))?;
        let visible = all
            .iter()
            .filter(|binding| {
                filter.is_empty()
                    || binding.control.to_ascii_lowercase().contains(&filter)
                    || binding.action.to_ascii_lowercase().contains(&filter)
                    || binding.source.to_ascii_lowercase().contains(&filter)
            })
            .cloned()
            .collect::<Vec<_>>();
        let mut items = visible
            .iter()
            .map(|binding| binding_label(binding, terminal_size().1))
            .collect::<Vec<_>>();
        let action_count = items.len();
        items.push(if filter.is_empty() {
            "Search bindings".into()
        } else {
            format!("Search: {filter} · change filter")
        });
        if !filter.is_empty() {
            items.push("Clear search".into());
        }
        items.extend([
            "Change viewed profile".into(),
            "Manage global device bindings · all profiles".into(),
            "Show supported unconfigured controls".into(),
            "Detect and add a binding".into(),
            "Back".into(),
        ]);
        let Some(index) = menu_with_selection(
            &format!("Devices / {} / {} / Bindings", row.name, profile_name),
            format!(
                "Viewing profile: {profile_name} · active runtime profile: {} · Enter edits, Esc returns",
                active_runtime_profile.as_deref().unwrap_or("unavailable")
            ),
            &items,
            &mut selected,
        )?
        else {
            return Ok(());
        };
        if index < action_count {
            binding_editor(
                row,
                &visible[index],
                profile_name,
                active_runtime_profile.as_deref(),
                "profile",
            )?;
            continue;
        }
        let mut next = action_count;
        if index == next {
            if let Some(text) = line("Search bindings by control, action, or source: ")? {
                filter = text.trim().to_ascii_lowercase();
            }
            selected = 0;
            continue;
        }
        next += 1;
        if !filter.is_empty() {
            if index == next {
                filter.clear();
                selected = 0;
                continue;
            }
            next += 1;
        }
        if index == next {
            let saved = cfg
                .devices
                .iter()
                .flatten()
                .find(|device| device.id == row.id)
                .ok_or("device is not saved")?;
            let names = if saved.profile_order.is_empty() {
                cfg.profiles
                    .iter()
                    .map(|profile| profile.name.clone())
                    .collect::<Vec<_>>()
            } else {
                saved.profile_order.clone()
            };
            if let Some(profile) = menu(
                &format!("Devices / {} / View profile", row.name),
                "Viewing another profile does not activate it",
                &names,
            )? {
                viewed_profile = Some(names[profile].clone());
                selected = 0;
            }
            continue;
        }
        next += 1;
        if index == next {
            global_binding_browser(row, profile_name, active_runtime_profile.as_deref())?;
            continue;
        }
        next += 1;
        if index == next {
            let unconfigured = supported_unconfigured_controls(row, &all)?;
            if unconfigured.is_empty() {
                show("Supported controls", "No additional verified controls.");
                continue;
            }
            let labels = unconfigured
                .iter()
                .map(|control| wizard::friendly_control(control))
                .collect::<Vec<_>>();
            if let Some(choice) = menu(
                &format!("Devices / {} / Supported controls", row.name),
                "Only controls from this verified interface are listed",
                &labels,
            )? {
                let blank = BindingRow {
                    control: unconfigured[choice].clone(),
                    action: "Native passthrough".into(),
                    kind: "Passthrough".into(),
                    source: "Native".into(),
                    repeat: "Off".into(),
                    repeat_source: "Application default".into(),
                    cycle_actions: Vec::new(),
                    macro_definition: None,
                    cycle_repeat: Default::default(),
                    cycle_repeat_source: "Application default".into(),
                };
                binding_editor(
                    row,
                    &blank,
                    profile_name,
                    active_runtime_profile.as_deref(),
                    "profile",
                )?;
            }
            continue;
        }
        next += 1;
        if index == next {
            if row.state != "active" {
                show(
                    "Binding capture unavailable",
                    format!(
                        "{} is {}. Start or enable this device first.",
                        row.name, row.state
                    ),
                );
            } else {
                wizard::run_for_device_profile(Some(&row.id), Some(profile_name))?;
            }
            continue;
        }
        return Ok(());
    }
}

fn macro_step_label(step: &afsun::config::MacroStep) -> String {
    use afsun::config::MacroStep;
    match step {
        MacroStep::Action { action } => format!("Action: {action}"),
        MacroStep::Text { text } => format!("Text: {text:?}"),
        MacroStep::Delay { delay_ms } => format!("Delay: {delay_ms} ms"),
    }
}

fn parse_macro_step(value: &str) -> Result<afsun::config::MacroStep> {
    use afsun::config::MacroStep;
    if let Some(action) = value.strip_prefix("action:") {
        if !matches!(
            afsun::engine::action(action)?,
            afsun::engine::Action::Keys(_) | afsun::engine::Action::Scroll(..)
        ) {
            return Err("macros accept keyboard, mouse-button, and wheel actions only".into());
        }
        Ok(MacroStep::Action {
            action: action.to_owned(),
        })
    } else if let Some(text) = value.strip_prefix("text:") {
        afsun::config::macro_text_actions(text)?;
        Ok(MacroStep::Text {
            text: text.to_owned(),
        })
    } else if let Some(delay) = value.strip_prefix("delay:") {
        Ok(MacroStep::Delay {
            delay_ms: delay.parse()?,
        })
    } else {
        Err("step must be action:ACTION, text:TEXT, or delay:MILLISECONDS".into())
    }
}

fn validate_macro_draft(control: &str, definition: &afsun::config::MacroDefinition) -> Result<()> {
    use afsun::config::MacroStep;
    if definition.steps.len() > afsun::config::MACRO_MAX_STEPS {
        return Err(format!(
            "a macro can contain at most {} steps",
            afsun::config::MACRO_MAX_STEPS
        )
        .into());
    }
    if definition.default_interval_ms > 10_000 {
        return Err("macro default interval must be 0..10000 ms".into());
    }
    let mut actions = 0u64;
    let mut delays = 0u64;
    for step in &definition.steps {
        match step {
            MacroStep::Action { action } => {
                if !matches!(
                    afsun::engine::action(action)?,
                    afsun::engine::Action::Keys(_) | afsun::engine::Action::Scroll(..)
                ) {
                    return Err(
                        "macros accept keyboard, mouse-button, and wheel actions only".into(),
                    );
                }
                actions += 1;
            }
            MacroStep::Text { text } => {
                if text.is_empty() || text.chars().count() > afsun::config::MACRO_MAX_TEXT_CHARS {
                    return Err("macro text must contain 1..=256 printable ASCII characters".into());
                }
                actions += afsun::config::macro_text_actions(text)?.len() as u64;
            }
            MacroStep::Delay { delay_ms } => {
                if *delay_ms > afsun::config::MACRO_MAX_STEP_DELAY_MS {
                    return Err("macro step delay must be 0..60000 ms".into());
                }
                delays = delays.saturating_add(u64::from(*delay_ms));
            }
        }
    }
    if actions > 0
        && delays.saturating_add(
            actions
                .saturating_sub(1)
                .saturating_mul(u64::from(definition.default_interval_ms)),
        ) > afsun::config::MACRO_MAX_TOTAL_MS
    {
        return Err("macro duration exceeds 120000 ms".into());
    }
    if !afsun::config::cycleable_control(control) {
        return Err(format!("macros are not supported for {control}").into());
    }
    Ok(())
}

fn macro_editor(
    device: &DeviceRow,
    binding: &BindingRow,
    profile: &str,
    active_profile: Option<&str>,
    default_scope: &str,
) -> Result<()> {
    let Some(scope) = choose_binding_scope(device, profile, active_profile, default_scope)? else {
        return Ok(());
    };
    let mut definition =
        binding
            .macro_definition
            .clone()
            .unwrap_or_else(|| afsun::config::MacroDefinition {
                default_interval_ms: 30,
                steps: Vec::new(),
            });
    loop {
        let mut items = definition
            .steps
            .iter()
            .enumerate()
            .map(|(index, step)| format!("{}. {}", index + 1, macro_step_label(step)))
            .collect::<Vec<_>>();
        let step_count = items.len();
        items.extend([
            "Add action".into(),
            "Add text".into(),
            "Add delay".into(),
            "Edit step".into(),
            "Reorder steps".into(),
            "Remove step".into(),
            format!(
                "Set default interval · {} ms",
                definition.default_interval_ms
            ),
            "Review and save macro".into(),
            "Remove macro at selected scope".into(),
            "Restore lower-scope macro".into(),
            "Cancel".into(),
        ]);
        let Some(choice) = menu(
            &format!("Devices / {} / {} / Macro", device.name, profile),
            format!(
                "Control: {} · viewed profile: {profile} · active profile: {} · destination: {}",
                binding.control,
                active_profile.unwrap_or("unavailable"),
                binding_destination_label(scope, profile)
            ),
            &items,
        )?
        else {
            return Ok(());
        };
        if choice < step_count {
            continue;
        }
        let operation = choice - step_count;
        match operation {
            0..=2 => {
                let prompt = match operation {
                    0 => "Action (e.g. Ctrl+L, Enter, Mouse.LeftClick, Mouse.ScrollUp): ",
                    1 => "Literal US-layout text (printable ASCII only): ",
                    _ => "Delay in milliseconds (0..60000): ",
                };
                let Some(value) = line(prompt)? else {
                    continue;
                };
                let value = match operation {
                    0 => format!("action:{}", value.trim()),
                    1 => format!("text:{value}"),
                    _ => format!("delay:{}", value.trim()),
                };
                match parse_macro_step(&value) {
                    Ok(step) => {
                        definition.steps.push(step);
                        if let Err(error) = validate_macro_draft(&binding.control, &definition) {
                            definition.steps.pop();
                            show("Macro step not added", error.to_string());
                        }
                    }
                    Err(error) => show("Invalid macro step", error.to_string()),
                }
            }
            3..=5 => {
                if definition.steps.is_empty() {
                    show("No macro steps", "Add a step first.");
                    continue;
                }
                let Some(positions) = line(if operation == 4 {
                    "Step positions (for edit/remove enter one number): "
                } else {
                    "Step position: "
                })?
                else {
                    continue;
                };
                let parsed = positions
                    .split_whitespace()
                    .map(str::parse::<usize>)
                    .collect::<std::result::Result<Vec<_>, _>>();
                let Ok(positions) = parsed else {
                    show("Invalid step position", "Use positive step numbers.");
                    continue;
                };
                if operation == 4 {
                    if positions.len() != 2
                        || positions
                            .iter()
                            .any(|position| !(1..=definition.steps.len()).contains(position))
                    {
                        show(
                            "Invalid step positions",
                            "Both positions must identify existing steps.",
                        );
                        continue;
                    }
                    let step = definition.steps.remove(positions[0] - 1);
                    definition.steps.insert(positions[1] - 1, step);
                } else if positions.len() != 1
                    || !(1..=definition.steps.len()).contains(&positions[0])
                {
                    show("Invalid step position", "That step does not exist.");
                    continue;
                } else if operation == 5 {
                    let Some(value) = line("Replacement step (action:..., text:..., delay:...): ")?
                    else {
                        continue;
                    };
                    match parse_macro_step(&value) {
                        Ok(step) => {
                            let previous =
                                std::mem::replace(&mut definition.steps[positions[0] - 1], step);
                            if let Err(error) = validate_macro_draft(&binding.control, &definition)
                            {
                                definition.steps[positions[0] - 1] = previous;
                                show("Invalid macro", error.to_string());
                            }
                        }
                        Err(error) => show("Invalid macro step", error.to_string()),
                    }
                } else {
                    definition.steps.remove(positions[0] - 1);
                }
            }
            6 => {
                let Some(value) = line("Default interval between actions in ms (0..10000): ")?
                else {
                    continue;
                };
                match value.trim().parse::<u32>() {
                    Ok(interval) => {
                        let old = definition.default_interval_ms;
                        definition.default_interval_ms = interval;
                        if let Err(error) = validate_macro_draft(&binding.control, &definition) {
                            definition.default_interval_ms = old;
                            show("Invalid macro interval", error.to_string());
                        }
                    }
                    Err(_) => show(
                        "Invalid macro interval",
                        "Enter an unsigned millisecond value.",
                    ),
                }
            }
            7 => {
                if let Err(error) = afsun::config::validate_macro(&binding.control, &definition) {
                    show("Macro not saved", error.to_string());
                    continue;
                }
                if binding.repeat.starts_with("On")
                    && !confirm(
                        "Hold-to-Repeat is enabled for this control. Remove that policy as part of this atomic macro save?",
                    )?
                {
                    continue;
                }
                let same_scope_cycle = !binding.cycle_actions.is_empty()
                    && binding.source == binding_destination_label(scope, profile);
                if same_scope_cycle
                    && !confirm(
                        "A cycle exists at this destination scope. Replace it with the macro in the same atomic save?",
                    )?
                {
                    continue;
                }
                let mut args = match scope {
                    "profile" => vec![
                        "profile-macro".into(),
                        device.id.clone(),
                        profile.into(),
                        binding.control.clone(),
                    ],
                    "shared" => {
                        let cfg = Config::load(&cli::path()?)?;
                        let group = cfg
                            .devices
                            .iter()
                            .flatten()
                            .find(|saved| saved.id == device.id)
                            .and_then(|saved| {
                                saved
                                    .profile_overrides
                                    .get(profile)
                                    .and_then(|o| o.group.as_deref())
                                    .or(saved.group.as_deref())
                            })
                            .or_else(|| {
                                cfg.profiles
                                    .iter()
                                    .find(|item| item.name == profile)
                                    .map(|item| item.group.as_str())
                            })
                            .ok_or("profile group is unavailable")?;
                        vec![
                            "shared-macro".into(),
                            profile.into(),
                            group.into(),
                            binding.control.clone(),
                        ]
                    }
                    _ => vec!["macro".into(), device.id.clone(), binding.control.clone()],
                };
                args.push("replace".into());
                args.push(definition.default_interval_ms.to_string());
                args.extend(definition.steps.iter().map(afsun::devices::macro_cli_step));
                let affected = if scope == "shared" {
                    let cfg = Config::load(&cli::path()?)?;
                    shared_affected_devices(&cfg, profile, &args[2])
                } else {
                    Vec::new()
                };
                let affected_text = if affected.is_empty() {
                    String::new()
                } else {
                    format!("\nMay affect enrolled devices: {}", affected.join(", "))
                };
                let preview = format!(
                    "Device: {}\nViewed profile: {profile}\nActive profile: {}\nControl: {}\n{}\nScope: {}{}",
                    device.name,
                    active_profile.unwrap_or("unavailable"),
                    binding.control,
                    afsun::devices::macro_description(&definition),
                    binding_destination_label(scope, profile),
                    affected_text
                );
                show("Review sequential macro", preview);
                if confirm("Save and apply this macro? No steps execute in the editor.")? {
                    let refs = args.iter().map(String::as_str).collect::<Vec<_>>();
                    match daemon::device_command(&cli::path()?, &refs) {
                        Ok(_) => show(
                            "Macro saved",
                            "The macro was saved and applied to this device.",
                        ),
                        Err(error) => show("Macro update failed", error.to_string()),
                    }
                }
                return Ok(());
            }
            8 | 9 => {
                let args = match scope {
                    "profile" => vec![
                        "profile-macro".to_owned(),
                        device.id.clone(),
                        profile.to_owned(),
                        binding.control.clone(),
                        "inherit".into(),
                    ],
                    "shared" => {
                        let cfg = Config::load(&cli::path()?)?;
                        let group = cfg
                            .devices
                            .iter()
                            .flatten()
                            .find(|saved| saved.id == device.id)
                            .and_then(|saved| {
                                saved
                                    .profile_overrides
                                    .get(profile)
                                    .and_then(|o| o.group.as_deref())
                                    .or(saved.group.as_deref())
                            })
                            .or_else(|| {
                                cfg.profiles
                                    .iter()
                                    .find(|item| item.name == profile)
                                    .map(|item| item.group.as_str())
                            })
                            .ok_or("profile group is unavailable")?
                            .to_owned();
                        vec![
                            "shared-macro".into(),
                            profile.into(),
                            group,
                            binding.control.clone(),
                            "inherit".into(),
                        ]
                    }
                    _ => vec![
                        "macro".into(),
                        device.id.clone(),
                        binding.control.clone(),
                        "inherit".into(),
                    ],
                };
                let cfg = Config::load(&cli::path()?)?;
                let affected = if scope == "shared" {
                    shared_affected_devices(&cfg, profile, &args[2])
                } else {
                    Vec::new()
                };
                let label = if operation == 8 {
                    "Remove macro at selected scope"
                } else {
                    "Restore lower-scope macro"
                };
                let prompt = if affected.is_empty() {
                    format!(
                        "{label} for {} at {}?",
                        binding.control,
                        binding_destination_label(scope, profile)
                    )
                } else {
                    format!(
                        "{label} for {} at {}?\nAffected devices: {}",
                        binding.control,
                        binding_destination_label(scope, profile),
                        affected.join(", ")
                    )
                };
                if confirm(&prompt)? {
                    let refs = args.iter().map(String::as_str).collect::<Vec<_>>();
                    match daemon::device_command(&cli::path()?, &refs) {
                        Ok(_) => show("Macro updated", "The selected macro scope was cleared."),
                        Err(error) => show("Macro update failed", error.to_string()),
                    }
                }
                return Ok(());
            }
            _ => return Ok(()),
        }
    }
}

fn select_command_action() -> Result<Option<String>> {
    loop {
        let definitions = crate::activity::list()?;
        let mut choices = definitions
            .iter()
            .map(|definition| format!("Select {} · {:?}", definition.name, definition.kind))
            .collect::<Vec<_>>();
        choices.extend([
            "Create a new command or script".into(),
            "Inspect or test an existing command".into(),
            "Cancel".into(),
        ]);
        let Some(selection) = menu(
            "Execute a command or script",
            command_execution_status(),
            &choices,
        )?
        else {
            return Ok(None);
        };
        if selection < definitions.len() {
            return Ok(Some(format!("bash:{}", definitions[selection].name)));
        }
        if selection == definitions.len() {
            let kinds = vec![
                "Shell command".into(),
                "Bash script".into(),
                "Python script (python3 required to run)".into(),
                "Executable/program with arguments".into(),
                "Cancel".into(),
            ];
            let Some(kind_choice) = menu(
                "Create command",
                "The editor opens in this terminal. Nothing is executed while creating or binding a command.",
                &kinds,
            )?
            else {
                continue;
            };
            if kind_choice == kinds.len() - 1 {
                continue;
            }
            let Some(name) = line("Command name: ")? else {
                continue;
            };
            let kind = match kind_choice {
                0 => crate::activity::CommandKind::Shell,
                1 => crate::activity::CommandKind::Bash,
                2 => crate::activity::CommandKind::Python,
                _ => crate::activity::CommandKind::Program,
            };
            match crate::activity::edit(name.trim(), kind, None) {
                Ok(()) => return Ok(Some(format!("bash:{}", name.trim()))),
                Err(error) => show("Command not saved", error.to_string()),
            }
            continue;
        }
        if selection == definitions.len() + 1 {
            if definitions.is_empty() {
                show("No saved commands", "Create a command first.");
                continue;
            }
            let names = definitions
                .iter()
                .map(|definition| format!("{} · {:?}", definition.name, definition.kind))
                .collect::<Vec<_>>();
            let Some(index) = menu(
                "Inspect or test command",
                "Inspection does not execute. Testing requires explicit confirmation.",
                &names,
            )?
            else {
                continue;
            };
            let definition = &definitions[index];
            show(&format!("Command / {}", definition.name), &definition.body);
            if confirm(&format!(
                "Run {} once as your current user?",
                definition.name
            ))? {
                match crate::activity::Commands::run_once(&definition.name) {
                    Ok(()) => show("Command completed", "The command exited successfully."),
                    Err(error) => show("Command failed", error.to_string()),
                }
            }
            continue;
        }
        return Ok(None);
    }
}

fn binding_editor(
    device: &DeviceRow,
    binding: &BindingRow,
    profile: &str,
    active_profile: Option<&str>,
    default_scope: &str,
) -> Result<()> {
    let cycleable = afsun::config::cycleable_control(&binding.control);
    let macro_choice = if binding_is_macro(binding) {
        "Edit sequential macro"
    } else {
        "Create sequential macro"
    };
    loop {
        let mut choices = vec!["Edit action".into(), macro_choice.into()];
        if binding.cycle_actions.is_empty()
            && !binding_is_macro(binding)
            && repeat_eligible(&binding.control)
        {
            choices.push("Configure Hold-to-Repeat".into());
        }
        if cycleable {
            choices.push(if binding.cycle_actions.is_empty() {
                "Create cycle".into()
            } else {
                "Edit cycle and repeat mode".into()
            });
        }
        choices.extend([
            "Restore inherited behavior / native passthrough".into(),
            "Explicitly disable control".into(),
            "Binding details".into(),
            "Back".into(),
        ]);
        let Some(index) = menu(
            &format!(
                "Devices / {} / {} / {}",
                device.name, profile, binding.control
            ),
            format!(
                "Viewed profile: {profile} · active: {} · effective: {} · source: {} · {} · repeat: {}",
                active_profile.unwrap_or("unavailable"),
                binding.action,
                binding.source,
                binding.kind,
                binding.repeat
            ),
            &choices,
        )?
        else {
            return Ok(());
        };
        let choice = choices[index].as_str();
        if choice == "Back" {
            return Ok(());
        }
        if choice == "Binding details" {
            show(
                &format!("Devices / {} / Binding details", device.name),
                format!(
                    "Physical control: {}\nEffective action: {}\nType: {}\nSource: {}\nRepeat: {}\nRepeat source: {}\nCycle actions: {}\nCycle repeat: {:?} · {} / {} ms · {}",
                    binding.control,
                    binding.action,
                    binding.kind,
                    binding.source,
                    binding.repeat,
                    binding.repeat_source,
                    if binding.cycle_actions.is_empty() {
                        "none".into()
                    } else {
                        binding.cycle_actions.join(" → ")
                    },
                    binding.cycle_repeat.mode,
                    binding.cycle_repeat.repeat_delay_ms,
                    binding.cycle_repeat.repeat_interval_ms,
                    binding.cycle_repeat_source
                ),
            );
            continue;
        }
        if choice == macro_choice {
            macro_editor(device, binding, profile, active_profile, default_scope)?;
            return Ok(());
        }
        if choice == "Configure Hold-to-Repeat" {
            repeat_editor(device, binding, profile, active_profile, default_scope)?;
            return Ok(());
        }
        if choice == "Create cycle" || choice == "Edit cycle and repeat mode" {
            cycle_editor(device, binding, profile, active_profile, default_scope)?;
            return Ok(());
        }
        if choice == "Edit action" {
            let categories = vec![
                "Key, shortcut, mouse action, or internal action".into(),
                "Execute a command or script".into(),
                "Cancel".into(),
            ];
            let Some(category) = menu(
                "Binding action",
                "Command bindings use the existing bash:NAME syntax and remain disabled unless the daemon was started with --allow-bash.",
                &categories,
            )?
            else {
                continue;
            };
            if category == 2 {
                continue;
            }
            let action = if category == 1 {
                let Some(action) = select_command_action()? else {
                    continue;
                };
                action
            } else {
                let include_dial = matches!(
                    device.driver.as_deref(),
                    Some(afsun::hardware::RemoteDriver::ID)
                        | Some(afsun::hardware::RemoteDriver::BLUETOOTH_ID)
                );
                let internal_actions =
                    afsun::engine::internal_action_names(include_dial).join(", ");
                let Some(action) = line(&format!(
                    "Action (key, shortcut, mouse action, disabled; internal: {internal_actions}): "
                ))?
                else {
                    continue;
                };
                action
            };
            let action = action.trim();
            if action.is_empty() {
                continue;
            }
            let Some(scope) = choose_binding_scope(device, profile, active_profile, default_scope)?
            else {
                continue;
            };
            let (args, prompt) = if action == "inherit" {
                let args = if binding_is_cycle(binding) {
                    match scope {
                        "profile" => vec![
                            "profile-cycle".to_owned(),
                            device.id.clone(),
                            profile.into(),
                            binding.control.clone(),
                            "inherit".into(),
                        ],
                        "shared" => {
                            let cfg = Config::load(&cli::path()?)?;
                            let definition = cfg
                                .profiles
                                .iter()
                                .find(|candidate| candidate.name == profile)
                                .ok_or("profile is unavailable")?;
                            let group = cfg
                                .devices
                                .as_ref()
                                .and_then(|devices| {
                                    devices.iter().find(|saved| saved.id == device.id)
                                })
                                .and_then(|saved| {
                                    saved
                                        .profile_overrides
                                        .get(profile)
                                        .and_then(|override_| override_.group.as_ref())
                                        .or(saved.group.as_ref())
                                })
                                .cloned()
                                .unwrap_or_else(|| definition.group.clone());
                            vec![
                                "cycle".into(),
                                profile.into(),
                                group,
                                binding.control.clone(),
                                "clear".into(),
                            ]
                        }
                        _ => vec![
                            "cycle".to_owned(),
                            device.id.clone(),
                            binding.control.clone(),
                            "inherit".into(),
                        ],
                    }
                } else if scope == "profile" {
                    vec![
                        "profile-unbind".into(),
                        device.id.clone(),
                        profile.into(),
                        binding.control.clone(),
                    ]
                } else if scope == "shared" {
                    let cfg = Config::load(&cli::path()?)?;
                    let saved = cfg
                        .devices
                        .as_ref()
                        .and_then(|devices| devices.iter().find(|saved| saved.id == device.id))
                        .ok_or("device is not saved")?;
                    let definition = cfg
                        .profiles
                        .iter()
                        .find(|candidate| candidate.name == profile)
                        .ok_or("profile is unavailable")?;
                    let group = saved
                        .profile_overrides
                        .get(profile)
                        .and_then(|override_| override_.group.as_deref())
                        .or(saved.group.as_deref())
                        .unwrap_or(&definition.group)
                        .to_owned();
                    vec![
                        "shared-unbind".into(),
                        profile.into(),
                        group,
                        binding.control.clone(),
                    ]
                } else {
                    vec!["unbind".into(), device.id.clone(), binding.control.clone()]
                };
                (
                    args,
                    format!(
                        "Remove the override for {} at {}? The next lower-priority source will become effective.",
                        binding.control,
                        binding_destination_label(scope, profile)
                    ),
                )
            } else if action == "disabled" {
                if scope == "profile" {
                    let args = [
                        "profile-disable-binding".to_owned(),
                        device.id.clone(),
                        profile.into(),
                        binding.control.clone(),
                    ];
                    if confirm(&format!(
                        "Explicitly disable {} for {} in profile {profile}?",
                        binding.control, device.name
                    ))? {
                        let args = args.iter().map(String::as_str).collect::<Vec<_>>();
                        match daemon::device_command(&cli::path()?, &args) {
                            Ok(_) => {
                                show("Binding saved", "The profile-specific control is disabled.")
                            }
                            Err(error) => show("Binding update failed", error.to_string()),
                        }
                    }
                    continue;
                }
                let args = if scope == "shared" {
                    let cfg = Config::load(&cli::path()?)?;
                    let saved = cfg
                        .devices
                        .as_ref()
                        .and_then(|devices| devices.iter().find(|saved| saved.id == device.id))
                        .ok_or("device is not saved")?;
                    let definition = cfg
                        .profiles
                        .iter()
                        .find(|candidate| candidate.name == profile)
                        .ok_or("profile is unavailable")?;
                    let group = saved
                        .profile_overrides
                        .get(profile)
                        .and_then(|override_| override_.group.as_deref())
                        .or(saved.group.as_deref())
                        .unwrap_or(&definition.group)
                        .to_owned();
                    vec![
                        "shared-disable-binding".to_owned(),
                        profile.into(),
                        group,
                        binding.control.clone(),
                    ]
                } else {
                    vec![
                        "disable-binding".into(),
                        device.id.clone(),
                        binding.control.clone(),
                    ]
                };
                (
                    args,
                    format!("Explicitly disable {} on {}?", binding.control, device.name),
                )
            } else {
                let args = match scope {
                    "profile" => vec![
                        "profile-bind".to_owned(),
                        device.id.clone(),
                        profile.into(),
                        binding.control.clone(),
                        action.into(),
                        "repeat".into(),
                        "keep".into(),
                    ],
                    "shared" => {
                        let cfg = Config::load(&cli::path()?)?;
                        let saved = cfg
                            .devices
                            .as_ref()
                            .and_then(|devices| devices.iter().find(|saved| saved.id == device.id))
                            .ok_or("device is not saved")?;
                        let definition = cfg
                            .profiles
                            .iter()
                            .find(|candidate| candidate.name == profile)
                            .ok_or("profile is unavailable")?;
                        let group = saved
                            .profile_overrides
                            .get(profile)
                            .and_then(|override_| override_.group.as_deref())
                            .or(saved.group.as_deref())
                            .unwrap_or(&definition.group)
                            .to_owned();
                        vec![
                            "shared-bind".to_owned(),
                            profile.into(),
                            group,
                            binding.control.clone(),
                            action.into(),
                            "repeat".into(),
                            "keep".into(),
                        ]
                    }
                    _ => vec![
                        "bind".to_owned(),
                        device.id.clone(),
                        binding.control.clone(),
                        action.into(),
                        "repeat".into(),
                        "keep".into(),
                    ],
                };
                (
                    args,
                    format!(
                        "Set {} to {action} for {} at {}?",
                        binding.control,
                        device.name,
                        binding_destination_label(scope, profile)
                    ),
                )
            };
            let mut prompt = prompt;
            if scope == "shared" {
                let config = Config::load(&cli::path()?)?;
                let group = args.get(2).map(String::as_str).unwrap_or("");
                let affected = shared_affected_devices(&config, profile, group);
                prompt = format!(
                    "{prompt}\nShared change may affect: {}",
                    if affected.is_empty() {
                        "no enrolled devices".into()
                    } else {
                        affected.join(", ")
                    }
                );
            }
            if scope == "profile" {
                let config = Config::load(&cli::path()?)?;
                if let Some(global) = config
                    .devices
                    .iter()
                    .flatten()
                    .find(|saved| saved.id == device.id)
                    .and_then(|saved| saved.bindings.get(&binding.control))
                    && matches!(global.as_str(), "profile.next" | "profile.previous")
                {
                    prompt = format!(
                        "Warning: this profile binding shadows global {} on this control.\n{prompt}",
                        global
                    );
                }
            }
            if confirm(&prompt)? {
                let args = args.iter().map(String::as_str).collect::<Vec<_>>();
                match daemon::device_command(&cli::path()?, &args) {
                    Ok(_) => show(
                        "Binding saved",
                        "The device binding was validated, saved, and applied where active.",
                    ),
                    Err(error) => show("Binding update failed", error.to_string()),
                }
            }
            continue;
        }
        if choice == "Restore inherited behavior / native passthrough"
            || choice == "Explicitly disable control"
        {
            let Some(scope) = choose_binding_scope(device, profile, active_profile, default_scope)?
            else {
                continue;
            };
            let cfg = Config::load(&cli::path()?)?;
            let saved = cfg
                .devices
                .iter()
                .flatten()
                .find(|saved| saved.id == device.id)
                .ok_or("device is not saved")?;
            let definition = cfg
                .profiles
                .iter()
                .find(|candidate| candidate.name == profile)
                .ok_or("profile is unavailable")?;
            let group = saved
                .profile_overrides
                .get(profile)
                .and_then(|override_| override_.group.as_deref())
                .or(saved.group.as_deref())
                .unwrap_or(&definition.group);
            let is_cycle = binding_is_cycle(binding);
            let disabling = choice == "Explicitly disable control";
            let args = binding_scope_command(
                scope,
                &device.id,
                profile,
                group,
                &binding.control,
                is_cycle,
                disabling,
            );
            let scope_label = match scope {
                "profile" => format!("device profile {profile}"),
                "shared" => format!("shared profile {profile}/{group}"),
                _ => "all profiles on this device".into(),
            };
            let mut prompt = if disabling {
                format!(
                    "Explicitly disable {} for {} at {}?",
                    binding.control, device.name, scope_label
                )
            } else {
                format!(
                    "Remove the override for {} on {} at {}? The next lower-priority binding will become effective; native passthrough applies if no binding remains.",
                    binding.control, device.name, scope_label
                )
            };
            if scope == "shared" {
                let affected = shared_affected_devices(&cfg, profile, group);
                prompt.push_str(&format!(
                    "\nAffected assigned devices: {}",
                    if affected.is_empty() {
                        "none currently enrolled".into()
                    } else {
                        affected.join(", ")
                    }
                ));
            }
            if confirm(&prompt)? {
                let args = args.iter().map(String::as_str).collect::<Vec<_>>();
                match daemon::device_command(&cli::path()?, &args) {
                    Ok(_) => show(
                        "Binding saved",
                        "Configuration was saved and applied where active.",
                    ),
                    Err(error) => show("Binding update failed", error.to_string()),
                }
            }
        }
    }
}

fn repeat_eligible(control: &str) -> bool {
    control.starts_with("KEY_")
        || control.starts_with("BTN_")
        || matches!(
            control,
            "K1" | "K2" | "K3" | "K4" | "K5" | "K6" | "K7" | "K8" | "K9" | "K10" | "DIAL_PRESS"
        )
}

fn repeat_editor(
    device: &DeviceRow,
    binding: &BindingRow,
    profile: &str,
    active_profile: Option<&str>,
    default_scope: &str,
) -> Result<()> {
    if binding_is_macro(binding) {
        show(
            "Repeat unavailable",
            "Sequential macros already schedule their actions and cannot use Hold-to-Repeat.",
        );
        return Ok(());
    }
    if !repeat_eligible(&binding.control) {
        show(
            "Repeat unavailable",
            "Hold-to-Repeat applies to keys, mouse buttons, and shortcut remote buttons. Wheel and dial steps are discrete.",
        );
        return Ok(());
    }
    let Some(scope) = choose_binding_scope(device, profile, active_profile, default_scope)? else {
        return Ok(());
    };
    let options = vec![
        "Set delay and interval".into(),
        "Disable custom repeat".into(),
        "Restore inherited repeat policy".into(),
        "Back".into(),
    ];
    let Some(choice) = menu(
        &format!("Devices / {} / {} / Repeat", device.name, profile),
        format!(
            "{} · current: {} · destination: {}",
            binding.control,
            binding.repeat,
            binding_destination_label(scope, profile)
        ),
        &options,
    )?
    else {
        return Ok(());
    };
    if choice == 3 {
        return Ok(());
    }
    let path = cli::path()?;
    let profile_scoped = scope == "profile";
    let shared_prefix = if scope == "shared" {
        let cfg = Config::load(&path)?;
        let definition = cfg
            .profiles
            .iter()
            .find(|candidate| candidate.name == profile)
            .ok_or("profile is unavailable")?;
        let group = cfg
            .devices
            .iter()
            .flatten()
            .find(|saved| saved.id == device.id)
            .and_then(|saved| {
                saved
                    .profile_overrides
                    .get(profile)
                    .and_then(|override_| override_.group.as_ref())
                    .or(saved.group.as_ref())
            })
            .cloned()
            .unwrap_or_else(|| definition.group.clone());
        Some((group, binding.action.clone()))
    } else {
        None
    };
    let (args, mut prompt) = match choice {
        0 => {
            let Some(values) = line("Initial delay and interval in ms (example: 300 100): ")?
            else {
                return Ok(());
            };
            let fields = values.split_whitespace().collect::<Vec<_>>();
            if fields.len() != 2 || fields.iter().any(|value| value.parse::<u32>().is_err()) {
                show(
                    "Invalid repeat timing",
                    "Enter two unsigned millisecond values: delay interval.",
                );
                return Ok(());
            }
            (
                if profile_scoped {
                    vec![
                        "profile-repeat".into(),
                        device.id.clone(),
                        profile.into(),
                        binding.control.clone(),
                        "enable".into(),
                        fields[0].into(),
                        fields[1].into(),
                    ]
                } else if let Some((group, action)) = &shared_prefix {
                    vec![
                        "shared-bind".into(),
                        profile.into(),
                        group.clone(),
                        binding.control.clone(),
                        action.clone(),
                        "repeat".into(),
                        "enable".into(),
                        fields[0].into(),
                        fields[1].into(),
                    ]
                } else {
                    vec![
                        "repeat".to_owned(),
                        device.id.clone(),
                        binding.control.clone(),
                        fields[0].to_owned(),
                        fields[1].to_owned(),
                    ]
                },
                format!(
                    "Set Hold-to-Repeat timing to {} ms / {} ms for {}?",
                    fields[0], fields[1], binding.control
                ),
            )
        }
        1 => (
            if profile_scoped {
                vec![
                    "profile-repeat".into(),
                    device.id.clone(),
                    profile.into(),
                    binding.control.clone(),
                    "disable".into(),
                ]
            } else if let Some((group, action)) = &shared_prefix {
                vec![
                    "shared-bind".into(),
                    profile.into(),
                    group.clone(),
                    binding.control.clone(),
                    action.clone(),
                    "repeat".into(),
                    "disable".into(),
                ]
            } else {
                vec![
                    "repeat".to_owned(),
                    device.id.clone(),
                    binding.control.clone(),
                    "disable".into(),
                ]
            },
            format!("Disable custom repeat for {}?", binding.control),
        ),
        _ => (
            if profile_scoped {
                vec![
                    "profile-repeat".into(),
                    device.id.clone(),
                    profile.into(),
                    binding.control.clone(),
                    "inherit".into(),
                ]
            } else if let Some((group, action)) = &shared_prefix {
                vec![
                    "shared-bind".into(),
                    profile.into(),
                    group.clone(),
                    binding.control.clone(),
                    action.clone(),
                    "repeat".into(),
                    "inherit".into(),
                ]
            } else {
                vec![
                    "repeat".to_owned(),
                    device.id.clone(),
                    binding.control.clone(),
                    "inherit".into(),
                ]
            },
            format!("Restore inherited repeat behavior for {}?", binding.control),
        ),
    };
    prompt.push_str(&format!(
        "\nDestination: {}",
        binding_destination_label(scope, profile)
    ));
    if let Some((group, _)) = &shared_prefix {
        let cfg = Config::load(&path)?;
        let affected = shared_affected_devices(&cfg, profile, group);
        prompt.push_str(&format!(
            "\nAffected assigned devices: {}",
            if affected.is_empty() {
                "none currently enrolled".into()
            } else {
                affected.join(", ")
            }
        ));
    }
    if confirm(&prompt)? {
        let args = args.iter().map(String::as_str).collect::<Vec<_>>();
        match daemon::device_command(&path, &args) {
            Ok(_) => show(
                "Repeat setting saved",
                "The validated setting was saved and applied to the active device.",
            ),
            Err(error) => show("Repeat update failed", error.to_string()),
        }
    }
    Ok(())
}

fn cycle_editor(
    device: &DeviceRow,
    binding: &BindingRow,
    profile: &str,
    active_profile: Option<&str>,
    default_scope: &str,
) -> Result<()> {
    let Some(scope) = choose_binding_scope(device, profile, active_profile, default_scope)? else {
        return Ok(());
    };
    let mut actions = binding.cycle_actions.clone();
    if actions.is_empty()
        && !binding_is_macro(binding)
        && binding.action != "Native passthrough"
        && binding.action != "Unbound"
    {
        actions.push(binding.action.clone());
    }
    let mut repeat_mode = vec!["keep".to_owned()];
    loop {
        let listing = if actions.is_empty() {
            "No cycle actions yet".into()
        } else {
            actions
                .iter()
                .enumerate()
                .map(|(index, action)| format!("{}. {action}", index + 1))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let options = vec![
            "Add action".into(),
            "Edit selected action".into(),
            "Move action".into(),
            "Remove action".into(),
            "Cycle repeat mode".into(),
            "Review and save cycle".into(),
            "Remove cycle".into(),
            "Restore inherited cycle".into(),
            "Cancel".into(),
        ];
        let Some(choice) = menu(
            &format!(
                "Devices / {} / {} / Cycle / {}",
                device.name, profile, binding.control
            ),
            format!(
                "{listing}\n\nRepeat policy: {} · destination: {}",
                cycle_repeat_label(&repeat_mode, binding),
                binding_destination_label(scope, profile)
            ),
            &options,
        )?
        else {
            return Ok(());
        };
        match choice {
            0 => {
                let Some(action) = line("Action to add: ")? else {
                    continue;
                };
                match afsun::engine::action(action.trim()) {
                    Ok(_) if actions.len() < 32 => actions.push(action.trim().into()),
                    Ok(_) => show("Cycle full", "A cycle can contain at most 32 actions."),
                    Err(error) => show("Invalid action", error.to_string()),
                }
            }
            1 if !actions.is_empty() => {
                let labels = actions
                    .iter()
                    .enumerate()
                    .map(|(index, action)| format!("{}. {action}", index + 1))
                    .collect::<Vec<_>>();
                if let Some(selected) = menu(
                    "Cycle / Edit action",
                    "Select the action to replace",
                    &labels,
                )? && let Some(action) = line("Replacement action: ")?
                {
                    match afsun::engine::action(action.trim()) {
                        Ok(_) => actions[selected] = action.trim().into(),
                        Err(error) => show("Invalid action", error.to_string()),
                    }
                }
            }
            2 if !actions.is_empty() => {
                let Some(values) = line("Move action: from-position to-position: ")? else {
                    continue;
                };
                let fields = values.split_whitespace().collect::<Vec<_>>();
                let parsed = fields
                    .iter()
                    .map(|value| value.parse::<usize>())
                    .collect::<std::result::Result<Vec<_>, _>>();
                if let Ok(positions) = parsed {
                    if positions.len() != 2 {
                        show("Invalid positions", "Enter two positive action numbers.");
                        continue;
                    }
                    if positions
                        .iter()
                        .all(|position| (1..=actions.len()).contains(position))
                    {
                        let action = actions.remove(positions[0] - 1);
                        actions.insert(positions[1] - 1, action);
                    } else {
                        show(
                            "Invalid position",
                            "Positions must refer to existing cycle actions.",
                        );
                    }
                } else {
                    show("Invalid positions", "Enter two positive action numbers.");
                }
            }
            3 if !actions.is_empty() => {
                let Some(value) = line("Action number to remove: ")? else {
                    continue;
                };
                let Ok(position) = value.trim().parse::<usize>() else {
                    show("Invalid position", "Enter a positive action number.");
                    continue;
                };
                if position == 0 || position > actions.len() {
                    show(
                        "Invalid position",
                        "That action number is not in the cycle.",
                    );
                    continue;
                }
                if actions.len() <= 2 {
                    let options = if scope == "shared" {
                        vec![
                            "Remove the shared cycle; use ordinary binding/default".into(),
                            "Cancel removal".into(),
                        ]
                    } else {
                        vec![
                            format!(
                                "Disable cycle at {}",
                                binding_destination_label(scope, profile)
                            ),
                            "Restore the next lower-scope cycle".into(),
                            "Cancel removal".into(),
                        ]
                    };
                    if let Some(remove) = menu(
                        "Cycle would be too short",
                        format!(
                            "Removing this action leaves fewer than two. Effective ordinary behavior after removal: {}",
                            binding.action
                        ),
                        &options,
                    )? && ((scope == "shared" && remove == 0)
                        || (scope != "shared" && remove < 2))
                    {
                        let operation = if scope == "shared" {
                            "remove"
                        } else if remove == 0 {
                            "disable"
                        } else {
                            "inherit"
                        };
                        if confirm(&format!(
                            "Apply cycle operation '{operation}' to {} at {}?",
                            binding.control,
                            binding_destination_label(scope, profile)
                        ))? {
                            let cfg = Config::load(&cli::path()?)?;
                            let definition = cfg
                                .profiles
                                .iter()
                                .find(|candidate| candidate.name == profile)
                                .ok_or("profile is unavailable")?;
                            let group = cfg
                                .devices
                                .iter()
                                .flatten()
                                .find(|saved| saved.id == device.id)
                                .and_then(|saved| {
                                    saved
                                        .profile_overrides
                                        .get(profile)
                                        .and_then(|override_| override_.group.as_deref())
                                        .or(saved.group.as_deref())
                                })
                                .unwrap_or(&definition.group);
                            let args = if scope == "shared" {
                                vec![
                                    "cycle".into(),
                                    profile.into(),
                                    group.into(),
                                    binding.control.clone(),
                                    "clear".into(),
                                ]
                            } else {
                                binding_scope_command(
                                    scope,
                                    &device.id,
                                    profile,
                                    group,
                                    &binding.control,
                                    true,
                                    remove == 0,
                                )
                            };
                            let refs = args.iter().map(String::as_str).collect::<Vec<_>>();
                            let _ = daemon::device_command(&cli::path()?, &refs)?;
                        }
                        return Ok(());
                    }
                } else {
                    actions.remove(position - 1);
                }
            }
            4 => {
                let mut modes = vec![
                    vec!["keep".to_owned()],
                    vec!["inherit".to_owned()],
                    vec!["native".to_owned()],
                    vec!["none".to_owned()],
                ];
                let mut options = vec![
                    "Keep current policy".into(),
                    "Inherit profile policy".into(),
                    "Native Repeat".into(),
                    "No Repeat".into(),
                ];
                if repeat_eligible(&binding.control) {
                    options.extend([
                        "Cycle Repeat · default 300 / 100 ms".into(),
                        "Cycle Repeat · custom timing".into(),
                    ]);
                    modes.extend([vec!["cycle".into(), "300".into(), "100".into()], Vec::new()]);
                }
                if let Some(mode) = menu(
                    "Cycle repeat mode",
                    if repeat_eligible(&binding.control) {
                        "Cycle Repeat advances one action per repeat deadline"
                    } else {
                        "This discrete control supports Native Repeat and No Repeat only"
                    },
                    &options,
                )? {
                    repeat_mode = if mode < modes.len() && !modes[mode].is_empty() {
                        modes[mode].clone()
                    } else {
                        let Some(values) = line("Initial delay and interval in ms: ")? else {
                            continue;
                        };
                        let fields = values.split_whitespace().collect::<Vec<_>>();
                        if fields.len() != 2
                            || fields.iter().any(|value| value.parse::<u32>().is_err())
                        {
                            show(
                                "Invalid cycle timing",
                                "Enter two unsigned millisecond values: delay interval.",
                            );
                            continue;
                        }
                        vec!["cycle".into(), fields[0].into(), fields[1].into()]
                    };
                }
            }
            5 => {
                if let Err(error) = afsun::config::validate_cycle(&actions) {
                    show("Cycle not saved", error.to_string());
                    continue;
                }
                let mut args = match scope {
                    "profile" => vec![
                        "profile-cycle-config".to_owned(),
                        device.id.clone(),
                        profile.into(),
                        binding.control.clone(),
                    ],
                    "shared" => {
                        let cfg = Config::load(&cli::path()?)?;
                        let definition = cfg
                            .profiles
                            .iter()
                            .find(|candidate| candidate.name == profile)
                            .ok_or("profile is unavailable")?;
                        let group = cfg
                            .devices
                            .as_ref()
                            .and_then(|devices| devices.iter().find(|saved| saved.id == device.id))
                            .and_then(|saved| {
                                saved
                                    .profile_overrides
                                    .get(profile)
                                    .and_then(|override_| override_.group.as_ref())
                                    .or(saved.group.as_ref())
                            })
                            .cloned()
                            .unwrap_or_else(|| definition.group.clone());
                        vec![
                            "shared-cycle-config".into(),
                            profile.into(),
                            group,
                            binding.control.clone(),
                        ]
                    }
                    _ => vec![
                        "cycle-config".to_owned(),
                        device.id.clone(),
                        binding.control.clone(),
                    ],
                };
                args.extend(repeat_mode.clone());
                args.push("replace".into());
                args.extend(actions.iter().cloned());
                let scope_text = match scope {
                    "profile" => format!("This device / {profile}"),
                    "shared" => {
                        format!("Shared profile {profile} (devices inheriting this profile/group)")
                    }
                    _ => "This device / all profiles".into(),
                };
                let affected_text = if scope == "shared" {
                    let cfg = Config::load(&cli::path()?)?;
                    let group = args.get(2).map(String::as_str).unwrap_or("");
                    let affected = shared_affected_devices(&cfg, profile, group);
                    format!(
                        "\nAffected assigned devices: {}",
                        if affected.is_empty() {
                            "none currently enrolled".into()
                        } else {
                            affected.join(", ")
                        }
                    )
                } else {
                    String::new()
                };
                let preview = format!(
                    "Device: {}\nViewed profile: {profile}\nActive profile: {}\nControl: {}\nActions:\n{}\nCycle repeat: {}\nScope: {scope_text}{affected_text}",
                    device.name,
                    active_profile.unwrap_or("unavailable"),
                    binding.control,
                    actions
                        .iter()
                        .enumerate()
                        .map(|(index, action)| format!("{}. {action}", index + 1))
                        .collect::<Vec<_>>()
                        .join("\n"),
                    cycle_repeat_label(&repeat_mode, binding)
                );
                show("Review and save cycle", preview);
                if confirm(
                    "Apply this cycle configuration? Existing state remains unchanged if cancelled.",
                )? {
                    let refs = args.iter().map(String::as_str).collect::<Vec<_>>();
                    match daemon::device_command(&cli::path()?, &refs) {
                        Ok(_) => show(
                            "Cycle saved",
                            "The validated cycle was persisted and applied to the selected device.",
                        ),
                        Err(error) => show("Cycle update failed", error.to_string()),
                    }
                    return Ok(());
                }
            }
            6 | 7 => {
                let operation = if choice == 6 { "disable" } else { "inherit" };
                let mut prompt = format!(
                    "{operation} cycle for {} on {}?",
                    binding.control, device.name
                );
                if scope == "shared" {
                    let cfg = Config::load(&cli::path()?)?;
                    let group = cfg
                        .devices
                        .iter()
                        .flatten()
                        .find(|saved| saved.id == device.id)
                        .and_then(|saved| {
                            saved
                                .profile_overrides
                                .get(profile)
                                .and_then(|override_| override_.group.as_deref())
                                .or(saved.group.as_deref())
                        })
                        .or_else(|| {
                            cfg.profiles
                                .iter()
                                .find(|candidate| candidate.name == profile)
                                .map(|definition| definition.group.as_str())
                        })
                        .ok_or("profile group is unavailable")?;
                    let affected = shared_affected_devices(&cfg, profile, group);
                    prompt.push_str(&format!(
                        "\nAffected assigned devices: {}",
                        if affected.is_empty() {
                            "none currently enrolled".into()
                        } else {
                            affected.join(", ")
                        }
                    ));
                }
                if confirm(&prompt)? {
                    let args = match scope {
                        "profile" => vec![
                            "profile-cycle".to_owned(),
                            device.id.clone(),
                            profile.into(),
                            binding.control.clone(),
                            operation.into(),
                        ],
                        "shared" => {
                            let cfg = Config::load(&cli::path()?)?;
                            let definition = cfg
                                .profiles
                                .iter()
                                .find(|candidate| candidate.name == profile)
                                .ok_or("profile is unavailable")?;
                            let group = cfg
                                .devices
                                .as_ref()
                                .and_then(|devices| {
                                    devices.iter().find(|saved| saved.id == device.id)
                                })
                                .and_then(|saved| {
                                    saved
                                        .profile_overrides
                                        .get(profile)
                                        .and_then(|override_| override_.group.as_ref())
                                        .or(saved.group.as_ref())
                                })
                                .cloned()
                                .unwrap_or_else(|| definition.group.clone());
                            vec![
                                "cycle".into(),
                                profile.into(),
                                group,
                                binding.control.clone(),
                                "clear".into(),
                            ]
                        }
                        _ => vec![
                            "cycle".into(),
                            device.id.clone(),
                            binding.control.clone(),
                            operation.into(),
                        ],
                    };
                    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
                    match daemon::device_command(&cli::path()?, &args) {
                        Ok(_) => show("Cycle updated", "The selected device cycle was updated."),
                        Err(error) => show("Cycle update failed", error.to_string()),
                    }
                    return Ok(());
                }
            }
            _ => return Ok(()),
        }
    }
}

fn cycle_repeat_label(mode: &[String], binding: &BindingRow) -> String {
    if mode.len() == 1 && mode[0] == "keep" {
        format!(
            "current {:?} · {}",
            binding.cycle_repeat.mode, binding.cycle_repeat_source
        )
    } else if mode.len() == 1 && mode[0] == "inherit" {
        "inherit profile policy".into()
    } else if mode.len() == 1 && mode[0] == "native" {
        "Native Repeat".into()
    } else if mode.len() == 1 && mode[0] == "none" {
        "No Repeat".into()
    } else {
        format!("Cycle Repeat · {} / {} ms", mode[1], mode[2])
    }
}

fn choose_profile(id: &str) -> Result<String> {
    let path = cli::path()?;
    let cfg = if path.exists() {
        Config::load(&path)?
    } else {
        Config::initial()?
    };
    let names = cfg
        .profiles
        .iter()
        .map(|profile| profile.name.clone())
        .collect::<Vec<_>>();
    let mut labels = names.clone();
    labels.push("Cancel".into());
    let Some(index) = menu(
        "Assign profile",
        "This changes the selected device only",
        &labels,
    )?
    else {
        return Ok("Cancelled".into());
    };
    if index >= names.len() {
        return Ok("Cancelled".into());
    }
    daemon::device_command(&path, &["profile", id, &names[index]])
}

fn choose_named(kind: &str, id: &str) -> Result<String> {
    let path = cli::path()?;
    let cfg = if path.exists() {
        Config::load(&path)?
    } else {
        Config::initial()?
    };
    let saved = cfg
        .devices
        .iter()
        .flatten()
        .find(|device| device.id == id)
        .ok_or("device is not saved")?;
    let effective = saved.configuration(&cfg);
    let profile = effective
        .profiles
        .iter()
        .find(|profile| profile.name == effective.active_profile)
        .ok_or("device profile is unavailable")?;
    let options = if kind == "group" {
        profile
            .groups
            .iter()
            .map(|group| group.name.clone())
            .collect::<Vec<_>>()
    } else {
        profile
            .modes
            .iter()
            .map(|mode| mode.name.clone())
            .collect::<Vec<_>>()
    };
    let mut labels = options.clone();
    labels.push("Inherit from profile".into());
    labels.push("Cancel".into());
    let Some(index) = menu(
        &format!("Select {kind}"),
        "Applied only to the selected device",
        &labels,
    )?
    else {
        return Ok("Cancelled".into());
    };
    if index == options.len() {
        return daemon::device_command(&path, &[kind, id, "inherit"]);
    }
    if index > options.len() {
        return Ok("Cancelled".into());
    }
    daemon::device_command(&path, &[kind, id, &options[index]])
}

fn profiles_groups() -> Result<()> {
    loop {
        let choices = vec![
            "Profiles: list/create/rename/remove".into(),
            "Groups: list/create/rename/remove".into(),
            "Dial modes: list/create/rename/remove".into(),
            "Back".into(),
        ];
        let Some(index) = menu(
            "Profiles & Groups",
            "Shared profile edits can affect every device inheriting that profile",
            &choices,
        )?
        else {
            return Ok(());
        };
        if index == 3 {
            return Ok(());
        }
        let kind = ["profile", "group", "dial"][index];
        let ops = vec![
            "List".into(),
            "Create".into(),
            "Rename".into(),
            "Remove".into(),
            "Back".into(),
        ];
        let Some(op_index) = menu(
            kind,
            "Shared definitions are separate from device profile/group selection",
            &ops,
        )?
        else {
            continue;
        };
        if op_index == 4 {
            continue;
        }
        let command = match op_index {
            0 => format!("{kind} list"),
            1 => {
                let Some(name) = line(&format!("New {kind} name: "))? else {
                    continue;
                };
                format!("{kind} create {}", name.trim())
            }
            2 => {
                let Some(old) = line(&format!("Existing {kind} name: "))? else {
                    continue;
                };
                let Some(new) = line("New name: ")? else {
                    continue;
                };
                let affected = shared_consumers(kind, old.trim());
                if !confirm(&format!(
                    "Rename shared {kind} {} to {}? Affected device selections: {}.",
                    old.trim(),
                    new.trim(),
                    if affected.is_empty() {
                        "none saved".into()
                    } else {
                        affected.join(", ")
                    }
                ))? {
                    continue;
                }
                format!("{kind} rename {} {}", old.trim(), new.trim())
            }
            _ => {
                let Some(name) = line(&format!("{kind} to remove: "))? else {
                    continue;
                };
                let affected = shared_consumers(kind, name.trim());
                if !confirm(&format!(
                    "Remove shared {kind} {}? Affected device selections: {}.",
                    name.trim(),
                    if affected.is_empty() {
                        "none saved".into()
                    } else {
                        affected.join(", ")
                    }
                ))? {
                    continue;
                }
                format!("{kind} delete {}", name.trim())
            }
        };
        match daemon::client(&command) {
            Ok(text) => show("Profiles & Groups", text),
            Err(error) => show("Operation failed", error.to_string()),
        }
    }
}

fn shared_consumers(kind: &str, name: &str) -> Vec<String> {
    let Ok(path) = cli::path() else {
        return Vec::new();
    };
    let Ok(cfg) = Config::load(&path) else {
        return Vec::new();
    };
    let active_profile = cfg.active_profile.as_str();
    cfg.devices
        .iter()
        .flatten()
        .filter(|device| match kind {
            "profile" => device.profile == name,
            "group" => {
                device.profile == active_profile
                    && device.group.as_deref().is_none_or(|value| value == name)
            }
            "dial" => {
                device.profile == active_profile
                    && device.dial.as_deref().is_none_or(|value| value == name)
            }
            _ => false,
        })
        .map(|device| device.name.clone())
        .collect()
}

fn bindings() -> Result<()> {
    let rows = device_rows()?;
    let active = rows
        .iter()
        .filter(|row| row.saved && row.state == "active")
        .collect::<Vec<_>>();
    if active.is_empty() {
        show(
            "Bindings",
            "No connected saved device is available. Start the daemon and explicitly enable a verified device first.",
        );
        return Ok(());
    }
    let labels = active
        .iter()
        .map(|row| {
            format!(
                "{} · {} · {} · {}",
                row.name, row.kind, row.transport, row.state
            )
        })
        .collect::<Vec<_>>();
    let Some(index) = menu(
        "Bindings",
        "Choose a device to browse/edit its effective bindings",
        &labels,
    )?
    else {
        return Ok(());
    };
    let row = active[index];
    let detail = daemon::device_command(&cli::path()?, &["inspect", &row.id])?;
    show(&format!("{} · current configuration", row.name), detail);
    if confirm("Launch the existing binding wizard for this device?")? {
        wizard::run_for_device(Some(&row.id))?;
    }
    Ok(())
}

fn permissions_screen() -> Result<()> {
    loop {
        let options = vec![
            "First-time setup".into(),
            "Permission status".into(),
            "Add permissions".into(),
            "Repair managed rules".into(),
            "Remove selected device permissions".into(),
            "Remove all Afsun-managed permissions".into(),
            "Back".into(),
        ];
        let Some(index) = menu(
            "Permissions",
            "Permission changes require explicit confirmation; administrator rules are preserved",
            &options,
        )?
        else {
            return Ok(());
        };
        let args = match index {
            0 => {
                permissions::setup(&cli::path()?)?;
                pause();
                continue;
            }
            1 => {
                let result = permissions::command(&["status".into()]);
                pause();
                if let Err(error) = result {
                    show("Permission status failed", error.to_string());
                }
                continue;
            }
            2 => vec!["add".to_owned()],
            3 => vec!["repair".to_owned()],
            4 => {
                let rows = device_rows()?
                    .into_iter()
                    .filter(|row| row.saved)
                    .collect::<Vec<_>>();
                if rows.is_empty() {
                    show("Permissions", "No known devices to select.");
                    continue;
                }
                let labels = rows
                    .iter()
                    .map(|row| {
                        format!(
                            "{} · {} · {} · {}",
                            row.name, row.kind, row.transport, row.state
                        )
                    })
                    .collect::<Vec<_>>();
                let Some(selected) = menu(
                    "Remove device access",
                    "Rule removal and effective revocation are distinct; reconnect may be needed",
                    &labels,
                )?
                else {
                    continue;
                };
                if !confirm(&format!(
                    "Remove Afsun permission rules for {}?",
                    rows[selected].name
                ))? {
                    continue;
                }
                vec!["remove".into(), rows[selected].id.clone()]
            }
            5 => {
                if !confirm(
                    "Remove all Afsun-managed permission rules? Administrator rules remain untouched.",
                )? {
                    continue;
                }
                vec!["remove".into(), "--all".into()]
            }
            _ => return Ok(()),
        };
        if matches!(args.first().map(String::as_str), Some("repair" | "remove"))
            && !confirm(
                "Apply this permission operation? Review the privileged change before continuing.",
            )?
        {
            continue;
        }
        match permissions::command(&args) {
            Ok(()) => {}
            Err(error) => show("Permission operation failed", error.to_string()),
        }
        pause();
    }
}

fn service() -> Result<()> {
    loop {
        let options = vec![
            "Status".into(),
            "Start daemon".into(),
            "Start simulated daemon".into(),
            "Stop daemon".into(),
            "Restart daemon".into(),
            "Back".into(),
        ];
        let Some(index) = menu(
            "Service Management",
            "Afsun runs independently of systemd",
            &options,
        )?
        else {
            return Ok(());
        };
        let result = match index {
            0 => daemon::status_readonly(),
            1 => {
                if confirm(
                    "Start live device management? Only explicitly enabled devices will open.",
                )? {
                    daemon::start(None).map(|_| "Afsun daemon started".into())
                } else {
                    continue;
                }
            }
            2 => {
                if confirm("Start the simulated daemon? No physical input devices are grabbed.")? {
                    daemon::start(Some("--simulate")).map(|_| "Simulated daemon started".into())
                } else {
                    continue;
                }
            }
            3 => {
                if confirm("Stop the daemon and release its managed sessions?")? {
                    daemon::stop()
                } else {
                    continue;
                }
            }
            4 => {
                if confirm("Stop, then start live device management?")? {
                    let _ = daemon::stop();
                    daemon::start(None).map(|_| "Afsun daemon restarted".into())
                } else {
                    continue;
                }
            }
            _ => return Ok(()),
        };
        match result {
            Ok(text) => show("Service", text),
            Err(error) => show("Service unavailable", error.to_string()),
        }
    }
}

fn command_config() -> Result<Config> {
    let path = cli::path()?;
    match daemon::lifecycle()? {
        daemon::Lifecycle::Running => Config::parse(&daemon::client("show")?),
        daemon::Lifecycle::Stopped => {
            if path.exists() {
                Config::load(&path)
            } else {
                Config::initial()
            }
        }
        daemon::Lifecycle::Starting | daemon::Lifecycle::ShuttingDown => Err(
            "cannot inspect command references while the daemon is starting or shutting down".into(),
        ),
        daemon::Lifecycle::Unresponsive { pid } => Err(format!(
            "cannot inspect command references: daemon process {pid} holds the lifecycle lock but does not answer IPC"
        ).into()),
    }
}

fn command_reference_text(name: &str) -> Result<String> {
    let references = crate::activity::references(&command_config()?, name);
    if references.is_empty() {
        return Ok("No saved binding references this command.".into());
    }
    Ok(references
        .into_iter()
        .map(|reference| {
            format!(
                "{} · profile {} · group {} · {} · {}",
                reference.device,
                reference.profile,
                reference.group,
                reference.control,
                reference.scope
            )
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

fn command_execution_status() -> String {
    match daemon::client("command status") {
        Ok(fields) => {
            let mut parts = fields.trim().split('\t');
            let enabled = parts.next().unwrap_or("unknown");
            let running = parts.next().unwrap_or("?");
            let simulated = parts.next() == Some("simulation");
            format!(
                "Command execution: {} for this session\nRunning commands: {running}{}",
                if enabled == "enabled" {
                    "enabled"
                } else {
                    "disabled"
                },
                if simulated {
                    " · daemon is in simulation mode"
                } else {
                    ""
                }
            )
        }
        Err(_) => "Command execution: unavailable (daemon is stopped or IPC is unavailable)".into(),
    }
}

fn command_manager() -> Result<()> {
    loop {
        let definitions = match crate::activity::list() {
            Ok(definitions) => definitions,
            Err(error) => {
                show("Command store unavailable", error.to_string());
                return Ok(());
            }
        };
        let cfg = command_config()?;
        let mut items = definitions
            .iter()
            .map(|definition| {
                let refs = crate::activity::references(&cfg, &definition.name).len();
                format!(
                    "{} · {:?} · {} reference{}",
                    definition.name,
                    definition.kind,
                    refs,
                    if refs == 1 { "" } else { "s" }
                )
            })
            .collect::<Vec<_>>();
        items.push("Create command or script".into());
        items.push("Command authorization…".into());
        items.push("Back".into());
        let Some(selection) = menu("Commands & Scripts", command_execution_status(), &items)?
        else {
            return Ok(());
        };
        if selection == items.len() - 1 {
            return Ok(());
        }
        if selection == items.len() - 2 {
            command_authorization()?;
            continue;
        }
        if selection == definitions.len() {
            let kinds = vec![
                "Shell command".into(),
                "Bash script".into(),
                "Python script (python3 required to run)".into(),
                "Executable/program with arguments".into(),
                "Cancel".into(),
            ];
            let Some(kind_choice) = menu(
                "Commands & Scripts / Create",
                "The editor opens in the current terminal. Saving stores a private definition; it does not execute it.",
                &kinds,
            )?
            else {
                continue;
            };
            if kind_choice == kinds.len() - 1 {
                continue;
            }
            let Some(name) = line("Command name (letters, digits, _ or -): ")? else {
                continue;
            };
            let kind = match kind_choice {
                0 => crate::activity::CommandKind::Shell,
                1 => crate::activity::CommandKind::Bash,
                2 => crate::activity::CommandKind::Python,
                _ => crate::activity::CommandKind::Program,
            };
            match crate::activity::edit(name.trim(), kind, None) {
                Ok(()) => show("Command saved", "Saved privately. Nothing was executed."),
                Err(error) => show("Command not saved", error.to_string()),
            }
            continue;
        }
        let definition = &definitions[selection];
        let options = vec![
            "View contents".into(),
            "Edit contents".into(),
            "Rename".into(),
            "Duplicate".into(),
            "Test command (explicit execution)".into(),
            "Show binding references".into(),
            "Delete".into(),
            "Back".into(),
        ];
        let Some(operation) = menu(
            &format!("Commands & Scripts / {}", definition.name),
            format!(
                "Type: {:?}\n{}",
                definition.kind,
                command_execution_status()
            ),
            &options,
        )?
        else {
            continue;
        };
        match operation {
            0 => show(&format!("Command / {}", definition.name), &definition.body),
            1 => match crate::activity::edit(
                &definition.name,
                definition.kind,
                Some(&definition.body),
            ) {
                Ok(()) => show(
                    "Command updated",
                    "Saved privately. The edit did not execute.",
                ),
                Err(error) => show("Command unchanged", error.to_string()),
            },
            2 => {
                let uses = crate::activity::references(&cfg, &definition.name);
                if !uses.is_empty() {
                    show(
                        "Rename blocked",
                        format!(
                            "This command is referenced by:\n{}\nRemove or update the bindings before renaming.",
                            command_reference_text(&definition.name)?
                        ),
                    );
                } else if let Some(new_name) = line("New command name: ")?
                    && confirm(&format!(
                        "Rename {} to {}?",
                        definition.name,
                        new_name.trim()
                    ))?
                {
                    match crate::activity::rename(&definition.name, new_name.trim()) {
                        Ok(()) => show("Command renamed", "No binding references needed updating."),
                        Err(error) => show("Rename failed", error.to_string()),
                    }
                }
            }
            3 => {
                if let Some(new_name) = line("New command name for the copy: ")? {
                    match crate::activity::duplicate(&definition.name, new_name.trim()) {
                        Ok(()) => show(
                            "Command duplicated",
                            "The copy is saved but not bound or executed.",
                        ),
                        Err(error) => show("Duplicate failed", error.to_string()),
                    }
                }
            }
            4 => {
                let state = command_execution_status();
                if state.contains("disabled for this session") {
                    show(
                        "Command testing unavailable",
                        "Restart Afsun with command execution enabled before testing a command. Testing requires explicit confirmation.",
                    );
                } else if confirm(&format!(
                    "Run {} once as your current user? Saved commands can access files and services available to your account.",
                    definition.name
                ))? {
                    match crate::activity::Commands::run_once(&definition.name) {
                        Ok(()) => show(
                            "Command completed",
                            "The process completed successfully. Its standard output and error are not displayed by the saved-command runner.",
                        ),
                        Err(error) => show("Command failed", error.to_string()),
                    }
                }
            }
            5 => show(
                &format!("References / {}", definition.name),
                command_reference_text(&definition.name)?,
            ),
            6 => {
                let uses = crate::activity::references(&cfg, &definition.name);
                if !uses.is_empty() {
                    show(
                        "Delete blocked",
                        format!(
                            "This command is referenced by:\n{}\nRemove or change the bindings first.",
                            command_reference_text(&definition.name)?
                        ),
                    );
                } else if confirm(&format!(
                    "Permanently delete {}? This cannot be undone.",
                    definition.name
                ))? {
                    match crate::activity::delete(&definition.name) {
                        Ok(()) => show("Command deleted", "The private command file was removed."),
                        Err(error) => show("Delete failed", error.to_string()),
                    }
                }
            }
            _ => {}
        }
    }
}

fn command_authorization() -> Result<()> {
    let active_status = daemon::client("command status").ok();
    if active_status
        .as_deref()
        .is_some_and(|fields| fields.trim_start().starts_with("enabled\t"))
    {
        show(
            "Command execution enabled",
            "Named commands are authorized for this daemon session.",
        );
        return Ok(());
    }
    let simulation_notice = if active_status
        .as_deref()
        .is_some_and(|fields| fields.trim_end().ends_with("simulation"))
    {
        " The current daemon is simulated; continuing switches to live management and may open enabled devices."
    } else {
        ""
    };
    if !confirm(&format!(
        "Restart Afsun with named command execution enabled? This authorizes every saved named command for the entire daemon session. Commands still run as your unprivileged user; none are run now.{simulation_notice}"
    ))? {
        return Ok(());
    }
    let lifecycle = daemon::lifecycle()?;
    if matches!(lifecycle, daemon::Lifecycle::Running) {
        daemon::stop()?;
    }
    match daemon::start(Some("--allow-bash")) {
        Ok(()) => show(
            "Command execution enabled",
            "Afsun restarted with named commands authorized for this session.",
        ),
        Err(error) => show(
            "Could not restart Afsun",
            format!(
                "{error}\nSaved commands were not executed. Start Afsun normally to keep command execution disabled."
            ),
        ),
    }
    Ok(())
}

fn commands_screen() -> Result<()> {
    loop {
        let items = vec![
            "Manage saved commands and scripts".into(),
            "Command execution status".into(),
            "Restart daemon with command execution enabled".into(),
            "Back".into(),
        ];
        let Some(index) = menu("Commands & Scripts", command_execution_status(), &items)? else {
            return Ok(());
        };
        match index {
            0 => command_manager()?,
            1 => show("Command execution", command_execution_status()),
            2 => command_authorization()?,
            _ => return Ok(()),
        }
    }
}

fn diagnostics() -> Result<()> {
    loop {
        let options = vec![
            "Read-only system doctor".into(),
            "Permission status".into(),
            "Recent application log".into(),
            "Back".into(),
        ];
        let Some(index) = menu(
            "Diagnostics",
            "Diagnostics do not open or change input hardware",
            &options,
        )?
        else {
            return Ok(());
        };
        match index {
            0 => {
                match cli::doctor() {
                    Ok(()) => {}
                    Err(error) => show("Doctor", error.to_string()),
                }
                pause();
            }
            1 => {
                let _ = permissions::command(&["status".into()]);
                pause();
            }
            2 => match crate::activity::show(33) {
                Ok(text) => show(
                    "Recent activity",
                    if text.is_empty() {
                        "No recorded activity"
                    } else {
                        &text
                    },
                ),
                Err(error) => show("Log unavailable", error.to_string()),
            },
            _ => return Ok(()),
        }
    }
}

fn settings() -> Result<()> {
    loop {
        let options = vec![
            "Show configuration".into(),
            "Change activity log limit".into(),
            "Notifications".into(),
            "Back".into(),
        ];
        let Some(index) = menu(
            "Settings",
            "Settings use the existing validated configuration operations",
            &options,
        )?
        else {
            return Ok(());
        };
        match index {
            0 => match daemon::client("show") {
                Ok(text) => show("Configuration", text),
                Err(error) => show("Configuration unavailable", error.to_string()),
            },
            1 => {
                let Some(value) = line("Activity log limit (0 disables recording): ")? else {
                    continue;
                };
                if value.parse::<usize>().is_err() {
                    show("Invalid value", "Enter a non-negative integer.");
                    continue;
                }
                match daemon::client(&format!("log-limit {}", value.trim())) {
                    Ok(text) => show("Settings", text),
                    Err(error) => show("Settings unavailable", error.to_string()),
                }
            }
            2 => notifications_settings()?,
            _ => return Ok(()),
        }
    }
}

fn notifications_settings() -> Result<()> {
    loop {
        let path = cli::path()?;
        let cfg = if path.exists() {
            Config::load(&path)?
        } else {
            Config::initial()?
        };
        let n = &cfg.notifications;
        let choices = vec![
            format!(
                "Notifications · {}",
                if n.enabled { "Enabled" } else { "Disabled" }
            ),
            format!(
                "Profile changes · {}",
                if n.profile_changes { "On" } else { "Off" }
            ),
            format!(
                "Group changes · {}",
                if n.group_changes { "On" } else { "Off" }
            ),
            format!(
                "Dial mode changes · {}",
                if n.dial_mode_changes { "On" } else { "Off" }
            ),
            format!(
                "Device connection · {}",
                if n.connection_changes { "On" } else { "Off" }
            ),
            format!(
                "Command failures · {}",
                if n.command_failures { "On" } else { "Off" }
            ),
            format!(
                "Macro events · {}",
                if n.macro_events { "On" } else { "Off" }
            ),
            format!(
                "Command success · {}",
                if n.command_successes { "On" } else { "Off" }
            ),
            format!("Duration · {} ms", n.duration_ms),
            format!(
                "System service · {}",
                crate::notifications::settings_status(n)
                    .lines()
                    .nth(1)
                    .unwrap_or("Unavailable")
            ),
            "Send test notification".into(),
            "Back".into(),
        ];
        let Some(index) = menu(
            "Settings / Notifications",
            "Optional visual feedback uses the current user's freedesktop notification service.",
            &choices,
        )?
        else {
            return Ok(());
        };
        let key = match index {
            0 => Some("enabled"),
            1 => Some("profile"),
            2 => Some("group"),
            3 => Some("dial"),
            4 => Some("connection"),
            5 => Some("command-failures"),
            6 => Some("macro-events"),
            7 => Some("command-successes"),
            _ => None,
        };
        if let Some(key) = key {
            let current = match key {
                "enabled" => n.enabled,
                "profile" => n.profile_changes,
                "group" => n.group_changes,
                "dial" => n.dial_mode_changes,
                "connection" => n.connection_changes,
                "command-failures" => n.command_failures,
                "macro-events" => n.macro_events,
                _ => n.command_successes,
            };
            match cli::notification_config_change(key, Some(!current), None) {
                Ok(message) => show("Notifications", message),
                Err(error) => show("Settings unavailable", error.to_string()),
            }
        } else if index == 8 {
            if let Some(value) = line("Notification duration in milliseconds (250–10000): ")? {
                match value.trim().parse::<u32>() {
                    Ok(ms) => match cli::notification_config_change("duration", None, Some(ms)) {
                        Ok(message) => show("Notifications", message),
                        Err(error) => show("Invalid duration", error.to_string()),
                    },
                    Err(_) => show(
                        "Invalid duration",
                        "Enter a whole number from 250 to 10000.",
                    ),
                }
            }
        } else if index == 10 {
            match daemon::lifecycle()? {
                daemon::Lifecycle::Running => match daemon::client("notifications test") {
                    Ok(message) => show("Test notification", message),
                    Err(error) => show("Test unavailable", error.to_string()),
                },
                daemon::Lifecycle::Stopped => {
                    crate::notifications::Notifier::new(cfg.notifications.clone()).test();
                    show(
                        "Test notification",
                        "Test notification queued for the current user's system service.",
                    );
                }
                _ => show(
                    "Test unavailable",
                    "Daemon lifecycle is changing; try again shortly.",
                ),
            }
        } else if index == 11 {
            return Ok(());
        }
    }
}

fn dashboard_label(
    base: &str,
    status: &str,
    paused: usize,
    _connected: usize,
    warning: Option<String>,
) -> String {
    let mut label = format!("{base}\n{status}");
    if paused > 0 {
        label.push_str(&format!(" · {paused} paused"));
    }
    if let Some(warning) = warning {
        label.push_str(&format!(" · permission issue: {warning}"));
    }
    label
}

pub fn run() -> Result<()> {
    if unsafe { libc::geteuid() } == 0 {
        return Err("run `afsun tui` as your regular user; only individual permission operations may request administrator access".into());
    }
    daemon::signals();
    loop {
        let (status, _, paused, connected, running) = status_summary();
        let config_path = cli::path()?;
        let cfg = if config_path.exists() {
            Config::load(&config_path).ok()
        } else {
            Some(Config::initial()?)
        };
        let warning = cfg.as_ref().and_then(permissions::dashboard_access_warning);
        let header = dashboard_label("AFSUN", &status, paused, connected, warning);
        let items = DASHBOARD
            .iter()
            .map(|item| (*item).to_owned())
            .collect::<Vec<_>>();
        let Some(index) = menu(
            &header,
            if running {
                "Connected to the real daemon state"
            } else {
                "Daemon unavailable · browsing, permissions and diagnostics remain available"
            },
            &items,
        )?
        else {
            return Ok(());
        };
        match index {
            0 => device_browser()?,
            1 => profiles_groups()?,
            2 => bindings()?,
            3 => permissions_screen()?,
            4 => service()?,
            5 => commands_screen()?,
            6 => diagnostics()?,
            7 => settings()?,
            _ => return Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binding_browser_removal_and_disable_keep_original_scope() {
        let cases = [
            (
                "Device: firefox",
                "profile",
                vec!["profile-unbind", "device", "Terminal", "K1"],
                vec!["profile-disable-binding", "device", "Terminal", "K1"],
                vec!["profile-cycle", "device", "Terminal", "K1", "inherit"],
                vec!["profile-cycle", "device", "Terminal", "K1", "disable"],
            ),
            (
                "Device: all profiles",
                "device",
                vec!["unbind", "device", "K1"],
                vec!["disable-binding", "device", "K1"],
                vec!["cycle", "device", "K1", "inherit"],
                vec!["cycle", "device", "K1", "disable"],
            ),
            (
                "Shared: firefox",
                "shared",
                vec!["shared-unbind", "Terminal", "drawing", "K1"],
                vec!["shared-disable-binding", "Terminal", "drawing", "K1"],
                vec!["cycle", "Terminal", "drawing", "K1", "clear"],
                vec!["shared-disable-binding", "Terminal", "drawing", "K1"],
            ),
        ];
        for (source, scope, unbind, disable, clear_cycle, disable_cycle) in cases {
            let profile = if scope == "device" {
                "Terminal"
            } else {
                "firefox"
            };
            assert_eq!(binding_source_label(scope, profile, None), source);
            assert_eq!(
                binding_scope_command(scope, "device", "Terminal", "drawing", "K1", false, false),
                unbind
            );
            assert_eq!(
                binding_scope_command(scope, "device", "Terminal", "drawing", "K1", false, true),
                disable
            );
            assert_eq!(
                binding_scope_command(scope, "device", "Terminal", "drawing", "K1", true, false),
                clear_cycle
            );
            assert_eq!(
                binding_scope_command(scope, "device", "Terminal", "drawing", "K1", true, true),
                disable_cycle
            );
        }
    }

    fn saved(id: &str, name: &str, driver: &str, enabled: bool) -> afsun::devices::SavedDevice {
        afsun::devices::SavedDevice {
            id: id.into(),
            identity_policy: afsun::devices::IdentityPolicy::Serial,
            driver: driver.into(),
            remote_mode: Default::default(),
            name: name.into(),
            enabled,
            profile: "personal".into(),
            profile_order: Vec::new(),
            profile_overrides: Default::default(),
            group: None,
            dial: None,
            bindings: Default::default(),
            repeat: Default::default(),
            cycles: Default::default(),
            macros: Default::default(),
            cycle_repeat: Default::default(),
            disabled_cycles: Default::default(),
            reversal_ms: None,
        }
    }

    fn record(id: &str, name: &str, driver: &str, permission_available: bool) -> InventoryRecord {
        InventoryRecord {
            id: id.into(),
            name: name.into(),
            kind: match driver {
                afsun::hardware::mouse::Mouse::ID => "Mouse",
                afsun::hardware::RemoteDriver::ID | afsun::hardware::RemoteDriver::BLUETOOTH_ID => {
                    "Shortcut remote"
                }
                _ => "Keyboard",
            }
            .into(),
            transport: match driver {
                afsun::hardware::RemoteDriver::BLUETOOTH_ID => "Bluetooth",
                _ => "USB",
            }
            .into(),
            driver: Some(driver.into()),
            capabilities: "verified controls".into(),
            permission_available,
            ambiguous: false,
        }
    }

    fn runtime(id: &str, state: &str) -> daemon::ManagedDeviceState {
        daemon::ManagedDeviceState {
            id: id.into(),
            name: "Device".into(),
            transport: "USB".into(),
            state: state.into(),
            profile: "personal".into(),
            capabilities: "controls".into(),
        }
    }

    #[test]
    fn dashboard_summary_keeps_runtime_and_permission_state_visible() {
        assert_eq!(
            dashboard_label(
                "AFSUN",
                "Service running · 5 active · 5 connected devices",
                1,
                5,
                Some("uinput unavailable".into())
            ),
            "AFSUN\nService running · 5 active · 5 connected devices · 1 paused · permission issue: uinput unavailable"
        );
        assert_eq!(
            dashboard_label("AFSUN", "Service stopped", 0, 0, None),
            "AFSUN\nService stopped"
        );
    }

    #[test]
    fn dashboard_menu_is_complete_and_has_exit() {
        assert_eq!(DASHBOARD.last(), Some(&"Exit"));
        for required in [
            "Devices",
            "Profiles & Groups",
            "Bindings",
            "Permissions",
            "Service Management",
            "Commands & Scripts",
            "Diagnostics",
            "Settings",
        ] {
            assert!(DASHBOARD.contains(&required));
        }
    }

    #[test]
    fn named_command_binding_has_human_readable_command_label() {
        assert_eq!(
            command_display("bash:open-firefox").as_deref(),
            Some("Run: open-firefox")
        );
        assert_eq!(command_display("Ctrl+L"), None);
    }

    #[test]
    fn menu_navigation_selects_and_cancels_without_closing_on_other_keys() {
        use wizard::TerminalKey as Key;
        assert_eq!(navigate(1, Key::Up, 3), (0, MenuAction::Continue));
        assert_eq!(navigate(0, Key::Down, 3), (1, MenuAction::Continue));
        assert_eq!(navigate(1, Key::Tab, 3), (2, MenuAction::Continue));
        assert_eq!(navigate(2, Key::Down, 3), (2, MenuAction::Continue));
        assert_eq!(navigate(2, Key::Enter, 3), (2, MenuAction::Select(2)));
        assert_eq!(navigate(1, Key::Escape, 3).1, MenuAction::Cancel);
        assert_eq!(navigate(1, Key::CtrlC, 3).1, MenuAction::Cancel);
        assert_eq!(navigate(1, Key::Char('x'), 3).1, MenuAction::Continue);
    }

    #[test]
    fn selected_row_stays_visible_when_inventory_exceeds_terminal_height() {
        let top = visible_window(0, 100, 8);
        assert_eq!(top, 0..8);
        let middle = visible_window(50, 100, 8);
        assert!(middle.contains(&50));
        assert_eq!(middle.len(), 8);
        let bottom = visible_window(99, 100, 8);
        assert!(bottom.contains(&99));
        assert_eq!(bottom, 92..100);
    }

    #[test]
    fn inventory_reconciliation_uses_stable_identity_and_renders_each_function_once() {
        let inventory = vec![
            record(
                "0003-remote-usb",
                "Shortcut Remote",
                afsun::hardware::RemoteDriver::ID,
                true,
            ),
            record(
                "0005-remote-bt",
                "Shortcut Remote",
                afsun::hardware::RemoteDriver::BLUETOOTH_ID,
                true,
            ),
            record(
                "0003-receiver-keyboard",
                "MOSART keyboard",
                afsun::hardware::keyboard::Keyboard::ID,
                true,
            ),
            record(
                "0003-receiver-mouse",
                "MOSART mouse",
                afsun::hardware::mouse::Mouse::ID,
                true,
            ),
            record(
                "new-keyboard",
                "New keyboard",
                afsun::hardware::keyboard::Keyboard::ID,
                true,
            ),
        ];
        let saved = vec![
            saved(
                "0003-remote-usb",
                "Shortcut Remote USB",
                afsun::hardware::RemoteDriver::ID,
                true,
            ),
            saved(
                "0005-remote-bt",
                "Shortcut Remote Bluetooth",
                afsun::hardware::RemoteDriver::BLUETOOTH_ID,
                true,
            ),
            saved(
                "0003-receiver-keyboard",
                "MOSART keyboard",
                afsun::hardware::keyboard::Keyboard::ID,
                true,
            ),
            saved(
                "0003-receiver-mouse",
                "MOSART mouse",
                afsun::hardware::mouse::Mouse::ID,
                true,
            ),
        ];
        let runtime = vec![
            runtime("0003-remote-usb", "connected"),
            runtime("0005-remote-bt", "connected"),
            runtime(
                "0003-receiver-keyboard",
                "paused: release all keys before input grab",
            ),
            runtime("0003-receiver-mouse", "connected"),
        ];
        let rows = reconcile_devices(&inventory, &saved, &runtime, true);
        assert_eq!(rows.len(), 5);
        assert_eq!(
            rows.iter()
                .filter(|row| row.id == "0003-remote-usb")
                .count(),
            1
        );
        assert_eq!(
            rows.iter()
                .find(|row| row.id == "0003-remote-usb")
                .unwrap()
                .state,
            "active"
        );
        assert_eq!(
            rows.iter()
                .find(|row| row.id == "0005-remote-bt")
                .unwrap()
                .transport,
            "Bluetooth"
        );
        assert_eq!(
            rows.iter()
                .find(|row| row.id == "0003-receiver-keyboard")
                .unwrap()
                .state,
            "paused: release all keys before input grab"
        );
        assert_eq!(
            rows.iter()
                .find(|row| row.id == "0003-receiver-mouse")
                .unwrap()
                .state,
            "active"
        );
        assert_eq!(
            rows.iter()
                .find(|row| row.id == "new-keyboard")
                .unwrap()
                .state,
            "unmanaged"
        );
        let label = row_label(rows.iter().find(|row| row.id == "0005-remote-bt").unwrap());
        assert!(label.contains("Shortcut Remote Bluetooth"));
        assert!(label.contains("Bluetooth"));
        assert!(!label.contains("0005-remote-bt"));
        assert!(
            row_label_at_width(
                rows.iter().find(|row| row.id == "0005-remote-bt").unwrap(),
                80
            )
            .contains("Shortcut remote")
        );
        let narrow = row_label_at_width(
            rows.iter().find(|row| row.id == "0005-remote-bt").unwrap(),
            40,
        );
        assert!(narrow.contains("Shortcut Remote"));
        assert!(narrow.contains("active"));
        assert!(narrow.chars().count() <= 34);
    }

    #[test]
    fn disconnected_disabled_permission_required_and_duplicate_states_are_distinct() {
        let inventory = vec![
            record(
                "disabled",
                "Disabled keyboard",
                afsun::hardware::keyboard::Keyboard::ID,
                true,
            ),
            record(
                "denied",
                "Denied mouse",
                afsun::hardware::mouse::Mouse::ID,
                false,
            ),
            record(
                "duplicate",
                "Duplicate device",
                afsun::hardware::keyboard::Keyboard::ID,
                true,
            ),
            record(
                "duplicate",
                "Duplicate device copy",
                afsun::hardware::keyboard::Keyboard::ID,
                true,
            ),
        ];
        let mut missing_remote = saved(
            "missing",
            "Disconnected remote",
            afsun::hardware::RemoteDriver::ID,
            true,
        );
        missing_remote.remote_mode = afsun::devices::RemoteMode::Vendor;
        let saved = vec![
            saved(
                "disabled",
                "Disabled keyboard",
                afsun::hardware::keyboard::Keyboard::ID,
                false,
            ),
            saved(
                "denied",
                "Denied mouse",
                afsun::hardware::mouse::Mouse::ID,
                true,
            ),
            saved(
                "duplicate",
                "Duplicate device",
                afsun::hardware::keyboard::Keyboard::ID,
                true,
            ),
            missing_remote,
        ];
        let rows = reconcile_devices(&inventory, &saved, &[], true);
        assert_eq!(rows.len(), 4);
        assert_eq!(
            rows.iter().find(|row| row.id == "disabled").unwrap().state,
            "disabled · connected"
        );
        assert_eq!(
            rows.iter().find(|row| row.id == "denied").unwrap().state,
            "permission required"
        );
        assert_eq!(
            rows.iter().find(|row| row.id == "duplicate").unwrap().state,
            "paused · ambiguous identity"
        );
        assert_eq!(
            rows.iter().find(|row| row.id == "missing").unwrap().state,
            "disconnected"
        );
        let missing = rows.iter().find(|row| row.id == "missing").unwrap();
        assert!(missing.capabilities.contains("K1–K11 (DIAL_PRESS)"));
        assert!(
            missing
                .capabilities
                .contains("runtime availability unavailable")
        );
    }

    #[test]
    fn device_dashboard_shows_effective_runtime_and_saved_override_sources() {
        let mut cfg = Config::initial().unwrap();
        let profile = &mut cfg.profiles[0];
        let profile_name = profile.name.clone();
        profile.groups[0]
            .buttons
            .insert("KEY_A".into(), "KEY_B".into());
        let mut device = saved(
            "keyboard-id",
            "HP Keyboard",
            afsun::hardware::keyboard::Keyboard::ID,
            true,
        );
        device.profile = profile_name.clone();
        device.group = Some(profile.groups[0].name.clone());
        cfg.devices = Some(vec![device]);
        let row = DeviceRow {
            id: "keyboard-id".into(),
            name: "HP Keyboard".into(),
            kind: "Keyboard".into(),
            transport: "USB".into(),
            state: "active".into(),
            capabilities: "verified keyboard keys".into(),
            driver: Some(afsun::hardware::keyboard::Keyboard::ID.into()),
            saved: true,
        };
        let runtime = daemon::RuntimeDeviceSettings {
            id: "keyboard-id".into(),
            profile: profile_name.clone(),
            group: cfg.profiles[0].groups[0].name.clone(),
            dial: cfg.profiles[0].mode.clone(),
            reversal_ms: None,
        };
        let body = device_overview_data(&row, &cfg, Some(&runtime)).unwrap();
        assert!(body.contains("HP Keyboard · Keyboard"));
        assert!(body.contains("USB · active"));
        assert!(body.contains(&format!("Active runtime: profile {profile_name} · group")));
        assert!(body.contains("Custom binding overrides: 0 device-wide · 0 in this profile"));
        assert!(!body.contains("Dial reversal"));
        let disconnected = DeviceRow {
            state: "disconnected".into(),
            ..row
        };
        let body = device_overview_data(&disconnected, &cfg, None).unwrap();
        assert!(body.contains("Active runtime: unavailable"));
        assert!(body.contains("Active profile:"));
        assert!(!body.contains("Active runtime: profile"));
    }

    #[test]
    fn binding_browser_model_distinguishes_profile_and_device_actions_and_cycles() {
        let mut cfg = Config::initial().unwrap();
        let profile = &mut cfg.profiles[0];
        let profile_name = profile.name.clone();
        let group_name = profile.groups[0].name.clone();
        profile.groups[0]
            .buttons
            .insert("KEY_A".into(), "KEY_B".into());
        profile.groups[0]
            .cycles
            .insert("KEY_C".into(), vec!["KEY_D".into(), "KEY_E".into()]);
        let mut device = saved(
            "keyboard-id",
            "HP Keyboard",
            afsun::hardware::keyboard::Keyboard::ID,
            true,
        );
        device.profile = profile_name;
        device.group = Some(group_name);
        device.bindings.insert("KEY_F".into(), "Ctrl+KEY_G".into());
        device.repeat.insert(
            "KEY_F".into(),
            afsun::config::RepeatPolicy::enabled(300, 100),
        );
        cfg.devices = Some(vec![device]);
        let rows = binding_rows_for_profile(&cfg, "keyboard-id", None).unwrap();
        let profile_binding = rows.iter().find(|row| row.control == "KEY_A").unwrap();
        assert_eq!(profile_binding.action, "KEY_B");
        assert_eq!(profile_binding.source, "Shared: personal");
        let device_binding = rows.iter().find(|row| row.control == "KEY_F").unwrap();
        assert_eq!(device_binding.action, "Ctrl+KEY_G");
        assert_eq!(device_binding.source, "Device: all profiles");
        assert!(device_binding.kind.contains("Hold Repeat"));
        assert_eq!(device_binding.repeat_source, "Device: all profiles");
        let cycle = rows.iter().find(|row| row.control == "KEY_C").unwrap();
        assert_eq!(cycle.action, "KEY_D → KEY_E");
        assert!(cycle.kind.starts_with("Cycle"));
        assert_eq!(cycle.source, "Shared: personal");
    }

    #[test]
    fn binding_browser_reports_three_scope_precedence_and_selected_profile() {
        let mut cfg = Config::initial().unwrap();
        let mut device = saved(
            "keyboard-scopes",
            "Keyboard",
            afsun::hardware::keyboard::Keyboard::ID,
            true,
        );
        device.profile_order = vec![cfg.profiles[0].name.clone()];
        device.bindings.insert("KEY_A".into(), "KEY_Z".into());
        cfg.profiles[0].groups[0]
            .buttons
            .insert("KEY_A".into(), "KEY_B".into());
        cfg.profiles[0].groups[0]
            .buttons
            .insert("KEY_C".into(), "KEY_D".into());
        let profile_name = cfg.profiles[0].name.clone();
        device
            .profile_overrides
            .entry(profile_name.clone())
            .or_default()
            .bindings
            .insert("KEY_A".into(), "KEY_C".into());
        cfg.devices = Some(vec![device]);

        let rows = binding_rows_for_profile(&cfg, "keyboard-scopes", Some(&profile_name)).unwrap();
        let top = rows.iter().find(|row| row.control == "KEY_A").unwrap();
        assert_eq!(top.action, "KEY_C");
        assert_eq!(top.source, "Device: personal");
        let global = rows.iter().find(|row| row.control == "KEY_C").unwrap();
        assert_eq!(global.action, "KEY_D");
        assert_eq!(global.source, "Shared: personal");
    }

    #[test]
    fn profile_browser_destination_defaults_to_viewed_profile_not_effective_source() {
        let mut cfg = Config::initial().unwrap();
        let profile_name = cfg.profiles[0].name.clone();
        let mut device = saved(
            "scope-destination",
            "Remote",
            afsun::hardware::RemoteDriver::BLUETOOTH_ID,
            true,
        );
        device.profile_order = vec![profile_name.clone(), "Firefox".into()];
        device.bindings.insert("K1".into(), "Ctrl+L".into());
        let mut firefox = cfg.profiles[0].clone();
        firefox.name = "Firefox".into();
        cfg.profiles.push(firefox);
        cfg.devices = Some(vec![device]);

        assert_eq!(binding_scope_choice(0), "profile");
        assert_eq!(binding_scope_choice(1), "device");
        assert_eq!(binding_scope_choice(2), "shared");
        // The global source remains visible, but does not choose the write
        // target. The profile browser's default is always its viewed profile.
        let rows = binding_rows_for_profile(&cfg, "scope-destination", Some("Firefox")).unwrap();
        assert_eq!(
            rows.iter().find(|row| row.control == "K1").unwrap().source,
            "Device: all profiles"
        );
    }

    #[test]
    fn macro_browser_displays_effective_macro_scope_and_viewed_profile() {
        use afsun::config::{MacroDefinition, MacroStep};
        let mut cfg = Config::initial().unwrap();
        let profile_name = cfg.profiles[0].name.clone();
        let mut firefox = cfg.profiles[0].clone();
        firefox.name = "Firefox".into();
        cfg.profiles.push(firefox);
        let mut device = saved(
            "macro-browser",
            "Remote",
            afsun::hardware::RemoteDriver::BLUETOOTH_ID,
            true,
        );
        device.profile_order = vec![profile_name.clone(), "Firefox".into()];
        device.macros.insert(
            "K1".into(),
            MacroDefinition {
                default_interval_ms: 30,
                steps: vec![MacroStep::Action { action: "A".into() }],
            },
        );
        device
            .profile_overrides
            .entry("Firefox".into())
            .or_default()
            .macros
            .insert(
                "K1".into(),
                MacroDefinition {
                    default_interval_ms: 10,
                    steps: vec![MacroStep::Action { action: "B".into() }],
                },
            );
        cfg.devices = Some(vec![device]);
        let row = binding_rows_for_profile(&cfg, "macro-browser", Some("Firefox"))
            .unwrap()
            .into_iter()
            .find(|row| row.control == "K1")
            .unwrap();
        assert_eq!(row.kind, "Macro");
        assert_eq!(row.source, "Device: Firefox");
        assert!(row.action.contains("1 steps"));
        assert_eq!(binding_scope_choice(0), "profile");
    }

    #[test]
    fn explicitly_disabled_cycle_source_routes_to_cycle_operations() {
        let binding = BindingRow {
            control: "K1".into(),
            action: "Native passthrough".into(),
            kind: "Passthrough".into(),
            source: binding_source_label("profile", "Firefox", Some("cycle disabled")),
            repeat: "Off".into(),
            repeat_source: "Application default".into(),
            cycle_actions: Vec::new(),
            macro_definition: None,
            cycle_repeat: Default::default(),
            cycle_repeat_source: "Application default".into(),
        };
        assert!(binding_is_cycle(&binding));
        assert_eq!(
            binding_scope_command("profile", "device", "Firefox", "main", "K1", true, false),
            ["profile-cycle", "device", "Firefox", "K1", "inherit"]
        );
    }

    #[test]
    fn global_binding_browser_keeps_global_action_visible_when_profile_shadows_it() {
        let mut cfg = Config::initial().unwrap();
        let profile_name = cfg.profiles[0].name.clone();
        let mut firefox = cfg.profiles[0].clone();
        firefox.name = "Firefox".into();
        cfg.profiles.push(firefox);
        let mut device = saved(
            "global-browser",
            "Remote",
            afsun::hardware::RemoteDriver::BLUETOOTH_ID,
            true,
        );
        device.profile_order = vec![profile_name, "Firefox".into()];
        device.bindings.insert("K9".into(), "profile.next".into());
        device
            .profile_overrides
            .entry("Firefox".into())
            .or_default()
            .bindings
            .insert("K9".into(), "Ctrl+R".into());
        cfg.devices = Some(vec![device]);

        let effective = binding_rows_for_profile(&cfg, "global-browser", Some("Firefox")).unwrap();
        assert_eq!(
            effective
                .iter()
                .find(|row| row.control == "K9")
                .unwrap()
                .action,
            "Ctrl+R"
        );
        assert_eq!(
            effective
                .iter()
                .find(|row| row.control == "K9")
                .unwrap()
                .source,
            "Device: Firefox"
        );
        let global = global_binding_rows(&cfg, "global-browser", "Firefox").unwrap();
        assert_eq!(
            global
                .iter()
                .find(|row| row.control == "K9")
                .unwrap()
                .action,
            "profile.next"
        );
        assert_eq!(
            global
                .iter()
                .find(|row| row.control == "K9")
                .unwrap()
                .source,
            "Device: all profiles"
        );
    }

    #[test]
    fn binding_browser_only_lists_dial_press_for_vendor_mode_remotes() {
        let mut cfg = Config::initial().unwrap();
        let mut device = saved(
            "remote-id",
            "Shortcut Remote",
            afsun::hardware::RemoteDriver::ID,
            true,
        );
        device
            .bindings
            .insert("DIAL_PRESS".into(), "dial.next_mode".into());
        cfg.devices = Some(vec![device]);

        let standard = binding_rows_for_profile(&cfg, "remote-id", None).unwrap();
        assert!(!standard.iter().any(|row| row.control == "DIAL_PRESS"));

        cfg.devices.as_mut().unwrap()[0].remote_mode = afsun::devices::RemoteMode::Vendor;
        let vendor = binding_rows_for_profile(&cfg, "remote-id", None).unwrap();
        assert!(vendor.iter().any(|row| row.control == "DIAL_PRESS"));
    }

    #[test]
    fn device_dashboard_actions_are_contextual_and_never_show_enable_and_disable_together() {
        let mut row = DeviceRow {
            id: "device".into(),
            name: "Mouse".into(),
            kind: "Mouse".into(),
            transport: "USB".into(),
            state: "active".into(),
            capabilities: "verified mouse controls".into(),
            driver: Some(afsun::hardware::mouse::Mouse::ID.into()),
            saved: true,
        };
        let active = device_actions(&row);
        assert!(active.contains(&"Disable device".into()));
        assert!(!active.contains(&"Enable device".into()));
        assert!(active.contains(&"Detect and remap a control".into()));
        row.state = "disabled · connected".into();
        let disabled = device_actions(&row);
        assert!(disabled.contains(&"Enable device".into()));
        assert!(!disabled.contains(&"Disable device".into()));
        assert!(!disabled.contains(&"Detect and remap a control".into()));
        row.state = "disconnected".into();
        let disconnected = device_actions(&row);
        assert!(disconnected.contains(&"Disable device".into()));
        assert!(!disconnected.contains(&"Detect and remap a control".into()));
        row.saved = false;
        row.state = "unmanaged".into();
        let unmanaged = device_actions(&row);
        assert!(unmanaged.contains(&"Enroll and enable this device".into()));
        assert!(!unmanaged.contains(&"Disable device".into()));
    }
}
