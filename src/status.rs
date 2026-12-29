use crate::{cli, daemon};
use afsun::{
    config::Config,
    devices::{RemoteMode, SavedDevice},
    hardware::inventory::Driver,
};
use serde::Serialize;
use std::{collections::BTreeMap, io, os::fd::AsRawFd};
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ServiceState {
    Running,
    Stopped,
    Starting,
    ShuttingDown,
    Unresponsive,
}

impl ServiceState {
    fn label(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Stopped => "Stopped",
            Self::Starting => "Starting",
            Self::ShuttingDown => "Shutting down",
            Self::Unresponsive => "Unresponsive (lock held)",
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum DeviceState {
    Active,
    Disabled,
    Disconnected,
    ConnectionUnknown,
    Paused,
    PermissionRequired,
    DriverActivationFailed,
}

impl DeviceState {
    fn label(self) -> &'static str {
        match self {
            Self::Active => "Active",
            Self::Disabled => "Disabled",
            Self::Disconnected => "Disconnected",
            Self::ConnectionUnknown => "Connection unknown",
            Self::Paused => "Paused",
            Self::PermissionRequired => "Permission required",
            Self::DriverActivationFailed => "Driver activation failed",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
struct EffectiveSettings {
    profile: String,
    profile_source: String,
    group: String,
    group_source: String,
    dial_mode: Option<String>,
    dial_source: Option<String>,
    reversal_control: Option<String>,
    reversal_ms: Option<u32>,
    reversal_source: Option<String>,
    runtime: bool,
}

#[derive(Clone, Debug, Serialize)]
struct RemoteStatus {
    driver_mode: RemoteMode,
    configured_controls: String,
    runtime_controls_available: bool,
    center_action: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
struct MacroStatus {
    control: String,
    source: String,
    default_interval_ms: u32,
    steps: Vec<afsun::config::MacroStep>,
}

#[derive(Clone, Debug, Serialize)]
struct LegacySettings {
    profile: String,
    group: String,
    dial_mode: String,
    reversal_ms: u32,
    runtime: bool,
}

#[derive(Clone, Debug, Serialize)]
struct StatusDevice {
    id: String,
    name: String,
    display_name: String,
    identity_policy: String,
    transport: String,
    device_type: String,
    state: DeviceState,
    detail: Option<String>,
    driver: String,
    available_profiles: Vec<String>,
    runtime_capabilities: Option<String>,
    permission_available: Option<bool>,
    settings: EffectiveSettings,
    remote: Option<RemoteStatus>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    macros: Vec<MacroStatus>,
}

#[derive(Clone, Debug, Serialize)]
struct StatusReport {
    schema_version: u8,
    service_state: ServiceState,
    daemon_pid: Option<u32>,
    daemon_running: bool,
    managed_mode: bool,
    enrolled_devices: usize,
    active_devices: Option<usize>,
    paused_devices: usize,
    disconnected_devices: usize,
    disabled_devices: usize,
    permission_required_devices: usize,
    activation_failed_devices: usize,
    warnings: Vec<String>,
    command_execution: Option<CommandExecutionStatus>,
    external_access: Option<Vec<daemon::external::Status>>,
    notifications: Option<String>,
    global_settings: Option<LegacySettings>,
    devices: Vec<StatusDevice>,
}

#[derive(Clone, Debug, Serialize)]
struct CommandExecutionStatus {
    enabled_for_session: bool,
    running_commands: usize,
    simulated: bool,
}

pub(crate) fn run(args: &[&str]) -> afsun::Result<()> {
    let verbose = match args {
        [] => false,
        ["--verbose"] => true,
        ["--json"] => return print_json(),
        _ => return Err("usage: afsun status [--verbose|--json]".into()),
    };
    let report = collect_status()?;
    print!(
        "{}",
        render(&report, terminal_width(), use_color(), verbose)
    );
    Ok(())
}

fn print_json() -> afsun::Result<()> {
    let report = collect_status()?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn collect_status() -> afsun::Result<StatusReport> {
    let config_path = cli::path()?;
    let lifecycle = daemon::lifecycle()?;
    let (service_state, daemon_pid) = match lifecycle {
        daemon::Lifecycle::Running => (ServiceState::Running, None),
        daemon::Lifecycle::Stopped => (ServiceState::Stopped, None),
        daemon::Lifecycle::Starting => (ServiceState::Starting, None),
        daemon::Lifecycle::ShuttingDown => (ServiceState::ShuttingDown, None),
        daemon::Lifecycle::Unresponsive { pid } => (ServiceState::Unresponsive, Some(pid)),
    };
    let daemon_running = service_state == ServiceState::Running;
    let mut warnings = Vec::new();
    let config = if config_path.exists() {
        match Config::load(&config_path) {
            Ok(config) => config,
            Err(error) if daemon_running => {
                warnings.push(format!(
                    "Saved configuration could not be read ({error}); showing the daemon's last loaded configuration."
                ));
                let active = daemon::client("show")?;
                toml::from_str(&active)?
            }
            Err(error) => return Err(error),
        }
    } else {
        Config::initial()?
    };
    let live_states = if daemon_running {
        match daemon::managed_device_states() {
            Ok(states) => states,
            Err(error) => {
                warnings.push(format!("Device runtime details unavailable: {error}"));
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };
    let command_execution = if daemon_running {
        match daemon::client("command status") {
            Ok(value) => {
                let mut fields = value.trim().split('\t');
                let enabled = fields.next();
                let running = fields.next().and_then(|field| field.parse::<usize>().ok());
                let simulated = fields.next().map(|field| field == "simulation");
                match (enabled, running, simulated, fields.next()) {
                    (Some("enabled"), Some(running_commands), Some(simulated), None) => {
                        Some(CommandExecutionStatus {
                            enabled_for_session: true,
                            running_commands,
                            simulated,
                        })
                    }
                    (Some("disabled"), Some(running_commands), Some(simulated), None) => {
                        Some(CommandExecutionStatus {
                            enabled_for_session: false,
                            running_commands,
                            simulated,
                        })
                    }
                    _ => {
                        warnings.push("Command execution status response was malformed; status is unavailable.".into());
                        None
                    }
                }
            }
            Err(error) => {
                warnings.push(format!("Command execution status unavailable: {error}"));
                None
            }
        }
    } else {
        None
    };
    let notifications = if daemon_running {
        daemon::client("show")
            .ok()
            .and_then(|text| Config::parse(&text).ok())
            .map(|config| crate::notifications::settings_status(&config.notifications))
    } else {
        None
    };
    let live_by_id = live_states
        .iter()
        .map(|state| (state.id.as_str(), state))
        .collect::<BTreeMap<_, _>>();
    let saved = config.devices.as_deref().unwrap_or_default();
    let mut devices = Vec::with_capacity(saved.len());
    for saved_device in saved {
        let live = live_by_id.get(saved_device.id.as_str()).copied();
        let (state, detail) = device_state(saved_device, live, daemon_running);
        let runtime = if state == DeviceState::Active {
            let reversal_applicable =
                saved_device.driver == afsun::hardware::mouse::Mouse::ID || is_remote(saved_device);
            match daemon::active_device_settings(&saved_device.id, reversal_applicable) {
                Ok(settings) => settings,
                Err(error) => {
                    warnings.push(format!(
                        "{}: active settings unavailable ({error})",
                        saved_device.name
                    ));
                    None
                }
            }
        } else {
            None
        };
        devices.push(make_device(
            &config,
            saved_device,
            state,
            detail,
            live.map(|entry| entry.capabilities.clone()),
            runtime,
        ));
    }
    disambiguate_names(&mut devices);
    let managed_mode = config.devices.is_some();
    let global_settings = saved.is_empty().then(|| {
        let profile = config
            .profiles
            .iter()
            .find(|profile| profile.name == config.active_profile);
        LegacySettings {
            profile: config.active_profile.clone(),
            group: profile.map_or_else(|| "unknown".into(), |profile| profile.group.clone()),
            dial_mode: profile.map_or_else(|| "unknown".into(), |profile| profile.mode.clone()),
            reversal_ms: profile.map_or(0, |profile| profile.dial_reversal_ms),
            runtime: daemon_running,
        }
    });
    if service_state == ServiceState::Stopped && saved.iter().any(|device| device.enabled) {
        warnings.push("The daemon is stopped; saved enabled devices are not active.".into());
    }
    match service_state {
        ServiceState::Starting => warnings.push(
            "The daemon holds its startup lock; device runtime state is not available yet.".into(),
        ),
        ServiceState::ShuttingDown => warnings.push(
            "The daemon is releasing device sessions; startup must wait for cleanup.".into(),
        ),
        ServiceState::Unresponsive => warnings.push(format!(
            "Daemon process {} holds the lifecycle lock but does not answer IPC; do not remove the lock file.",
            daemon_pid.unwrap_or_default()
        )),
        ServiceState::Running | ServiceState::Stopped => {}
    }
    if !managed_mode {
        warnings.push(
            "Legacy single-remote mode is configured; per-device runtime counts are unavailable."
                .into(),
        );
    }
    let active = devices
        .iter()
        .filter(|device| device.state == DeviceState::Active)
        .count();
    let paused = devices
        .iter()
        .filter(|device| {
            matches!(
                device.state,
                DeviceState::Paused
                    | DeviceState::PermissionRequired
                    | DeviceState::DriverActivationFailed
            )
        })
        .count();
    if devices
        .iter()
        .any(|device| device.state == DeviceState::PermissionRequired)
    {
        warnings.push("One or more devices need input permissions; run `afsun doctor`.".into());
    }
    if devices
        .iter()
        .any(|device| device.state == DeviceState::DriverActivationFailed)
    {
        warnings.push(
            "A selected driver could not activate; inspect the device detail or daemon log.".into(),
        );
    }
    Ok(StatusReport {
        schema_version: 1,
        service_state,
        daemon_pid,
        daemon_running,
        managed_mode,
        enrolled_devices: devices.len(),
        active_devices: (managed_mode && daemon_running).then_some(active),
        paused_devices: paused,
        disconnected_devices: devices
            .iter()
            .filter(|device| device.state == DeviceState::Disconnected)
            .count(),
        disabled_devices: devices
            .iter()
            .filter(|device| device.state == DeviceState::Disabled)
            .count(),
        permission_required_devices: devices
            .iter()
            .filter(|device| device.state == DeviceState::PermissionRequired)
            .count(),
        activation_failed_devices: devices
            .iter()
            .filter(|device| device.state == DeviceState::DriverActivationFailed)
            .count(),
        warnings,
        command_execution,
        external_access: daemon::external::inspect(&config, daemon_running, None).ok(),
        notifications,
        global_settings,
        devices,
    })
}

fn device_state(
    saved: &SavedDevice,
    live: Option<&daemon::ManagedDeviceState>,
    daemon_running: bool,
) -> (DeviceState, Option<String>) {
    if !saved.enabled {
        return (DeviceState::Disabled, None);
    }
    if !daemon_running {
        return (
            DeviceState::ConnectionUnknown,
            Some("connection state is unknown because the daemon is not responding".into()),
        );
    }
    match live {
        Some(entry) if entry.state == "connected" => (DeviceState::Active, None),
        Some(entry) if entry.state == "disabled" => (DeviceState::Disabled, None),
        Some(entry) => {
            let reason = entry
                .state
                .strip_prefix("paused:")
                .map(str::trim)
                .unwrap_or(entry.state.as_str());
            let lower = reason.to_ascii_lowercase();
            let state = if lower.contains("permission")
                || lower.contains("permission denied")
                || lower.contains("access denied")
                || lower.contains("not permitted")
                || lower.contains("eacces")
            {
                DeviceState::PermissionRequired
            } else if lower.contains("activation failed") || lower.contains("failed to activate") {
                DeviceState::DriverActivationFailed
            } else if lower.contains("disconnected") || lower.contains("not found") {
                DeviceState::Disconnected
            } else {
                DeviceState::Paused
            };
            (state, Some(reason.to_owned()))
        }
        None => (
            DeviceState::Disconnected,
            Some("no current inventory entry".into()),
        ),
    }
}

fn make_device(
    config: &Config,
    saved: &SavedDevice,
    state: DeviceState,
    detail: Option<String>,
    runtime_capabilities: Option<String>,
    runtime: Option<daemon::RuntimeDeviceSettings>,
) -> StatusDevice {
    let base = saved.configuration(config);
    let profile_name = runtime
        .as_ref()
        .map(|settings| settings.profile.as_str())
        .unwrap_or(base.active_profile.as_str());
    let profile = base.profiles.iter().find(|p| p.name == profile_name);
    let profile = profile.or_else(|| base.profiles.iter().find(|p| p.name == saved.profile));
    let profile_override = saved.profile_overrides.get(profile_name);
    let group = runtime
        .as_ref()
        .map(|settings| settings.group.clone())
        .or_else(|| profile.map(|p| p.group.clone()))
        .unwrap_or_else(|| "unknown".into());
    let group_source = if runtime.is_some() {
        "active runtime"
    } else if profile_override.is_some_and(|override_| override_.group.is_some()) {
        "device profile override"
    } else if saved.group.is_some() {
        "device override"
    } else {
        "profile inherited"
    };
    let dial_mode = is_remote(saved).then(|| {
        runtime
            .as_ref()
            .map(|settings| settings.dial.clone())
            .or_else(|| profile.map(|p| p.mode.clone()))
            .unwrap_or_else(|| "unknown".into())
    });
    let dial_source = dial_mode.as_ref().map(|_| {
        if runtime.is_some() {
            "active runtime"
        } else if profile_override.is_some_and(|override_| override_.dial.is_some()) {
            "device profile override"
        } else if saved.dial.is_some() {
            "device override"
        } else {
            "profile inherited"
        }
        .to_owned()
    });
    let (reversal_control, reversal_ms, reversal_source) = if saved.driver
        == afsun::hardware::mouse::Mouse::ID
    {
        (
            Some("wheel".into()),
            runtime
                .as_ref()
                .and_then(|settings| settings.reversal_ms)
                .or(saved.reversal_ms)
                .or_else(|| profile_override.and_then(|override_| override_.reversal_ms))
                .or(Some(base.wheel_reversal_ms)),
            Some(
                if saved.reversal_ms.is_some() {
                    "device override"
                } else if profile_override.is_some_and(|override_| override_.reversal_ms.is_some())
                {
                    "device profile override"
                } else if config.wheel_reversal_is_default {
                    "application default"
                } else {
                    "shared configuration"
                }
                .into(),
            ),
        )
    } else if is_remote(saved) {
        let value = runtime
            .as_ref()
            .and_then(|settings| settings.reversal_ms)
            .or(saved.reversal_ms)
            .or_else(|| profile_override.and_then(|override_| override_.reversal_ms))
            .or_else(|| profile.map(|p| p.dial_reversal_ms));
        let source = if saved.reversal_ms.is_some() {
            "device override"
        } else if profile_override.is_some_and(|override_| override_.reversal_ms.is_some()) {
            "device profile override"
        } else if profile.is_some_and(|p| p.dial_reversal_is_default) {
            "application default"
        } else {
            "profile value"
        };
        (Some("dial".into()), value, Some(source.into()))
    } else {
        (None, None, None)
    };
    let center_action = (saved.remote_mode == RemoteMode::Vendor).then(|| {
        profile_override
            .and_then(|override_| override_.bindings.get("DIAL_PRESS"))
            .or_else(|| saved.bindings.get("DIAL_PRESS"))
            .cloned()
            .or_else(|| profile.map(|p| p.center.clone()))
            .unwrap_or_else(|| "disabled".into())
    });
    let macros = profile
        .and_then(|profile| {
            profile
                .groups
                .iter()
                .find(|candidate| candidate.name == group)
        })
        .map(|group| {
            group
                .macros
                .iter()
                .filter(|(control, _)| {
                    control.as_str() != "DIAL_PRESS" || saved.remote_mode == RemoteMode::Vendor
                })
                .map(|(control, definition)| MacroStatus {
                    control: control.clone(),
                    source: if profile_override
                        .is_some_and(|item| item.macros.contains_key(control))
                    {
                        "device-profile override".into()
                    } else if saved.macros.contains_key(control) {
                        "global device override".into()
                    } else {
                        "shared profile".into()
                    },
                    default_interval_ms: definition.default_interval_ms,
                    steps: definition.steps.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    let transport = transport(saved);
    let device_type = device_type(saved);
    StatusDevice {
        id: saved.id.clone(),
        name: saved.name.clone(),
        display_name: friendly_name(saved),
        identity_policy: match saved.identity_policy {
            afsun::devices::IdentityPolicy::Serial => "serial",
            afsun::devices::IdentityPolicy::Bluetooth => "bluetooth",
            afsun::devices::IdentityPolicy::Location => "location",
        }
        .into(),
        transport,
        device_type,
        state,
        detail,
        driver: saved.driver.clone(),
        available_profiles: if saved.profile_order.is_empty() {
            config
                .profiles
                .iter()
                .map(|profile| profile.name.clone())
                .collect()
        } else {
            saved.profile_order.clone()
        },
        runtime_capabilities,
        permission_available: match state {
            DeviceState::Active => Some(true),
            DeviceState::PermissionRequired => Some(false),
            _ => None,
        },
        settings: EffectiveSettings {
            profile: profile_name.to_owned(),
            profile_source: if runtime.is_some() {
                "active runtime".into()
            } else {
                "saved device selection".into()
            },
            group,
            group_source: group_source.into(),
            dial_mode,
            dial_source,
            reversal_control,
            reversal_ms,
            reversal_source,
            runtime: runtime.is_some(),
        },
        remote: is_remote(saved).then(|| RemoteStatus {
            driver_mode: saved.remote_mode,
            configured_controls: afsun::devices::remote_controls(saved.remote_mode).into(),
            runtime_controls_available: state == DeviceState::Active,
            center_action,
        }),
        macros,
    }
}

fn is_remote(saved: &SavedDevice) -> bool {
    saved.driver == afsun::hardware::RemoteDriver::ID
        || saved.driver == afsun::hardware::RemoteDriver::BLUETOOTH_ID
}

fn transport(saved: &SavedDevice) -> String {
    if saved.driver == afsun::hardware::RemoteDriver::BLUETOOTH_ID || saved.id.starts_with("0005-")
    {
        "Bluetooth".into()
    } else if saved.id.starts_with("0003-062a-4101-") {
        "USB receiver".into()
    } else if saved.id.starts_with("0003-") {
        "USB".into()
    } else {
        "Unknown".into()
    }
}

fn device_type(saved: &SavedDevice) -> String {
    if saved.id.starts_with("0003-062a-4101-")
        && saved.driver == afsun::hardware::keyboard::Keyboard::ID
    {
        "Receiver keyboard".into()
    } else if saved.id.starts_with("0003-062a-4101-")
        && saved.driver == afsun::hardware::mouse::Mouse::ID
    {
        "Receiver mouse".into()
    } else if saved.driver == afsun::hardware::keyboard::Keyboard::ID {
        "Keyboard".into()
    } else if saved.driver == afsun::hardware::mouse::Mouse::ID {
        "Mouse".into()
    } else if is_remote(saved) {
        "Shortcut remote".into()
    } else {
        "Input device".into()
    }
}

fn friendly_name(saved: &SavedDevice) -> String {
    if saved.id.starts_with("0003-062a-4101-") {
        return if saved.driver == afsun::hardware::keyboard::Keyboard::ID {
            "MOSART keyboard".into()
        } else if saved.driver == afsun::hardware::mouse::Mouse::ID {
            "MOSART mouse".into()
        } else {
            saved.name.clone()
        };
    }
    if is_remote(saved) {
        return saved
            .name
            .strip_suffix(" Keyboard")
            .unwrap_or(&saved.name)
            .to_owned();
    }
    saved.name.clone()
}

fn disambiguate_names(devices: &mut [StatusDevice]) {
    let mut counts = BTreeMap::<String, usize>::new();
    let mut totals = BTreeMap::<String, usize>::new();
    for device in devices.iter() {
        *totals.entry(device.display_name.clone()).or_default() += 1;
    }
    for device in devices {
        if totals
            .get(&device.display_name)
            .copied()
            .unwrap_or_default()
            > 1
        {
            let number = counts.entry(device.display_name.clone()).or_default();
            *number += 1;
            device.display_name =
                format!("{} — {} ({number})", device.display_name, device.transport);
        }
    }
}

fn terminal_width() -> usize {
    if unsafe { libc::isatty(libc::STDOUT_FILENO) } != 1 {
        return 100;
    }
    let mut size = std::mem::MaybeUninit::<libc::winsize>::zeroed();
    // SAFETY: TIOCGWINSZ writes a winsize to the valid pointer.
    if unsafe {
        libc::ioctl(
            io::stdout().as_raw_fd(),
            libc::TIOCGWINSZ,
            size.as_mut_ptr(),
        )
    } == 0
    {
        // SAFETY: ioctl succeeded and initialized the winsize.
        return usize::from(unsafe { size.assume_init() }.ws_col.max(1));
    }
    100
}

fn use_color() -> bool {
    color_allowed(
        unsafe { libc::isatty(libc::STDOUT_FILENO) == 1 },
        std::env::var_os("NO_COLOR").is_some(),
        &std::env::var("TERM").unwrap_or_default(),
    )
}

fn color_allowed(is_terminal: bool, no_color: bool, term: &str) -> bool {
    is_terminal && !no_color && term != "dumb"
}

fn render(report: &StatusReport, width: usize, color: bool, verbose: bool) -> String {
    let mut out = String::new();
    use std::fmt::Write as _;
    let status = report.service_state.label();
    let status = if color {
        format!(
            "\x1b[{}m{status}\x1b[0m",
            match report.service_state {
                ServiceState::Running => 32,
                ServiceState::Unresponsive => 31,
                ServiceState::Stopped | ServiceState::Starting | ServiceState::ShuttingDown => 33,
            }
        )
    } else {
        status.to_owned()
    };
    writeln!(out, "Afsun status\nService: {status}").unwrap();
    if let Some(commands) = &report.command_execution {
        if width < 60 {
            writeln!(
                out,
                "Commands: {} · running {}",
                if commands.enabled_for_session {
                    "enabled"
                } else {
                    "disabled"
                },
                commands.running_commands
            )
            .unwrap();
        } else {
            writeln!(
                out,
                "Command execution: {} for this session · Running commands: {}{}",
                if commands.enabled_for_session {
                    "enabled"
                } else {
                    "disabled"
                },
                commands.running_commands,
                if commands.simulated {
                    " · simulation"
                } else {
                    ""
                }
            )
            .unwrap();
        }
    } else {
        writeln!(
            out,
            "{}",
            if width < 60 {
                "Commands: unavailable"
            } else {
                "Command execution: unavailable (daemon is not responding)"
            }
        )
        .unwrap();
    }
    if verbose {
        match &report.external_access {
            Some(rows) => writeln!(out, "{}", daemon::external::summary(rows)).unwrap(),
            None => writeln!(out, "External access · status unavailable").unwrap(),
        }
    }
    if verbose && let Some(notification_state) = &report.notifications {
        writeln!(out, "{notification_state}").unwrap();
    }
    if report.managed_mode {
        if width < 82 {
            if let Some(active) = report.active_devices {
                writeln!(
                    out,
                    "Devices: {} enrolled · {active} active",
                    report.enrolled_devices
                )
                .unwrap();
                writeln!(
                    out,
                    "Paused: {} · disconnected: {} · disabled: {}",
                    report.paused_devices, report.disconnected_devices, report.disabled_devices
                )
                .unwrap();
            } else {
                writeln!(
                    out,
                    "Devices: {} enrolled · runtime state unavailable",
                    report.enrolled_devices
                )
                .unwrap();
            }
        } else {
            if let Some(active) = report.active_devices {
                writeln!(
                    out,
                    "Devices: {} enrolled · {active} active · {} paused · {} disconnected · {} disabled",
                    report.enrolled_devices,
                    report.paused_devices,
                    report.disconnected_devices,
                    report.disabled_devices
                )
                .unwrap();
            } else {
                writeln!(
                    out,
                    "Devices: {} enrolled · runtime state unavailable",
                    report.enrolled_devices
                )
                .unwrap();
            }
        }
    } else {
        if width < 82 {
            out.push_str("Devices: legacy single-remote mode\n");
            out.push_str("Managed-device count unavailable\n");
        } else {
            writeln!(
                out,
                "Devices: legacy single-remote mode · count unavailable"
            )
            .unwrap();
        }
    }
    if report.permission_required_devices > 0 || report.activation_failed_devices > 0 {
        if width < 82 {
            if report.permission_required_devices > 0 {
                writeln!(
                    out,
                    "Permission required: {}",
                    report.permission_required_devices
                )
                .unwrap();
            }
            if report.activation_failed_devices > 0 {
                writeln!(
                    out,
                    "Driver activation failed: {}",
                    report.activation_failed_devices
                )
                .unwrap();
            }
        } else {
            writeln!(
                out,
                "Issues: {} permission required · {} driver activation failed",
                report.permission_required_devices, report.activation_failed_devices
            )
            .unwrap();
        }
    }
    if !report.warnings.is_empty() {
        out.push_str("Warnings\n");
        for warning in &report.warnings {
            wrap_warning(&mut out, warning, width.max(24));
        }
    }
    if report.devices.is_empty() {
        if let Some(settings) = &report.global_settings {
            if report.managed_mode {
                out.push_str("\nGlobal profile settings · no device enrollment\n");
            } else {
                out.push_str("\nLegacy shortcut remote · Standard HID\n");
                writeln!(
                    out,
                    "Controls: {} · dial +/−",
                    afsun::devices::remote_controls(RemoteMode::StandardHid)
                )
                .unwrap();
            }
            if width < 82 {
                writeln!(
                    out,
                    "Profile: {}",
                    truncate(&settings.profile, width.saturating_sub(9).max(8))
                )
                .unwrap();
                writeln!(
                    out,
                    "Group: {}",
                    truncate(&settings.group, width.saturating_sub(7).max(8))
                )
                .unwrap();
                writeln!(
                    out,
                    "Dial mode: {}",
                    truncate(&settings.dial_mode, width.saturating_sub(12).max(8))
                )
                .unwrap();
                writeln!(out, "Dial reversal: {} ms", settings.reversal_ms).unwrap();
            } else {
                writeln!(
                    out,
                    "Effective configuration\nPROFILE       GROUP         DIAL MODE   DIAL REVERSAL\n{:<12}  {:<12}  {:<10}  {} ms",
                    truncate(&settings.profile, 12),
                    truncate(&settings.group, 12),
                    truncate(&settings.dial_mode, 10),
                    settings.reversal_ms
                )
                .unwrap();
            }
            if verbose {
                writeln!(
                    out,
                    "Source: {}",
                    if settings.runtime {
                        "daemon runtime configuration"
                    } else {
                        "saved configuration; no active daemon"
                    }
                )
                .unwrap();
            }
        } else {
            out.push_str("\nNo managed devices enrolled.\n");
        }
        return out;
    }
    out.push_str("\nDevices\n");
    if width < 70 {
        for device in &report.devices {
            let name = truncate_unique_name(&device.display_name, width.saturating_sub(4).max(8));
            writeln!(out, "• {name}").unwrap();
            writeln!(
                out,
                "  Transport: {}",
                truncate(&device.transport, width.saturating_sub(13).max(8))
            )
            .unwrap();
            let state = device.detail.as_ref().map_or_else(
                || state_text(device, color),
                |detail| {
                    let detail_width = width
                        .saturating_sub(9 + UnicodeWidthStr::width(device.state.label()) + 3)
                        .max(1);
                    format!(
                        "{} — {}",
                        state_text(device, color),
                        truncate(&single_line(detail), detail_width)
                    )
                },
            );
            writeln!(out, "  State: {state}").unwrap();
        }
    } else {
        let name_width = width.saturating_sub(12 + 24 + 16 + 6).max(12);
        writeln!(
            out,
            "{:<name_width$}  {:<12}  {:<24}  {:<16}",
            "DEVICE", "TRANSPORT", "STATE", "REVERSAL"
        )
        .unwrap();
        for device in &report.devices {
            let reversal = match (
                &device.settings.reversal_control,
                device.settings.reversal_ms,
            ) {
                (Some(control), Some(ms)) => format!("{control} {ms} ms"),
                _ => "—".into(),
            };
            writeln!(
                out,
                "{}  {:<12}  {:<24}  {:<16}",
                pad_unique_display(&device.display_name, name_width),
                device.transport,
                state_text(device, color),
                reversal,
            )
            .unwrap();
            if let Some(detail) = &device.detail {
                writeln!(
                    out,
                    "  ↳ {}",
                    truncate(&single_line(detail), width.saturating_sub(5).max(8))
                )
                .unwrap();
            }
        }
    }
    if verbose {
        out.push_str("\nEffective configuration\n");
        let has_dial = report
            .devices
            .iter()
            .any(|device| device.settings.dial_mode.is_some());
        let has_filter = report
            .devices
            .iter()
            .any(|device| device.settings.reversal_control.is_some());
        let narrow = width < 70;
        if narrow {
            for device in &report.devices {
                let settings = &device.settings;
                write!(
                    out,
                    "• {}\n  Profile: {}\n  Group: {}",
                    truncate(&device.display_name, width.saturating_sub(2).max(8)),
                    truncate(&settings.profile, width.saturating_sub(11).max(8)),
                    truncate(&settings.group, width.saturating_sub(9).max(8))
                )
                .unwrap();
                out.push('\n');
                if let Some(dial) = settings.dial_mode.as_deref().filter(|_| has_dial) {
                    writeln!(
                        out,
                        "  Dial mode: {}",
                        truncate(dial, width.saturating_sub(14).max(8))
                    )
                    .unwrap();
                }
                if has_filter
                    && let (Some(control), Some(ms)) =
                        (&settings.reversal_control, settings.reversal_ms)
                {
                    writeln!(out, "  {control} reversal: {ms} ms").unwrap();
                }
                if verbose {
                    writeln!(
                        out,
                        "  Sources: profile {}; group {}; runtime {}",
                        settings.profile_source,
                        settings.group_source,
                        if settings.runtime {
                            "active"
                        } else {
                            "saved only"
                        }
                    )
                    .unwrap();
                    if has_dial && let Some(source) = &settings.dial_source {
                        writeln!(out, "  Dial source: {source}").unwrap();
                    }
                    if has_filter && let Some(source) = &settings.reversal_source {
                        writeln!(out, "  Filter source: {source}").unwrap();
                    }
                }
            }
        } else {
            let name_width = width.saturating_sub(56).clamp(12, 30);
            let mut header = format!(
                "{:<name_width$}  {:<12}  {:<12}",
                "DEVICE", "PROFILE", "GROUP"
            );
            if has_dial {
                header.push_str("  DIAL MODE  ");
            }
            if has_filter {
                header.push_str("  REVERSAL");
            }
            writeln!(out, "{header}").unwrap();
            for device in &report.devices {
                let settings = &device.settings;
                write!(
                    out,
                    "{}  {:<12.12}  {:<12.12}",
                    pad_display(&device.display_name, name_width),
                    truncate(&settings.profile, 12),
                    truncate(&settings.group, 12),
                )
                .unwrap();
                if has_dial {
                    write!(
                        out,
                        "  {:<10}",
                        settings.dial_mode.as_deref().map_or("—", |dial| dial)
                    )
                    .unwrap();
                }
                if has_filter {
                    let filter = match (&settings.reversal_control, settings.reversal_ms) {
                        (Some(control), Some(ms)) => format!("{control} {ms} ms"),
                        _ => "—".into(),
                    };
                    write!(out, "  {filter}").unwrap();
                }
                out.push('\n');
                if verbose {
                    writeln!(
                        out,
                        "  Sources: profile {}; group {}; runtime {}",
                        settings.profile_source,
                        settings.group_source,
                        if settings.runtime {
                            "active"
                        } else {
                            "saved only"
                        }
                    )
                    .unwrap();
                    if has_dial && let Some(source) = &settings.dial_source {
                        writeln!(out, "  Dial source: {source}").unwrap();
                    }
                    if has_filter && let Some(source) = &settings.reversal_source {
                        writeln!(out, "  Filter source: {source}").unwrap();
                    }
                }
            }
        }
    }
    let remotes = report
        .devices
        .iter()
        .filter(|device| verbose || device.state == DeviceState::Active)
        .filter_map(|device| device.remote.as_ref().map(|remote| (device, remote)));
    let remotes = remotes.collect::<Vec<_>>();
    if !remotes.is_empty() {
        out.push_str("\nShortcut remotes\n");
        for (device, remote) in remotes {
            let mode = match remote.driver_mode {
                RemoteMode::StandardHid => "Standard HID",
                RemoteMode::Vendor => "Vendor Mode",
            };
            let center = remote.center_action.as_ref().map_or_else(
                || {
                    if remote.driver_mode == RemoteMode::StandardHid {
                        "unavailable in Standard HID".into()
                    } else {
                        "unavailable".into()
                    }
                },
                |action| action.clone(),
            );
            if width < 96 {
                writeln!(
                    out,
                    "• {} · {}\n  Dial: {} · Center: {}",
                    truncate_unique_name(&device.display_name, width.saturating_sub(4).max(8)),
                    mode,
                    device.settings.dial_mode.as_deref().unwrap_or("active"),
                    truncate(&center, width.saturating_sub(12).max(8))
                )
                .unwrap();
            } else {
                writeln!(
                    out,
                    "• {} · {} · dial {} · center {}",
                    truncate_unique_name(&device.display_name, width.saturating_sub(4).max(8)),
                    mode,
                    device.settings.dial_mode.as_deref().unwrap_or("active"),
                    center
                )
                .unwrap();
            }
            if verbose {
                writeln!(
                    out,
                    "  Controls: {}",
                    truncate(&remote.configured_controls, width.saturating_sub(12).max(8))
                )
                .unwrap();
                if !remote.runtime_controls_available {
                    out.push_str("  Configured controls; runtime unavailable\n");
                }
            } else {
                writeln!(
                    out,
                    "  Controls: {}",
                    truncate(&remote.configured_controls, width.saturating_sub(12).max(8))
                )
                .unwrap();
            }
        }
    }
    if verbose {
        out.push_str("\nTechnical details\n");
        for device in &report.devices {
            writeln!(
                out,
                "• {}\n  ID: {}\n  Driver: {}\n  Identity policy: {}\n  Permission: {}\n  State: {:?}",
                device.display_name,
                device.id,
                device.driver,
                device.identity_policy,
                device.permission_available.map_or("not checked", |available| {
                    if available { "available" } else { "unavailable" }
                }),
                device.state
            )
            .unwrap();
            if let Some(capabilities) = &device.runtime_capabilities {
                writeln!(out, "  Runtime capabilities: {capabilities}").unwrap();
            }
        }
    }
    out
}

fn state_text(device: &StatusDevice, color: bool) -> String {
    let label = device.state.label();
    if !color {
        return label.into();
    }
    let color_code = match device.state {
        DeviceState::Active => 32,
        DeviceState::Disabled | DeviceState::Disconnected | DeviceState::ConnectionUnknown => 90,
        DeviceState::Paused => 33,
        DeviceState::PermissionRequired | DeviceState::DriverActivationFailed => 31,
    };
    format!("\x1b[{color_code}m{label}\x1b[0m")
}

fn truncate(value: &str, width: usize) -> String {
    if UnicodeWidthStr::width(value) <= width {
        return value.to_owned();
    }
    let target = width.saturating_sub(1);
    let mut out = String::new();
    let mut used = 0;
    for character in value.chars() {
        let char_width = unicode_width::UnicodeWidthChar::width(character).unwrap_or(0);
        if used + char_width > target {
            break;
        }
        out.push(character);
        used += char_width;
    }
    out.push('…');
    out
}

fn pad_display(value: &str, width: usize) -> String {
    let value = truncate(value, width);
    let used = UnicodeWidthStr::width(value.as_str());
    format!("{value}{}", " ".repeat(width.saturating_sub(used)))
}

fn pad_unique_display(value: &str, width: usize) -> String {
    let value = truncate_unique_name(value, width);
    let used = UnicodeWidthStr::width(value.as_str());
    format!("{value}{}", " ".repeat(width.saturating_sub(used)))
}

fn single_line(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_unique_name(value: &str, width: usize) -> String {
    if UnicodeWidthStr::width(value) <= width {
        return value.to_owned();
    }
    if let Some((base, suffix)) = value.rsplit_once(" (")
        && suffix.ends_with(')')
    {
        let suffix = format!(" ({suffix}");
        let suffix_width = UnicodeWidthStr::width(suffix.as_str());
        if suffix_width < width {
            return format!("{}{}", truncate(base, width - suffix_width), suffix);
        }
    }
    truncate(value, width)
}

fn wrap_warning(out: &mut String, warning: &str, width: usize) {
    let prefix = "• ";
    let continuation = "  ";
    let text = single_line(warning);
    let mut line = String::from(prefix);
    let mut used = UnicodeWidthStr::width(prefix);
    for word in text.split_whitespace() {
        let word_width = UnicodeWidthStr::width(word);
        if used > UnicodeWidthStr::width(continuation) && used + 1 + word_width > width {
            out.push_str(&line);
            out.push('\n');
            line = String::from(continuation);
            used = UnicodeWidthStr::width(continuation);
        } else if used > UnicodeWidthStr::width(prefix) {
            line.push(' ');
            used += 1;
        }
        line.push_str(word);
        used += word_width;
    }
    out.push_str(&line);
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(name: &str, id: &str, driver: &str, state: DeviceState) -> StatusDevice {
        StatusDevice {
            id: id.into(),
            name: name.into(),
            display_name: name.into(),
            identity_policy: "serial".into(),
            transport: "USB".into(),
            device_type: "Keyboard".into(),
            state,
            detail: None,
            driver: driver.into(),
            available_profiles: vec!["personal".into()],
            runtime_capabilities: None,
            permission_available: match state {
                DeviceState::Active => Some(true),
                DeviceState::PermissionRequired => Some(false),
                _ => None,
            },
            settings: EffectiveSettings {
                profile: "personal".into(),
                profile_source: "active runtime".into(),
                group: "drawing".into(),
                group_source: "active runtime".into(),
                dial_mode: None,
                dial_source: None,
                reversal_control: None,
                reversal_ms: None,
                reversal_source: None,
                runtime: state == DeviceState::Active,
            },
            remote: None,
            macros: Vec::new(),
        }
    }

    #[test]
    fn wide_and_narrow_status_render_without_controlled_wrapping() {
        let mut report = StatusReport {
            schema_version: 1,
            service_state: ServiceState::Running,
            daemon_pid: None,
            daemon_running: true,
            managed_mode: true,
            enrolled_devices: 2,
            active_devices: Some(1),
            paused_devices: 0,
            disconnected_devices: 1,
            disabled_devices: 0,
            permission_required_devices: 0,
            activation_failed_devices: 0,
            warnings: vec![],
            command_execution: None,
            external_access: Some(vec![]),
            notifications: None,
            global_settings: None,
            devices: vec![
                device(
                    "USB Keyboard",
                    "long-id-a",
                    "usb-keyboard",
                    DeviceState::Active,
                ),
                device(
                    "Disconnected",
                    "long-id-b",
                    "usb-mouse",
                    DeviceState::Disconnected,
                ),
            ],
        };
        let wide = render(&report, 110, false, false);
        assert!(wide.contains("TRANSPORT"));
        assert!(wide.contains("USB Keyboard"));
        assert!(!wide.contains("long-id-a"));
        let narrow = render(&report, 45, false, false);
        assert!(narrow.contains("Transport: USB"));
        assert!(narrow.contains("Disconnected"));
        assert!(!narrow.contains("long-id-b"));
        report.devices[0].display_name = "鍵盤 — Очень длинное device name".into();
        let unicode = render(&report, 86, false, false);
        assert!(unicode.contains("鍵盤"));
        report.devices[0].display_name =
            "鍵盤 — Очень длинное device name with a lengthy suffix".into();
        report.devices[0].detail =
            Some("A descriptive permission error that should be truncated".into());
        report.devices[0].settings.profile = "a-long-profile-name-for-layout".into();
        report.devices[0].settings.group = "a-long-group-name-for-layout".into();
        let narrow = render(&report, 45, false, false);
        assert!(
            narrow
                .lines()
                .all(|line| UnicodeWidthStr::width(line) <= 45),
            "narrow line exceeded width: {:?}",
            narrow
                .lines()
                .find(|line| UnicodeWidthStr::width(*line) > 45)
        );
    }

    #[test]
    fn duplicate_names_get_distinct_transport_labels_and_remote_modes_are_clear() {
        let mut devices = vec![
            device(
                "Shortcut Remote Keyboard",
                "usb",
                afsun::hardware::RemoteDriver::ID,
                DeviceState::Active,
            ),
            device(
                "Shortcut Remote Keyboard",
                "bt",
                afsun::hardware::RemoteDriver::BLUETOOTH_ID,
                DeviceState::Active,
            ),
        ];
        devices[0].transport = "USB".into();
        devices[0].device_type = "Shortcut remote".into();
        devices[0].remote = Some(RemoteStatus {
            driver_mode: RemoteMode::StandardHid,
            configured_controls: afsun::devices::remote_controls(RemoteMode::StandardHid).into(),
            runtime_controls_available: true,
            center_action: None,
        });
        devices[1].transport = "Bluetooth".into();
        devices[1].device_type = "Shortcut remote".into();
        devices[1].remote = Some(RemoteStatus {
            driver_mode: RemoteMode::Vendor,
            configured_controls: afsun::devices::remote_controls(RemoteMode::Vendor).into(),
            runtime_controls_available: true,
            center_action: Some("dial.next_mode".into()),
        });
        disambiguate_names(&mut devices);
        devices.sort_by_key(|device| match device.state {
            DeviceState::Active => 0,
            DeviceState::Paused
            | DeviceState::PermissionRequired
            | DeviceState::DriverActivationFailed => 1,
            DeviceState::Disconnected => 2,
            DeviceState::ConnectionUnknown => 3,
            DeviceState::Disabled => 4,
        });
        assert_ne!(devices[0].display_name, devices[1].display_name);
        assert!(devices[0].display_name.contains("USB"));
        assert!(devices[1].display_name.contains("Bluetooth"));
        let report = StatusReport {
            schema_version: 1,
            service_state: ServiceState::Running,
            daemon_pid: None,
            daemon_running: true,
            managed_mode: true,
            enrolled_devices: 2,
            active_devices: Some(2),
            paused_devices: 0,
            disconnected_devices: 0,
            disabled_devices: 0,
            permission_required_devices: 0,
            activation_failed_devices: 0,
            warnings: vec![],
            command_execution: None,
            external_access: Some(vec![]),
            notifications: None,
            global_settings: None,
            devices,
        };
        let text = render(&report, 110, false, false);
        assert!(text.contains("Standard HID"));
        assert!(text.contains("Vendor Mode"));
        assert!(text.contains("K1–K11 (DIAL_PRESS)"));
    }

    #[test]
    fn unresponsive_lock_holder_is_not_reported_as_stopped() {
        let report = StatusReport {
            schema_version: 1,
            service_state: ServiceState::Unresponsive,
            daemon_pid: Some(4669),
            daemon_running: false,
            managed_mode: true,
            enrolled_devices: 1,
            active_devices: None,
            paused_devices: 0,
            disconnected_devices: 0,
            disabled_devices: 0,
            permission_required_devices: 0,
            activation_failed_devices: 0,
            warnings: vec![
                "Daemon process 4669 holds the lifecycle lock but does not answer IPC; do not remove the lock file.".into(),
            ],
            command_execution: None,
            external_access: Some(vec![]),
            notifications: None,
            global_settings: None,
            devices: Vec::new(),
        };
        let text = render(&report, 80, false, false);
        assert!(text.contains("Service: Unresponsive (lock held)"));
        assert!(text.contains("process 4669"));
        assert!(!text.contains("Service: Stopped"));
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["service_state"], "unresponsive");
        assert_eq!(json["daemon_pid"], 4669);
        assert_eq!(json["daemon_running"], false);
    }

    #[test]
    fn compact_table_at_eighty_columns_preserves_duplicate_name_suffixes() {
        let one = truncate_unique_name("Shortcut Remote — Bluetooth (1)", 22);
        let two = truncate_unique_name("Shortcut Remote — Bluetooth (2)", 22);
        assert_ne!(one, two);
        assert!(one.ends_with("(1)"));
        assert!(two.ends_with("(2)"));
        assert!(pad_unique_display("Shortcut Remote — Bluetooth (1)", 22).ends_with("(1)"));
        let mut devices = vec![
            device("Shortcut Remote", "id-1", "remote-usb", DeviceState::Active),
            device("Shortcut Remote", "id-2", "remote-usb", DeviceState::Active),
        ];
        for item in &mut devices {
            item.transport = "Bluetooth".into();
        }
        disambiguate_names(&mut devices);
        let report = StatusReport {
            schema_version: 1,
            service_state: ServiceState::Running,
            daemon_pid: None,
            daemon_running: true,
            managed_mode: true,
            enrolled_devices: 2,
            active_devices: Some(2),
            paused_devices: 0,
            disconnected_devices: 0,
            disabled_devices: 0,
            permission_required_devices: 0,
            activation_failed_devices: 0,
            warnings: vec![],
            command_execution: None,
            external_access: Some(vec![]),
            notifications: None,
            global_settings: None,
            devices,
        };
        let text = render(&report, 80, false, false);
        assert!(text.contains("(1)"));
        assert!(text.contains("(2)"));
        assert!(text.contains("REVERSAL"));
    }

    #[test]
    fn long_warnings_wrap_without_truncating_the_error() {
        let mut output = String::new();
        wrap_warning(
            &mut output,
            "keyboard access unavailable because permissions are missing",
            32,
        );
        assert_eq!(
            output.split_whitespace().collect::<Vec<_>>().join(" "),
            "• keyboard access unavailable because permissions are missing"
        );
        assert!(
            output
                .lines()
                .all(|line| UnicodeWidthStr::width(line) <= 32)
        );
    }

    #[test]
    fn permission_failure_and_driver_activation_failure_keep_distinct_states() {
        let saved = SavedDevice {
            id: "device".into(),
            identity_policy: Default::default(),
            driver: "usb-keyboard".into(),
            remote_mode: RemoteMode::StandardHid,
            name: "Fixture keyboard".into(),
            enabled: true,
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
        };
        let permission = daemon::ManagedDeviceState {
            id: "device".into(),
            name: saved.name.clone(),
            transport: "USB".into(),
            state: "paused: permission denied opening keyboard".into(),
            profile: "personal".into(),
            capabilities: "keyboard keys".into(),
        };
        assert_eq!(
            device_state(&saved, Some(&permission), true).0,
            DeviceState::PermissionRequired
        );
        let activation = daemon::ManagedDeviceState {
            state: "paused: USB vendor-mode activation failed".into(),
            ..permission
        };
        assert_eq!(
            device_state(&saved, Some(&activation), true).0,
            DeviceState::DriverActivationFailed
        );
    }

    #[test]
    fn stopped_daemon_marks_enabled_device_connection_state_unknown() {
        let saved = SavedDevice {
            id: "device".into(),
            identity_policy: Default::default(),
            driver: "usb-keyboard".into(),
            remote_mode: RemoteMode::StandardHid,
            name: "Fixture keyboard".into(),
            enabled: true,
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
        };
        let (state, reason) = device_state(&saved, None, false);
        assert_eq!(state, DeviceState::ConnectionUnknown);
        assert_eq!(state.label(), "Connection unknown");
        assert!(reason.unwrap().contains("unknown"));
        let json = serde_json::to_value(state).unwrap();
        assert_eq!(json, "connection_unknown");
    }

    #[test]
    fn default_filter_omits_irrelevant_keyboard_settings_and_retains_remote_mode() {
        let config = Config::initial().unwrap();
        let keyboard = SavedDevice {
            id: "0003-keyboard".into(),
            identity_policy: Default::default(),
            driver: afsun::hardware::keyboard::Keyboard::ID.into(),
            remote_mode: RemoteMode::StandardHid,
            name: "Keyboard".into(),
            enabled: true,
            profile: config.active_profile.clone(),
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
        };
        let keyboard = make_device(
            &config,
            &keyboard,
            DeviceState::Disconnected,
            None,
            None,
            None,
        );
        assert!(keyboard.settings.dial_mode.is_none());
        assert!(keyboard.settings.reversal_ms.is_none());

        let remote = SavedDevice {
            id: "0005-remote".into(),
            identity_policy: Default::default(),
            driver: afsun::hardware::RemoteDriver::BLUETOOTH_ID.into(),
            remote_mode: RemoteMode::Vendor,
            name: "Shortcut Remote Keyboard".into(),
            enabled: true,
            profile: config.active_profile.clone(),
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
            reversal_ms: Some(200),
        };
        let remote = make_device(
            &config,
            &remote,
            DeviceState::Disconnected,
            None,
            None,
            None,
        );
        let info = remote.remote.unwrap();
        assert_eq!(info.driver_mode, RemoteMode::Vendor);
        assert!(info.configured_controls.contains("K1–K11 (DIAL_PRESS)"));
        assert!(!info.runtime_controls_available);
        assert_eq!(remote.settings.reversal_ms, Some(200));
    }

    #[test]
    fn structured_status_reports_effective_macro_scope_and_steps() {
        use afsun::config::{MacroDefinition, MacroStep};
        let config = Config::initial().unwrap();
        let mut saved = SavedDevice {
            id: "0005-remote".into(),
            identity_policy: Default::default(),
            driver: afsun::hardware::RemoteDriver::BLUETOOTH_ID.into(),
            remote_mode: RemoteMode::Vendor,
            name: "Shortcut Remote Keyboard".into(),
            enabled: true,
            profile: config.active_profile.clone(),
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
        };
        saved.macros.insert(
            "DIAL_PRESS".into(),
            MacroDefinition {
                default_interval_ms: 30,
                steps: vec![MacroStep::Action {
                    action: "Enter".into(),
                }],
            },
        );
        let shown = make_device(&config, &saved, DeviceState::Disconnected, None, None, None);
        assert_eq!(shown.macros.len(), 1);
        assert_eq!(shown.macros[0].source, "global device override");
        let value = serde_json::to_value(shown).unwrap();
        assert_eq!(value["macros"][0]["control"], "DIAL_PRESS");
        assert_eq!(value["macros"][0]["source"], "global device override");
        assert_eq!(value["macros"][0]["steps"][0]["action"], "Enter");
    }

    #[test]
    fn active_keyboard_settings_come_from_runtime_and_have_no_filter() {
        let config = Config::initial().unwrap();
        for id in ["hp-keyboard", "mosart-keyboard"] {
            let saved = SavedDevice {
                id: id.into(),
                identity_policy: Default::default(),
                driver: afsun::hardware::keyboard::Keyboard::ID.into(),
                remote_mode: RemoteMode::StandardHid,
                name: id.into(),
                enabled: true,
                profile: config.active_profile.clone(),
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
            };
            let runtime = daemon::parse_runtime_device_settings(
                &format!("{id}\tpersonal\tdrawing\tzoom\t"),
                id,
                false,
            )
            .unwrap()
            .unwrap();
            let shown = make_device(
                &config,
                &saved,
                DeviceState::Active,
                None,
                Some("configured controls: keyboard keys".into()),
                Some(runtime),
            );
            assert!(shown.settings.runtime);
            assert_eq!(shown.settings.profile, "personal");
            assert_eq!(shown.settings.group, "drawing");
            assert_eq!(shown.settings.dial_mode, None);
            assert_eq!(shown.settings.reversal_ms, None);
            let value = serde_json::to_value(shown).unwrap();
            assert_eq!(value["settings"]["runtime"], true);
            assert_eq!(value["settings"]["profile"], "personal");
            assert_eq!(value["settings"]["group"], "drawing");
            assert_eq!(value["settings"]["reversal_ms"], serde_json::Value::Null);
        }
    }

    #[test]
    fn renderer_respects_no_color_and_json_schema_serializes_without_terminal_codes() {
        let report = StatusReport {
            schema_version: 1,
            service_state: ServiceState::Stopped,
            daemon_pid: None,
            daemon_running: false,
            managed_mode: true,
            enrolled_devices: 1,
            active_devices: Some(0),
            paused_devices: 0,
            disconnected_devices: 1,
            disabled_devices: 0,
            permission_required_devices: 0,
            activation_failed_devices: 0,
            warnings: vec!["daemon stopped".into()],
            command_execution: Some(CommandExecutionStatus {
                enabled_for_session: true,
                running_commands: 2,
                simulated: false,
            }),
            external_access: Some(vec![]),
            notifications: Some("Notifications: enabled and available".into()),
            global_settings: None,
            devices: vec![device(
                "Mouse",
                "id-1",
                "usb-mouse",
                DeviceState::Disconnected,
            )],
        };
        assert!(!render(&report, 100, false, false).contains('\u{1b}'));
        assert!(!color_allowed(false, false, "xterm-256color"));
        assert!(!color_allowed(true, true, "xterm-256color"));
        assert!(!color_allowed(true, false, "dumb"));
        assert!(color_allowed(true, false, "xterm-256color"));
        let json = serde_json::to_string(&report).unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["devices"][0]["state"], "disconnected");
        assert_eq!(value["command_execution"]["enabled_for_session"], true);
        assert_eq!(value["command_execution"]["running_commands"], 2);
        assert_eq!(
            value["notifications"],
            "Notifications: enabled and available"
        );
        assert!(!json.contains("\\u001b"));
    }
}
