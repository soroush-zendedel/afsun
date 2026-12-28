//! Explicit, device-scoped udev permission planning and management.
//!
//! Discovery and planning are read-only. System changes occur only after a
//! preview and confirmation, through fixed `sudo` argv and one Afsun-owned file.
use afsun::hardware::{
    self, RemoteDriver,
    inventory::{self, Device, Driver, Evidence, Identification, Interface},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    fmt::Write as FmtWrite,
    fs,
    io::{self, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
        net::UnixStream,
    },
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

pub const GROUP: &str = "afsun-input";
pub const RULE_PATH: &str = "/etc/udev/rules.d/71-afsun-managed.rules";
const RULE_MARKER: &str = "# AFSUN-MANAGED-RULES-V1";
static STAGE_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdentitySelector {
    Serial(String),
    Location(String),
    Bluetooth(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Role {
    Keyboard,
    Mouse,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputRuleTarget {
    pub name: String,
    /// Ephemeral path for diagnostics and targeted rule refresh only.
    pub node: PathBuf,
    pub bus: u16,
    pub vendor: u16,
    pub product: u16,
    pub role: Role,
    pub selector: IdentitySelector,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HidRuleTarget {
    pub bus: u16,
    pub vendor: u16,
    pub product: u16,
    pub hid_phys: Option<String>,
    pub hid_uniq: Option<String>,
    /// Constrain a HID rule to a verified USB interface ancestor when needed.
    pub interface_number: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceRulePlan {
    pub id: String,
    pub name: String,
    pub driver: String,
    pub input: Vec<InputRuleTarget>,
    pub hid: Option<HidRuleTarget>,
    /// Current sysfs event/hidraw paths used only for a targeted change event.
    pub trigger_paths: Vec<PathBuf>,
}

#[derive(Debug)]
pub struct Selectable {
    pub plan: DeviceRulePlan,
    pub remote_mode: Option<afsun::devices::RemoteMode>,
    pub input_readable: bool,
    pub hid_readable: bool,
    pub hid_writable: bool,
    pub hid_write_required: bool,
    pub capabilities: String,
}

fn safe_value(value: &str) -> io::Result<&str> {
    if value.is_empty()
        || value.len() > 512
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" ._:+/@-".contains(&b))
    {
        return Err(io::Error::other(
            "device metadata contains udev pattern or control characters; refusing to generate a rule",
        ));
    }
    Ok(value)
}

fn quote(value: &str) -> io::Result<String> {
    safe_value(value)?;
    Ok(format!("\"{value}\""))
}

fn role_property(role: &Role) -> &'static str {
    match role {
        Role::Keyboard => "ID_INPUT_KEYBOARD",
        Role::Mouse => "ID_INPUT_MOUSE",
    }
}

pub fn input_rule(target: &InputRuleTarget) -> io::Result<String> {
    let name = quote(&target.name)?;
    let bus = format!("{:04x}", target.bus);
    let vendor = format!("{:04x}", target.vendor);
    let product = format!("{:04x}", target.product);
    let role = format!("ENV{{{}}}==\"1\"", role_property(&target.role));
    let common = format!("SUBSYSTEM==\"input\", KERNEL==\"event*\", {role}, ATTRS{{name}}=={name}");
    let selector = match &target.selector {
        IdentitySelector::Location(path) => format!(
            "ENV{{ID_BUS}}==\"usb\", ENV{{ID_VENDOR_ID}}==\"{vendor}\", ENV{{ID_MODEL_ID}}==\"{product}\", ENV{{ID_PATH}}=={}",
            quote(path)?
        ),
        IdentitySelector::Serial(serial) if target.bus == 5 => format!(
            "ATTRS{{id/bustype}}==\"{bus}\", ATTRS{{id/vendor}}==\"{vendor}\", ATTRS{{id/product}}==\"{product}\", ATTRS{{uniq}}=={}",
            quote(serial)?
        ),
        IdentitySelector::Serial(serial) => format!(
            "ENV{{ID_BUS}}==\"usb\", ENV{{ID_VENDOR_ID}}==\"{vendor}\", ENV{{ID_MODEL_ID}}==\"{product}\", ENV{{ID_SERIAL_SHORT}}=={}",
            quote(serial)?
        ),
        IdentitySelector::Bluetooth(address) => format!(
            "ATTRS{{id/bustype}}==\"{bus}\", ATTRS{{id/vendor}}==\"{vendor}\", ATTRS{{id/product}}==\"{product}\", ATTRS{{uniq}}=={}",
            quote(address)?
        ),
    };
    Ok(format!(
        "{common}, {selector}, GROUP=\"{GROUP}\", MODE=\"0660\""
    ))
}

fn hid_id(bus: u16, vendor: u16, product: u16) -> String {
    format!("{bus:04x}:{vendor:08X}:{product:08X}")
}

pub fn hid_rules(target: &HidRuleTarget) -> io::Result<Vec<String>> {
    let hid = hid_id(target.bus, target.vendor, target.product);
    let kernel = format!(
        "{:04x}:{:04X}:{:04X}.*",
        target.bus, target.vendor, target.product
    );
    let mut result = vec![format!(
        "SUBSYSTEM==\"hidraw\", KERNEL==\"hidraw*\", SUBSYSTEMS==\"hid\", KERNELS==\"{kernel}\", IMPORT{{program}}=\"/bin/cat /sys%p/device/uevent\""
    )];
    if let Some(uniq) = &target.hid_uniq {
        let interface = target
            .interface_number
            .as_ref()
            .map(|number| {
                quote(number).map(|quoted| format!(", ATTRS{{bInterfaceNumber}}=={quoted}"))
            })
            .transpose()?
            .unwrap_or_default();
        result.push(format!(
            "SUBSYSTEM==\"hidraw\", KERNEL==\"hidraw*\", ENV{{HID_ID}}=={}, ENV{{HID_UNIQ}}=={}{interface}, GROUP=\"{GROUP}\", MODE=\"0660\"",
            quote(&hid)?,
            quote(uniq)?
        ));
    } else if let Some(phys) = &target.hid_phys {
        let interface = target
            .interface_number
            .as_ref()
            .map(|number| {
                quote(number).map(|quoted| format!(", ATTRS{{bInterfaceNumber}}=={quoted}"))
            })
            .transpose()?
            .unwrap_or_default();
        result.push(format!(
            "SUBSYSTEM==\"hidraw\", KERNEL==\"hidraw*\", ENV{{HID_ID}}=={}, ENV{{HID_PHYS}}=={}{interface}, GROUP=\"{GROUP}\", MODE=\"0660\"",
            quote(&hid)?,
            quote(phys)?
        ));
    } else {
        return Err(io::Error::other(
            "verified remote HID identity is insufficient",
        ));
    }
    Ok(result)
}

pub fn render_rules(plans: &[DeviceRulePlan]) -> io::Result<String> {
    let mut ids = BTreeSet::new();
    let mut out = String::from(
        "# Afsun-managed device access. Edit through `afsun permissions`; do not add wildcards.\n",
    );
    out.push_str(RULE_MARKER);
    out.push('\n');
    out.push_str(
        "# Read access is limited to selected verified input functions; uinput injects input.\n",
    );
    for plan in plans {
        if !ids.insert(&plan.id) {
            return Err(io::Error::other("duplicate selected device"));
        }
        safe_value(&plan.id)?;
        safe_value(&plan.name)?;
        append_device_rules(&mut out, plan)?;
    }
    out.push_str("\n# Afsun synthetic virtual input device.\nKERNEL==\"uinput\", GROUP=\"afsun-input\", MODE=\"0660\"\n");
    Ok(out)
}

fn append_device_rules(out: &mut String, plan: &DeviceRulePlan) -> io::Result<()> {
    writeln!(
        out,
        "\n# AFSUN-DEVICE {} · {} · {}",
        plan.id, plan.name, plan.driver
    )
    .unwrap();
    for target in &plan.input {
        writeln!(out, "{}", input_rule(target)?).unwrap();
    }
    if let Some(hid) = &plan.hid {
        for rule in hid_rules(hid)? {
            writeln!(out, "{rule}").unwrap();
        }
    }
    Ok(())
}

pub fn merge_rules(existing: Option<&str>, additions: &[DeviceRulePlan]) -> io::Result<String> {
    let Some(existing) = existing else {
        return render_rules(additions);
    };
    if !existing.lines().any(|line| line.trim() == RULE_MARKER) {
        return Err(io::Error::other(
            "the Afsun-managed rules path contains administrator content without the Afsun marker; refusing to replace it",
        ));
    }
    let present: BTreeSet<_> = existing
        .lines()
        .filter_map(|line| line.strip_prefix("# AFSUN-DEVICE "))
        .filter_map(|line| line.split_whitespace().next())
        .collect();
    let mut additions_text = String::new();
    for plan in additions {
        if present.contains(plan.id.as_str()) {
            continue;
        }
        safe_value(&plan.id)?;
        safe_value(&plan.name)?;
        append_device_rules(&mut additions_text, plan)?;
    }
    let trimmed = existing.trim_end();
    let global_marker = "# Afsun synthetic virtual input device.";
    let mut out = if additions_text.is_empty() {
        trimmed.to_owned()
    } else if let Some(position) = trimmed.find(global_marker) {
        let line_start = trimmed[..position]
            .rfind('\n')
            .map_or(0, |offset| offset + 1);
        let before = trimmed[..line_start].trim_end();
        let after = trimmed[line_start..].trim_start();
        format!("{before}\n{}\n{after}", additions_text.trim_end())
    } else {
        format!("{trimmed}\n{}", additions_text.trim_end())
    };
    if !out.contains("KERNEL==\"uinput\"") {
        out.push_str("\n\n# Afsun synthetic virtual input device.\nKERNEL==\"uinput\", GROUP=\"afsun-input\", MODE=\"0660\"");
    }
    Ok(format!("{}\n", out.trim_end()))
}

fn managed_rule_ids(contents: &str) -> BTreeSet<String> {
    contents
        .lines()
        .filter_map(|line| line.strip_prefix("# AFSUN-DEVICE "))
        .filter_map(|line| line.split_whitespace().next())
        .map(str::to_owned)
        .collect()
}

fn validate_removed_sections(contents: &str, removed: &BTreeSet<String>) -> io::Result<()> {
    let remaining = managed_rule_ids(contents);
    if let Some(id) = removed.iter().find(|id| remaining.contains(*id)) {
        return Err(io::Error::other(format!(
            "refusing to report removal: device `{id}` is still present in the desired Afsun rules"
        )));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RuleSection {
    id: String,
    name: String,
}

fn rule_sections(contents: &str) -> io::Result<Vec<RuleSection>> {
    if !contents.lines().any(|line| line.trim() == RULE_MARKER) {
        return Err(io::Error::other("not an Afsun-managed rule file"));
    }
    let mut sections = Vec::new();
    for line in contents.lines() {
        let Some(header) = line.strip_prefix("# AFSUN-DEVICE ") else {
            continue;
        };
        let (id, rest) = header.split_once(" · ").ok_or_else(|| {
            io::Error::other("malformed Afsun device section; refusing to alter permissions")
        })?;
        let (name, _) = rest.split_once(" · ").ok_or_else(|| {
            io::Error::other("malformed Afsun device section; refusing to alter permissions")
        })?;
        if id.is_empty()
            || name.is_empty()
            || sections
                .iter()
                .any(|section: &RuleSection| section.id == id)
        {
            return Err(io::Error::other(
                "duplicate or incomplete Afsun device section; refusing to alter permissions",
            ));
        }
        sections.push(RuleSection {
            id: id.to_owned(),
            name: name.to_owned(),
        });
    }
    Ok(sections)
}

/// Remove only selected device blocks. Global comments and the uinput rule
/// remain unless the caller explicitly requests removal of the whole file.
fn without_device_sections(contents: &str, remove: &BTreeSet<String>) -> io::Result<String> {
    let sections = rule_sections(contents)?;
    let present: BTreeSet<_> = sections.iter().map(|section| section.id.clone()).collect();
    if let Some(missing) = remove.iter().find(|id| !present.contains(*id)) {
        return Err(io::Error::other(format!(
            "device `{missing}` has no Afsun permission section"
        )));
    }
    let lines: Vec<_> = contents.lines().collect();
    if !lines.iter().any(|line| line.starts_with("# AFSUN-DEVICE ")) {
        return Err(io::Error::other("Afsun rule file has no device sections"));
    }
    let mut output = String::new();
    let mut index = 0;
    while index < lines.len() {
        if let Some(header) = lines[index].strip_prefix("# AFSUN-DEVICE ") {
            let id = header.split_whitespace().next().unwrap_or_default();
            let end = (index + 1..lines.len())
                .find(|next| {
                    lines[*next].starts_with("# AFSUN-DEVICE ")
                        || *lines.get(*next).unwrap_or(&"")
                            == "# Afsun synthetic virtual input device."
                })
                .unwrap_or(lines.len());
            if !remove.contains(id) {
                output.push_str(&lines[index..end].join("\n"));
                output.push('\n');
            }
            index = end;
        } else {
            output.push_str(lines[index]);
            output.push('\n');
            index += 1;
        }
    }
    if !output.lines().any(|line| line.trim() == RULE_MARKER) {
        return Err(io::Error::other(
            "Afsun marker was lost while editing rules",
        ));
    }
    Ok(output)
}

fn current_managed_plans(contents: &str) -> io::Result<Vec<DeviceRulePlan>> {
    let ids = managed_rule_ids(contents);
    Ok(selectable()?
        .into_iter()
        .filter(|item| ids.contains(&item.plan.id))
        .map(|item| item.plan)
        .collect())
}

fn parse_properties(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect()
}

fn properties(node: &Path) -> io::Result<BTreeMap<String, String>> {
    let output = Command::new(udevadm_path()?)
        .args(["info", "--query=property", "--name"])
        .arg(node)
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "udevadm could not inspect {}",
            node.display()
        )));
    }
    Ok(parse_properties(&String::from_utf8_lossy(&output.stdout)))
}

fn identity_selector(device: &Device, interface: &Interface) -> io::Result<IdentitySelector> {
    let candidate = match &device.identification {
        Identification::Candidate(candidate) => candidate,
        Identification::Ambiguous => return Err(io::Error::other("ambiguous device identity")),
    };
    match &candidate.evidence {
        Evidence::Location(path) => {
            if device.identity.bus != Some(3) || !inventory::usable_location(path) {
                return Err(io::Error::other("verified USB location is unavailable"));
            }
            let props = properties(&interface.node)?;
            let id_path = props.get("ID_PATH").ok_or_else(|| {
                io::Error::other("udev did not provide an ID_PATH for this interface")
            })?;
            if props.get("ID_BUS").map(String::as_str) != Some("usb")
                || props.get("ID_VENDOR_ID").map(String::as_str)
                    != Some(&format!("{:04x}", candidate.vendor))
                || props.get("ID_MODEL_ID").map(String::as_str)
                    != Some(&format!("{:04x}", candidate.product))
            {
                return Err(io::Error::other(
                    "udev properties do not match verified USB identity",
                ));
            }
            Ok(IdentitySelector::Location(safe_value(id_path)?.to_owned()))
        }
        Evidence::BluetoothObservation(address) => {
            let uniq = fs::read_to_string(interface.sysfs.join("uniq"))?
                .trim()
                .to_owned();
            if candidate.bus != 5
                || !inventory::reliable_serial(address)
                || !uniq.eq_ignore_ascii_case(address)
            {
                return Err(io::Error::other(
                    "Bluetooth input unique identifier is missing or conflicting",
                ));
            }
            Ok(IdentitySelector::Bluetooth(uniq))
        }
        Evidence::Serial(serial) => {
            if !inventory::reliable_serial(serial) {
                return Err(io::Error::other("hardware serial is not reliable"));
            }
            let uniq = fs::read_to_string(interface.sysfs.join("uniq"))
                .unwrap_or_default()
                .trim()
                .to_owned();
            if inventory::reliable_serial(&uniq) && uniq == *serial {
                return Ok(IdentitySelector::Serial(uniq));
            }
            let props = properties(&interface.node)?;
            if props
                .get("ID_SERIAL_SHORT")
                .is_some_and(|value| value == serial)
            {
                return Ok(IdentitySelector::Serial(serial.clone()));
            }
            Err(io::Error::other(
                "the verified serial is not exposed as a stable evdev udev property; refusing location fallback",
            ))
        }
    }
}

fn parse_hid_uevent(parent: &Path) -> io::Result<BTreeMap<String, String>> {
    let text = fs::read_to_string(parent.join("uevent"))?;
    Ok(parse_properties(&text))
}

fn target_for_device(
    device: &Device,
    remote_mode: afsun::devices::RemoteMode,
) -> io::Result<DeviceRulePlan> {
    let id =
        afsun::devices::id(device).ok_or_else(|| io::Error::other("identity is incomplete"))?;
    let driver = hardware::driver(device)?;
    let (interfaces, remote_hid_node, interface_number): (
        Vec<&Interface>,
        Option<PathBuf>,
        Option<String>,
    ) = match driver {
        RemoteDriver::ID | RemoteDriver::BLUETOOTH_ID => {
            let (event, hid, interface_number) = match remote_mode {
                afsun::devices::RemoteMode::StandardHid => {
                    let (event, hid) = RemoteDriver::managed_interface(device)?;
                    (event, Some(hid), None)
                }
                afsun::devices::RemoteMode::Vendor if device.identity.bus == Some(3) => {
                    let (node, number) = hardware::vendor::verified_usb_vendor_interface(device)?;
                    (
                        RemoteDriver::managed_interface(device)?.0,
                        Some(node),
                        Some(number),
                    )
                }
                afsun::devices::RemoteMode::Vendor if device.identity.bus == Some(5) => {
                    (RemoteDriver::bluetooth_keyboard_node(device)?, None, None)
                }
                afsun::devices::RemoteMode::Vendor => {
                    return Err(io::Error::other(
                        "Vendor Mode is verified only for ACK05 USB and Bluetooth",
                    ));
                }
            };
            let interface = device
                .interfaces
                .iter()
                .find(|interface| interface.node == event)
                .ok_or_else(|| {
                    io::Error::other("verified remote keyboard interface disappeared")
                })?;
            (vec![interface], hid, interface_number)
        }
        hardware::keyboard::Keyboard::ID => {
            (
                vec![hardware::keyboard::interface(device)?.ok_or_else(|| {
                    io::Error::other("keyboard interface is not safely isolatable")
                })?],
                None,
                None,
            )
        }
        hardware::mouse::Mouse::ID => (
            vec![
                hardware::mouse::interface(device)?
                    .ok_or_else(|| io::Error::other("mouse interface is not safely isolatable"))?,
            ],
            None,
            None,
        ),
        _ => return Err(io::Error::other("unsupported driver")),
    };
    let role = if driver == hardware::mouse::Mouse::ID {
        Role::Mouse
    } else {
        Role::Keyboard
    };
    let mut input = Vec::new();
    let mut trigger_paths = Vec::new();
    for interface in interfaces {
        let selector = identity_selector(device, interface)?;
        let props = properties(&interface.node)?;
        let role_property = role_property(&role);
        if props.get(role_property).map(String::as_str) != Some("1") {
            return Err(io::Error::other(format!(
                "udev did not verify {role_property} on {}",
                interface.node.display()
            )));
        }
        let name = interface
            .name
            .as_ref()
            .ok_or_else(|| io::Error::other("input interface name is unavailable"))?;
        input.push(InputRuleTarget {
            name: name.clone(),
            node: interface.node.clone(),
            bus: interface
                .identity
                .bus
                .ok_or_else(|| io::Error::other("input bus is unavailable"))?,
            vendor: interface
                .identity
                .vendor
                .ok_or_else(|| io::Error::other("input vendor is unavailable"))?,
            product: interface
                .identity
                .product
                .ok_or_else(|| io::Error::other("input product is unavailable"))?,
            role: role.clone(),
            selector,
        });
        let event_sys = event_sys_path(&interface.node, &interface.sysfs)?;
        trigger_paths.push(event_sys);
    }
    let hid = if let Some(hid_node) = remote_hid_node {
        let hidraw_path = hidraw_sys_path(&hid_node)?;
        let parent = hid_interface_parent(&hidraw_path)?;
        let data = parse_hid_uevent(parent)?;
        let bus = device
            .identity
            .bus
            .ok_or_else(|| io::Error::other("remote HID bus unavailable"))?;
        let vendor = device
            .identity
            .vendor
            .ok_or_else(|| io::Error::other("remote HID vendor unavailable"))?;
        let product = device
            .identity
            .product
            .ok_or_else(|| io::Error::other("remote HID product unavailable"))?;
        let observed_id = data
            .get("HID_ID")
            .ok_or_else(|| io::Error::other("HID_ID is unavailable"))?;
        if !observed_id.eq_ignore_ascii_case(&hid_id(bus, vendor, product)) {
            return Err(io::Error::other(
                "HID parent does not match the verified device model",
            ));
        }
        let candidate = device
            .identity
            .candidate()
            .ok_or_else(|| io::Error::other("identity incomplete"))?;
        let (hid_phys, hid_uniq) = match candidate.evidence {
            Evidence::Location(_) => {
                let phys = data
                    .get("HID_PHYS")
                    .ok_or_else(|| io::Error::other("HID_PHYS is unavailable"))?;
                let base = device
                    .identity
                    .physical_path
                    .as_deref()
                    .ok_or_else(|| io::Error::other("physical path unavailable"))?;
                if !(phys == base
                    || phys
                        .strip_prefix(base)
                        .is_some_and(|suffix| suffix.starts_with('/')))
                {
                    return Err(io::Error::other(
                        "HID physical path conflicts with enrolled location",
                    ));
                }
                (Some(phys.clone()), None)
            }
            Evidence::Serial(serial) | Evidence::BluetoothObservation(serial) => {
                let uniq = data
                    .get("HID_UNIQ")
                    .filter(|value| {
                        inventory::reliable_serial(value) && value.eq_ignore_ascii_case(&serial)
                    })
                    .ok_or_else(|| {
                        io::Error::other(
                            "HID_UNIQ is missing or conflicts with the verified serial",
                        )
                    })?;
                (None, Some(uniq.clone()))
            }
        };
        trigger_paths.push(hidraw_path);
        Some(HidRuleTarget {
            bus,
            vendor,
            product,
            hid_phys,
            hid_uniq,
            interface_number,
        })
    } else {
        None
    };
    Ok(DeviceRulePlan {
        id,
        name: afsun::devices::name(device),
        driver: driver.to_owned(),
        input,
        hid,
        trigger_paths,
    })
}

fn event_sys_path(node: &Path, expected_input: &Path) -> io::Result<PathBuf> {
    let name = node
        .file_name()
        .ok_or_else(|| io::Error::other("invalid event node name"))?;
    if !name.to_string_lossy().starts_with("event") {
        return Err(io::Error::other("selected node is not an evdev event"));
    }
    let path = Path::new("/sys/class/input").join(name).canonicalize()?;
    if !path.starts_with("/sys/devices/") || path.parent() != Some(expected_input) {
        return Err(io::Error::other(
            "event sysfs ancestry changed during permission planning",
        ));
    }
    Ok(path)
}

fn hidraw_sys_path(node: &Path) -> io::Result<PathBuf> {
    let name = node
        .file_name()
        .ok_or_else(|| io::Error::other("invalid hidraw node name"))?;
    if !name.to_string_lossy().starts_with("hidraw") {
        return Err(io::Error::other("selected node is not hidraw"));
    }
    let path = Path::new("/sys/class/hidraw").join(name).canonicalize()?;
    if !path.starts_with("/sys/devices/") {
        return Err(io::Error::other(
            "hidraw sysfs ancestry is outside /sys/devices",
        ));
    }
    Ok(path)
}

fn hid_interface_parent(hidraw: &Path) -> io::Result<&Path> {
    let hidraw_directory = hidraw
        .parent()
        .filter(|parent| parent.file_name().is_some_and(|name| name == "hidraw"))
        .ok_or_else(|| io::Error::other("hidraw node is not beneath a verified HID interface"))?;
    hidraw_directory
        .parent()
        .ok_or_else(|| io::Error::other("HID interface parent is unavailable"))
}

pub fn selectable() -> io::Result<Vec<Selectable>> {
    let inventory = inventory::scan()?;
    let config_path = crate::cli::path().map_err(|error| io::Error::other(error.to_string()))?;
    let saved = if config_path.exists() {
        Some(afsun::config::Config::load(&config_path).map_err(|error| {
            io::Error::other(format!("cannot read saved driver modes: {error}"))
        })?)
    } else {
        None
    };
    let mut result = Vec::new();
    for device in &inventory.devices {
        let id = afsun::devices::id(device);
        let mode = saved
            .as_ref()
            .and_then(|cfg| cfg.devices.as_ref())
            .and_then(|devices| {
                devices
                    .iter()
                    .find(|saved| Some(saved.id.as_str()) == id.as_deref())
            })
            .map_or(afsun::devices::RemoteMode::StandardHid, |saved| {
                saved.remote_mode
            });
        if let Ok(plan) = target_for_device(device, mode) {
            let remote_mode = matches!(
                plan.driver.as_str(),
                RemoteDriver::ID | RemoteDriver::BLUETOOTH_ID
            )
            .then_some(mode);
            let input_readable = plan
                .input
                .iter()
                .all(|target| access(&target.node, libc::R_OK));
            let hid_needs_write = hid_write_required(&plan);
            let hid_readable = plan.hid.is_none()
                || plan
                    .trigger_paths
                    .iter()
                    .filter(|path| {
                        path.file_name()
                            .is_some_and(|name| name.to_string_lossy().starts_with("hidraw"))
                    })
                    .all(|path| {
                        access(
                            &Path::new("/dev").join(path.file_name().unwrap()),
                            libc::R_OK,
                        )
                    });
            let hid_writable = !hid_needs_write
                || plan
                    .trigger_paths
                    .iter()
                    .filter(|path| {
                        path.file_name()
                            .is_some_and(|name| name.to_string_lossy().starts_with("hidraw"))
                    })
                    .all(|path| {
                        access(
                            &Path::new("/dev").join(path.file_name().unwrap()),
                            libc::W_OK,
                        )
                    });
            let caps = device
                .interfaces
                .iter()
                .map(|interface| {
                    let mut parts = Vec::new();
                    if let Some(keys) = &interface.capabilities.keys_and_buttons {
                        parts.push(format!("{} key/button codes", keys.len()));
                    } else {
                        parts.push("control capabilities unknown".into());
                    }
                    if let Some(wheels) = interface.capabilities.wheels() {
                        if wheels.contains(&inventory::Control::Wheel) {
                            parts.push("vertical wheel".into());
                        }
                        if wheels.contains(&inventory::Control::HorizontalWheel) {
                            parts.push("horizontal wheel".into());
                        }
                    }
                    parts.join(", ")
                })
                .collect::<Vec<_>>()
                .join("; ");
            let caps = if let Some(remote_mode) = remote_mode {
                format!("{}; {caps}", afsun::devices::remote_controls(remote_mode))
            } else {
                caps
            };
            result.push(Selectable {
                plan,
                remote_mode,
                input_readable,
                hid_readable,
                hid_writable,
                hid_write_required: hid_needs_write,
                capabilities: caps,
            });
        }
    }
    result.sort_by(|a, b| {
        a.plan
            .name
            .cmp(&b.plan.name)
            .then(a.plan.id.cmp(&b.plan.id))
    });
    Ok(result)
}

fn hid_write_required(plan: &DeviceRulePlan) -> bool {
    plan.hid
        .as_ref()
        .is_some_and(|hid| hid.interface_number.is_some())
}

fn access(path: &Path, mode: i32) -> bool {
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: path is a NUL-terminated string; access does not open the target.
    unsafe { libc::access(path.as_ptr(), mode) == 0 }
}

fn managed_file(path: &Path) -> io::Result<Option<String>> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
        Ok(meta) if !meta.file_type().is_file() || meta.uid() != 0 || meta.mode() & 0o022 != 0 => {
            Err(io::Error::other(
                "managed udev path is not a root-owned regular file with safe permissions",
            ))
        }
        Ok(_) => {
            let text = fs::read_to_string(path)?;
            if !text.lines().any(|line| line.trim() == RULE_MARKER) {
                return Err(io::Error::other(
                    "managed udev path is administrator-owned content; refusing to replace it",
                ));
            }
            Ok(Some(text))
        }
    }
}

pub fn parse_selection(text: &str, count: usize) -> io::Result<Option<Vec<usize>>> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("q") || text.eq_ignore_ascii_case("cancel") {
        return Ok(None);
    }
    if count == 0 {
        return Err(io::Error::other("no eligible devices are available"));
    }
    if text.eq_ignore_ascii_case("all") {
        return Ok(Some((0..count).collect()));
    }
    let mut selected = BTreeSet::new();
    for part in text.split(',') {
        let index = part.trim().parse::<usize>().map_err(|_| {
            io::Error::other("enter a comma-separated list of displayed numbers, `all`, or `q`")
        })?;
        if index == 0 || index > count {
            return Err(io::Error::other(
                "selection number is outside the displayed list",
            ));
        }
        selected.insert(index - 1);
    }
    if selected.is_empty() {
        return Err(io::Error::other(
            "select at least one device or enter q to cancel",
        ));
    }
    Ok(Some(selected.into_iter().collect()))
}

fn read_line(prompt: &str) -> io::Result<String> {
    print!("{prompt}");
    io::stdout().flush()?;
    let mut line = String::new();
    if io::stdin().read_line(&mut line)? == 0 {
        return Ok("q".into());
    }
    Ok(line.trim().to_owned())
}

fn confirm(prompt: &str) -> io::Result<bool> {
    let answer = read_line(&format!("{prompt} [y/N] "))?;
    Ok(matches!(answer.to_ascii_lowercase().as_str(), "y" | "yes"))
}

fn configured_ids(config_path: &Path) -> io::Result<BTreeSet<String>> {
    if !config_path.exists() {
        return Ok(BTreeSet::new());
    }
    let config = afsun::config::Config::load(config_path).map_err(|error| {
        io::Error::other(format!("cannot inspect saved device selections: {error}"))
    })?;
    Ok(config
        .devices
        .unwrap_or_default()
        .into_iter()
        .map(|device| device.id)
        .collect())
}

fn display_plan(selectables: &[Selectable], enrolled: &BTreeSet<String>) {
    println!("Verified device functions (permission access only; selection does not enroll):");
    for (index, item) in selectables.iter().enumerate() {
        let transport = match item.plan.input.first().map(|input| input.bus) {
            Some(3) => "USB",
            Some(5) => "Bluetooth",
            _ => "Unknown transport",
        };
        let identity = match item.plan.input.first().map(|input| &input.selector) {
            Some(IdentitySelector::Serial(_)) => "serial verified",
            Some(IdentitySelector::Bluetooth(_)) => "Bluetooth ID verified",
            Some(IdentitySelector::Location(_)) => "USB port-bound model match",
            None => "identity unavailable",
        };
        let role = match item.plan.driver.as_str() {
            "usb-keyboard" => "keyboard",
            "usb-mouse" => "mouse",
            "remote-usb" | "bluetooth-28bd-0202" => "shortcut remote",
            "receiver-keyboard" => "receiver keyboard",
            "receiver-mouse" => "receiver mouse",
            _ => "input function",
        };
        let mode = match item.remote_mode {
            Some(afsun::devices::RemoteMode::StandardHid) => " · Standard HID".to_owned(),
            Some(afsun::devices::RemoteMode::Vendor) => item
                .plan
                .hid
                .as_ref()
                .and_then(|hid| hid.interface_number.as_deref())
                .map_or_else(
                    || " · Vendor Mode".to_owned(),
                    |number| format!(" · Vendor Mode USB interface {number}"),
                ),
            None => String::new(),
        };
        println!(
            "  {}. {} · {} {role}{mode} · connected · {} · input {} · HID {}{} · {}",
            index + 1,
            item.plan.name,
            transport,
            identity,
            if item.input_readable {
                "readable"
            } else {
                "read unavailable"
            },
            if item.plan.hid.is_none() {
                "not needed"
            } else if item.hid_readable {
                "readable"
            } else {
                "read unavailable"
            },
            if item.plan.hid.is_some() && item.hid_write_required {
                if item.hid_writable {
                    "/ writable"
                } else {
                    "/ write unavailable"
                }
            } else {
                ""
            },
            if enrolled.contains(&item.plan.id) {
                "already enrolled"
            } else {
                "not enrolled"
            },
        );
        if !item.capabilities.is_empty() {
            println!("     Controls: {}", item.capabilities);
        }
    }
}

fn display_admin_plan(plans: &[DeviceRulePlan]) -> io::Result<()> {
    let status = group_info();
    println!("\nAdministrative changes after confirmation:");
    if status.gid.is_none() {
        println!("  · Create the dedicated system group `{GROUP}`.");
    } else {
        println!("  · Keep the existing `{GROUP}` group.");
    }
    if status.active {
        println!("  · Keep the current account's active group membership.");
    } else if status.listed {
        println!("  · Keep the existing membership; log out and back in to activate it.");
    } else {
        let username = current_username()
            .ok_or_else(|| io::Error::other("cannot identify the invoking non-root user"))?;
        println!("  · Add the current account `{username}` to `{GROUP}` (a new login is needed).");
    }
    println!("  · Atomically publish only {RULE_PATH}, then reload udev.");
    for plan in plans {
        println!(
            "  · Refresh {} current kernel interface(s) for {} after reload.",
            plan.trigger_paths.len(),
            plan.name
        );
    }
    println!("  · Keep other rule files, group memberships and device state unchanged.");
    Ok(())
}

fn enroll_selected_devices(plans: &[DeviceRulePlan], config_path: &Path) -> io::Result<()> {
    let enrolled = configured_ids(config_path)?;
    let candidates: Vec<_> = plans
        .iter()
        .filter(|plan| !enrolled.contains(&plan.id))
        .collect();
    for plan in plans.iter().filter(|plan| enrolled.contains(&plan.id)) {
        println!(
            "{}: already enrolled; its saved enabled/disabled state was preserved.",
            plan.name
        );
    }
    if candidates.is_empty() {
        println!(
            "Selected device functions were already enrolled; no enrollment change was needed."
        );
        return Ok(());
    }
    println!(
        "\nPermission setup does not enroll devices. The following new selections can be saved as enabled managed devices. This may start sessions if a daemon is already running:"
    );
    for plan in &candidates {
        println!("  · {}", plan.name);
    }
    if !confirm("Enable all listed new device functions in Afsun now?")? {
        println!("No devices enrolled. You can enable them later with `afsun devices enable ID`.");
        return Ok(());
    }
    for plan in candidates {
        let location = plan
            .input
            .first()
            .is_some_and(|target| matches!(target.selector, IdentitySelector::Location(_)));
        let args = if location {
            println!("{}: {}", plan.name, afsun::devices::LOCATION_WARNING);
            if !confirm("Accept location-based management for this device?")? {
                println!("Skipped {}; it remains unenrolled.", plan.name);
                continue;
            }
            vec!["enable", plan.id.as_str(), "--allow-location-identity"]
        } else {
            vec!["enable", plan.id.as_str()]
        };
        match crate::daemon::device_command(config_path, &args) {
            Ok(message) => println!("{}: {message}", plan.name),
            Err(error) => println!("{}: enrollment failed: {error}", plan.name),
        }
    }
    Ok(())
}

fn selected_plans(
    selectables: &[Selectable],
    enrolled: &BTreeSet<String>,
) -> io::Result<Option<Vec<DeviceRulePlan>>> {
    display_plan(selectables, enrolled);
    if selectables.is_empty() {
        println!(
            "No supported, unambiguous devices can be safely selected. No permissions changed."
        );
        return Ok(None);
    }
    loop {
        let answer =
            read_line("Select devices by number (comma-separated), `all`, or q to cancel: ")?;
        match parse_selection(&answer, selectables.len()) {
            Ok(Some(indices)) => {
                return Ok(Some(
                    indices
                        .into_iter()
                        .map(|i| selectables[i].plan.clone())
                        .collect(),
                ));
            }
            Ok(None) => return Ok(None),
            Err(error) => println!("Selection error: {error}"),
        }
    }
}

fn plan_accessible(plan: &DeviceRulePlan) -> bool {
    plan.input
        .iter()
        .all(|target| access(&target.node, libc::R_OK))
        && (plan.hid.is_none()
            || plan
                .trigger_paths
                .iter()
                .filter(|path| {
                    path.file_name()
                        .is_some_and(|name| name.to_string_lossy().starts_with("hidraw"))
                })
                .all(|path| {
                    path.file_name()
                        .is_some_and(|name| access(&Path::new("/dev").join(name), libc::R_OK))
                }))
}

fn plan_is_satisfied(existing: Option<&str>, proposed: &str, plans: &[DeviceRulePlan]) -> bool {
    existing == Some(proposed)
        && group_info().active
        && access(Path::new("/dev/uinput"), libc::R_OK | libc::W_OK)
        && plans.iter().all(plan_accessible)
}

fn daemon_is_active() -> io::Result<bool> {
    let path =
        crate::daemon::socket_location().map_err(|error| io::Error::other(error.to_string()))?;
    match UnixStream::connect(path) {
        Ok(_) => Ok(true),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            Ok(false)
        }
        Err(error) => Err(io::Error::other(format!(
            "cannot verify daemon state before permission removal: {error}"
        ))),
    }
}

fn report_effective_access(ids: &BTreeSet<String>) -> io::Result<()> {
    let live: BTreeMap<_, _> = selectable()?
        .into_iter()
        .map(|item| (item.plan.id.clone(), item))
        .collect();
    println!("\nEffective access after rule update (measured for this login):");
    for id in ids {
        match live.get(id) {
            Some(item) => {
                let input = effective_access_label(Some(item.input_readable));
                let hid = if item.plan.hid.is_none() {
                    "HID not required".to_owned()
                } else if item.hid_write_required {
                    format!(
                        "HID {}read, {}write",
                        if item.hid_readable {
                            ""
                        } else {
                            "unavailable "
                        },
                        if item.hid_writable {
                            ""
                        } else {
                            "unavailable "
                        }
                    )
                } else {
                    format!("HID {}", effective_access_label(Some(item.hid_readable)))
                };
                println!("  · {}: input {input}; {hid}", item.plan.name);
                if item.input_readable
                    || (item.plan.hid.is_some() && (item.hid_readable || item.hid_writable))
                {
                    println!(
                        "    Rule removal did not revoke all access. Another rule, ACL, active group membership, or the current node permissions may still grant it; inspect `afsun permissions status` and administrator rules. Do not chmod device nodes manually."
                    );
                }
            }
            None => println!("  · {id}: {}.", effective_access_label(None)),
        }
    }
    let uinput = access(Path::new("/dev/uinput"), libc::R_OK | libc::W_OK);
    println!(
        "  · /dev/uinput: {}",
        if uinput {
            "read/write remains available; other rules, group membership, ACL, or current node permissions may still grant it"
        } else {
            "read/write unavailable to this login"
        }
    );
    println!(
        "A udev rule update cannot safely reset permissions owned by another policy. If access remains, review its source and reconnect only the affected device after stopping Afsun; log out/in only if group membership was changed separately."
    );
    Ok(())
}

fn effective_access_label(accessible: Option<bool>) -> &'static str {
    match accessible {
        Some(true) => "still readable",
        Some(false) => "not readable to this login",
        None => "disconnected or unverified; effective access cannot be checked",
    }
}

#[derive(Clone, Copy)]
struct GroupStatus {
    gid: Option<u32>,
    listed: bool,
    active: bool,
}

fn group_info() -> GroupStatus {
    let Ok(contents) = fs::read_to_string("/etc/group") else {
        return GroupStatus {
            gid: None,
            listed: false,
            active: false,
        };
    };
    for line in contents.lines() {
        let fields: Vec<_> = line.split(':').collect();
        if fields.len() != 4 || fields[0] != GROUP {
            continue;
        }
        let gid = fields[2].parse::<u32>().ok();
        let username = current_username();
        let listed = username
            .as_deref()
            .is_some_and(|name| fields[3].split(',').any(|member| member == name));
        let primary = gid.is_some_and(|gid| unsafe { libc::getegid() == gid });
        let active = gid.is_some_and(|gid| current_groups().contains(&gid)) || primary;
        return GroupStatus {
            gid,
            listed,
            active,
        };
    }
    GroupStatus {
        gid: None,
        listed: false,
        active: false,
    }
}

pub fn doctor_group_summary() -> String {
    let status = group_info();
    format!(
        "{} · {}",
        if status.gid.is_some() {
            "present"
        } else {
            "missing"
        },
        if status.active {
            "active in this login"
        } else if status.listed {
            "membership listed; log out and back in"
        } else {
            "not a member"
        }
    )
}

pub fn doctor_rule_summary() -> String {
    match managed_file(Path::new(RULE_PATH)) {
        Ok(Some(_)) => format!("{RULE_PATH} · marked Afsun file"),
        Ok(None) => format!("{RULE_PATH} · not installed"),
        Err(error) => format!("{RULE_PATH} · unsafe or unmanaged ({error})"),
    }
}

/// A concise read-only warning for the TUI dashboard. Only saved, enabled,
/// currently connected candidates are considered; unrelated devices do not
/// create a false warning for an unused configuration.
pub fn dashboard_access_warning(cfg: &afsun::config::Config) -> Option<String> {
    let enabled: BTreeSet<_> = cfg
        .devices
        .iter()
        .flatten()
        .filter(|device| device.enabled)
        .map(|device| device.id.as_str())
        .collect();
    if enabled.is_empty() {
        return None;
    }
    if !access(Path::new("/dev/uinput"), libc::R_OK | libc::W_OK) {
        return Some("/dev/uinput access unavailable".into());
    }
    match selectable() {
        Ok(items) => items.into_iter().find_map(|item| {
            if enabled.contains(item.plan.id.as_str())
                && (!item.input_readable
                    || !item.hid_readable
                    || (item.hid_write_required && !item.hid_writable))
            {
                Some(format!("{} permission unavailable", item.plan.name))
            } else {
                None
            }
        }),
        Err(error) => Some(format!("permission inventory unavailable: {error}")),
    }
}

fn current_groups() -> Vec<u32> {
    let count = unsafe { libc::getgroups(0, std::ptr::null_mut()) };
    if count <= 0 {
        return Vec::new();
    }
    let mut groups = vec![0 as libc::gid_t; count as usize];
    let read = unsafe { libc::getgroups(count, groups.as_mut_ptr()) };
    if read < 0 {
        Vec::new()
    } else {
        groups.truncate(read as usize);
        groups
    }
}

fn current_username() -> Option<String> {
    let uid = unsafe { libc::geteuid() };
    fs::read_to_string("/etc/passwd")
        .ok()?
        .lines()
        .find_map(|line| {
            let fields: Vec<_> = line.split(':').collect();
            (fields.get(2)?.parse::<u32>().ok()? == uid)
                .then(|| fields.first().copied().unwrap_or("").to_owned())
        })
        .filter(|name| {
            !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        })
}

fn sudo_path() -> io::Result<&'static str> {
    system_tool(&["/usr/bin/sudo", "/bin/sudo"]).map_err(|_| {
        io::Error::other(
            "sudo was not found as a protected system utility. Ask an administrator to install the reviewed Afsun rule file; Afsun made no changes.",
        )
    })
}

fn system_tool(candidates: &[&'static str]) -> io::Result<&'static str> {
    candidates
        .iter()
        .copied()
        .find(|path| {
            fs::metadata(path).is_ok_and(|metadata| {
                metadata.is_file()
                    && metadata.uid() == 0
                    && metadata.mode() & 0o022 == 0
                    && metadata.mode() & 0o111 != 0
            })
        })
        .ok_or_else(|| io::Error::other("a required root-owned system utility is unavailable"))
}

fn udevadm_path() -> io::Result<&'static str> {
    system_tool(&["/usr/bin/udevadm", "/bin/udevadm"])
}

fn run_sudo(args: &[&std::ffi::OsStr]) -> io::Result<()> {
    let sudo = sudo_path()?;
    let status = Command::new(sudo).arg("--").args(args).status()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "administrator command failed: sudo {}",
            args.iter()
                .map(|arg| arg.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" ")
        )));
    }
    Ok(())
}

fn run_sudo_text(args: &[&str]) -> io::Result<()> {
    let owned: Vec<_> = args.iter().map(std::ffi::OsStr::new).collect();
    run_sudo(&owned)
}

struct StagedRules {
    directory: PathBuf,
    file: PathBuf,
}
impl StagedRules {
    fn create(contents: &str) -> io::Result<Self> {
        let uid = unsafe { libc::geteuid() };
        let base = env::temp_dir();
        if !base.is_absolute() {
            return Err(io::Error::other("temporary directory must be absolute"));
        }
        let nonce = STAGE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let directory = base.join(format!(
            "afsun-permissions-{uid}-{}-{now}-{nonce}",
            std::process::id()
        ));
        fs::create_dir(&directory)?;
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))?;
        let meta = fs::symlink_metadata(&directory)?;
        if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o777 != 0o700 {
            return Err(io::Error::other("unsafe temporary staging directory"));
        }
        let file = directory.join("rules.conf");
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&file)?;
        output.write_all(contents.as_bytes())?;
        output.sync_all()?;
        Ok(Self { directory, file })
    }
}
impl Drop for StagedRules {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.file);
        let _ = fs::remove_dir(&self.directory);
    }
}

fn verify_prerequisites() -> io::Result<()> {
    let directory = Path::new("/etc/udev/rules.d");
    let meta = fs::symlink_metadata(directory).map_err(|_| io::Error::other("udev rules directory is unavailable; install a supported udev implementation before granting permissions"))?;
    if !meta.is_dir() || meta.uid() != 0 || meta.mode() & 0o022 != 0 {
        return Err(io::Error::other(
            "udev rules directory is not a root-owned protected directory",
        ));
    }
    let output = Command::new(udevadm_path()?)
        .arg("--version")
        .output()
        .map_err(|_| {
            io::Error::other("udevadm is unavailable; no fallback permission weakening is allowed")
        })?;
    if !output.status.success() {
        return Err(io::Error::other("udevadm is unavailable or not functional"));
    }
    Ok(())
}

fn install_group_and_membership() -> io::Result<bool> {
    let before = group_info();
    let mut changed_group = false;
    if before.gid.is_none() {
        let groupadd = system_tool(&["/usr/sbin/groupadd", "/sbin/groupadd"])?;
        run_sudo_text(&[groupadd, "--system", GROUP])?;
        changed_group = true;
    }
    let after_group = group_info();
    if !after_group.active && after_group.listed {
        // The group entry exists but the current process has not refreshed its
        // supplementary groups yet.
        changed_group = true;
    } else if !after_group.active {
        let username = current_username()
            .ok_or_else(|| io::Error::other("cannot identify the invoking non-root user"))?;
        let usermod = system_tool(&["/usr/sbin/usermod", "/sbin/usermod"])?;
        run_sudo_text(&[usermod, "--append", "--groups", GROUP, &username])?;
        changed_group = true;
    }
    Ok(changed_group)
}

fn trigger_paths(plans: &[DeviceRulePlan]) -> Vec<PathBuf> {
    plans
        .iter()
        .flat_map(|plan| plan.trigger_paths.iter().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn staged_rule_destination() -> String {
    let nonce = STAGE_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!(
        "/etc/udev/rules.d/.71-afsun-managed.rules.new-{}-{}-{nonce}",
        unsafe { libc::geteuid() },
        std::process::id()
    )
}

fn removal_backup_destination() -> io::Result<String> {
    let nonce = STAGE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = format!(
        "/etc/udev/rules.d/.71-afsun-managed.rules.rollback-{}-{}-{nonce}",
        unsafe { libc::geteuid() },
        std::process::id()
    );
    if Path::new(&path).exists() {
        return Err(io::Error::other(
            "permission-removal rollback path already exists; refusing to overwrite it",
        ));
    }
    Ok(path)
}

fn publish_rules_atomically(staged: &StagedRules) -> io::Result<()> {
    let temporary = staged_rule_destination();
    let install = system_tool(&["/usr/bin/install", "/bin/install"])?;
    let mv = system_tool(&["/usr/bin/mv", "/bin/mv"])?;
    let rm = system_tool(&["/usr/bin/rm", "/bin/rm"])?;
    let install_result = run_sudo(&[
        std::ffi::OsStr::new(install),
        std::ffi::OsStr::new("-o"),
        std::ffi::OsStr::new("root"),
        std::ffi::OsStr::new("-g"),
        std::ffi::OsStr::new("root"),
        std::ffi::OsStr::new("-m"),
        std::ffi::OsStr::new("0644"),
        staged.file.as_os_str(),
        std::ffi::OsStr::new(&temporary),
    ]);
    if let Err(error) = install_result {
        let _ = run_sudo_text(&[rm, "-f", "--", &temporary]);
        return Err(error);
    }
    if let Err(error) = run_sudo_text(&[mv, "-f", "--", &temporary, RULE_PATH]) {
        let _ = run_sudo_text(&[rm, "-f", "--", &temporary]);
        return Err(error);
    }
    Ok(())
}

fn validate_rule_snapshot(current: Option<&str>, expected: Option<&str>) -> io::Result<()> {
    if current != expected {
        return Err(io::Error::other(
            "the Afsun rule file changed after preview; no permission changes were made",
        ));
    }
    Ok(())
}

fn apply_rules(
    contents: &str,
    plans: &[DeviceRulePlan],
    expected: Option<&str>,
    removing: Option<&BTreeSet<String>>,
    remove_all: bool,
) -> io::Result<()> {
    verify_prerequisites()?;
    let existing = managed_file(Path::new(RULE_PATH))?;
    validate_rule_snapshot(existing.as_deref(), expected)?;
    if remove_all && existing.is_none() {
        return Err(io::Error::other(
            "there are no Afsun-managed rules to remove",
        ));
    }
    if let Some(removed) = removing {
        validate_removed_sections(contents, removed)?;
    }
    let unchanged = removing.is_none() && !remove_all && existing.as_deref() == Some(contents);
    let group = group_info();
    let permissions_already_usable =
        plans.iter().all(|plan| {
            plan.input
                .iter()
                .all(|target| access(&target.node, libc::R_OK))
                && (plan.hid.is_none()
                    || plan
                        .trigger_paths
                        .iter()
                        .filter(|path| {
                            path.file_name()
                                .is_some_and(|name| name.to_string_lossy().starts_with("hidraw"))
                        })
                        .all(|path| {
                            path.file_name().is_some_and(|name| {
                                access(&Path::new("/dev").join(name), libc::R_OK)
                            })
                        }))
        }) && access(Path::new("/dev/uinput"), libc::R_OK | libc::W_OK);
    if unchanged && group.active && permissions_already_usable {
        println!(
            "Permission plan is unchanged and selected access is already available; no privileged changes were needed."
        );
        return Ok(());
    }
    let staged = if remove_all {
        None
    } else {
        Some(StagedRules::create(contents)?)
    };
    let group_changed = if remove_all {
        false
    } else {
        install_group_and_membership()?
    };
    let udevadm = udevadm_path()?;
    let rollback = if remove_all {
        let backup = removal_backup_destination()?;
        run_sudo_text(&[
            system_tool(&["/usr/bin/mv", "/bin/mv"])?,
            "--",
            RULE_PATH,
            &backup,
        ])?;
        Some(backup)
    } else {
        publish_rules_atomically(staged.as_ref().unwrap())?;
        None
    };
    if remove_all {
        if managed_file(Path::new(RULE_PATH))?.is_some() {
            if let Some(backup) = &rollback {
                let _ = run_sudo_text(&[
                    system_tool(&["/usr/bin/mv", "/bin/mv"])?,
                    "--",
                    backup,
                    RULE_PATH,
                ]);
            }
            return Err(io::Error::other(
                "the managed rule file still exists after the requested remove-all operation",
            ));
        }
    } else {
        let written = managed_file(Path::new(RULE_PATH))?
            .ok_or_else(|| io::Error::other("managed rule file disappeared after the update"))?;
        if written != contents {
            return Err(io::Error::other(
                "installed permission rules do not match the complete requested contents",
            ));
        }
        if let Some(removed) = removing {
            validate_removed_sections(&written, removed)?;
        }
    }
    let mut refresh = trigger_paths(plans);
    if remove_all
        && let Ok(path) = Path::new("/sys/class/misc/uinput").canonicalize()
        && path.starts_with("/sys/devices/")
    {
        refresh.push(path);
    }
    let refresh_result = (|| {
        run_sudo_text(&[udevadm, "control", "--reload-rules"])?;
        for path in refresh {
            if !path.starts_with("/sys/devices/") {
                return Err(io::Error::other(
                    "refusing to trigger an unverified sysfs path",
                ));
            }
            let status = Command::new(sudo_path()?)
                .arg("--")
                .arg(udevadm)
                .args(["trigger", "--action=change"])
                .arg(path)
                .status()?;
            if !status.success() {
                return Err(io::Error::other(
                    "udevadm could not apply the rule to a selected interface",
                ));
            }
        }
        run_sudo_text(&[udevadm, "settle"])
    })();
    if let Err(error) = refresh_result {
        if let Some(backup) = rollback {
            let restore = run_sudo_text(&[
                system_tool(&["/usr/bin/mv", "/bin/mv"])?,
                "--",
                &backup,
                RULE_PATH,
            ]);
            let _ = run_sudo_text(&[udevadm, "control", "--reload-rules"]);
            let _ = run_sudo_text(&[udevadm, "settle"]);
            return Err(io::Error::other(match restore {
                Ok(()) => format!(
                    "permission refresh failed and the original rules were restored: {error}"
                ),
                Err(restore_error) => format!(
                    "permission refresh failed: {error}; automatic restoration also failed: {restore_error}; restore {backup} to {RULE_PATH} as administrator"
                ),
            }));
        }
        return Err(error);
    }
    let final_contents = managed_file(Path::new(RULE_PATH))?;
    if remove_all {
        if final_contents.is_some() {
            return Err(io::Error::other(
                "the Afsun-managed rule file is still present after remove-all; removal was not confirmed",
            ));
        }
    } else {
        validate_rule_snapshot(final_contents.as_deref(), Some(contents))?;
        if let Some(removed) = removing {
            validate_removed_sections(final_contents.as_deref().unwrap_or_default(), removed)?;
        }
    }
    if let Some(backup) = rollback {
        run_sudo_text(&[
            system_tool(&["/usr/bin/rm", "/bin/rm"])?,
            "-f",
            "--",
            &backup,
        ])?;
    }
    if group_changed {
        println!(
            "Permission rules updated. Log out and back in so afsun-input membership becomes active, then run `afsun doctor`."
        );
    } else {
        println!(
            "Permission rule file updated and selected current interfaces refreshed. Check effective access with `afsun doctor`."
        );
    }
    Ok(())
}

fn validate_generated_rules(contents: &str) -> io::Result<()> {
    verify_prerequisites()?;
    let staged = StagedRules::create(contents)?;
    let output = Command::new(udevadm_path()?)
        .arg("verify")
        .arg(&staged.file)
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "udevadm rejected the generated Afsun rules; no system changes were made: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

pub fn interactive_add() -> io::Result<bool> {
    if unsafe { libc::geteuid() } == 0 {
        return Err(io::Error::other(
            "run Afsun as your regular user; administrative changes are requested through sudo only after confirmation",
        ));
    }
    verify_prerequisites()?;
    let devices = selectable()?;
    let config_path = crate::cli::path().map_err(|error| io::Error::other(error.to_string()))?;
    let enrolled = configured_ids(&config_path)?;
    let Some(plans) = selected_plans(&devices, &enrolled)? else {
        println!("Cancelled; no permissions changed.");
        return Ok(false);
    };
    let existing = managed_file(Path::new(RULE_PATH))?;
    let contents = merge_rules(existing.as_deref(), &plans)?;
    validate_generated_rules(&contents)?;
    if plan_is_satisfied(existing.as_deref(), &contents, &plans) {
        println!(
            "The selected permission plan is already installed and effective. No privileged permission changes are needed."
        );
        return Ok(true);
    }
    println!(
        "\nPermission preview\n------------------\nAfsun will request read access only to the selected verified evdev interfaces and verified remote HID reports. Keyboard reads can expose typed input. `/dev/uinput` access allows system-wide synthetic input. No event/hidraw wildcard is added.\n\nManaged rule destination: {RULE_PATH}\n\n{contents}"
    );
    display_admin_plan(&plans)?;
    if !confirm("Apply only these Afsun-specific rules and required group setup?")? {
        println!("Cancelled; no permissions or configuration changed.");
        return Ok(false);
    }
    apply_rules(&contents, &plans, existing.as_deref(), None, false)?;
    Ok(true)
}

pub fn status() -> io::Result<()> {
    println!("Afsun permissions status (read-only)");
    let group = group_info();
    println!(
        "Group {GROUP}: {} · {}",
        if group.gid.is_some() {
            "present"
        } else {
            "missing"
        },
        if group.active {
            "active in this login"
        } else if group.listed {
            "membership listed; log out and back in"
        } else {
            "not a member"
        }
    );
    println!(
        "udevadm: {}",
        if Command::new(udevadm_path()?)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
        {
            "available"
        } else {
            "unavailable"
        }
    );
    println!(
        "/dev/uinput: {}",
        if access(Path::new("/dev/uinput"), libc::R_OK | libc::W_OK) {
            "read/write available"
        } else {
            "read/write unavailable"
        }
    );
    match managed_file(Path::new(RULE_PATH)) {
        Ok(Some(text)) => println!(
            "Managed rule: {RULE_PATH} · valid Afsun marker · {} device section(s)",
            text.lines()
                .filter(|line| line.starts_with("# AFSUN-DEVICE "))
                .count()
        ),
        Ok(None) => println!("Managed rule: {RULE_PATH} · not installed"),
        Err(error) => println!("Managed rule: {RULE_PATH} · unsafe or unmanaged ({error})"),
    }
    for item in selectable()? {
        println!(
            "{} · {} · {} · input {} · HID {}",
            item.plan.name,
            item.plan.driver,
            item.plan.id,
            if item.input_readable {
                "readable"
            } else {
                "unavailable"
            },
            if item.plan.hid.is_none() {
                "not required"
            } else if item.hid_readable {
                "readable"
            } else {
                "unavailable"
            }
        );
    }
    Ok(())
}

pub fn add() -> io::Result<()> {
    println!(
        "`permissions add` grants permission access only; it does not enroll or enable devices."
    );
    interactive_add()?;
    Ok(())
}

pub fn remove() -> io::Result<()> {
    if unsafe { libc::geteuid() } == 0 {
        return Err(io::Error::other("run Afsun as your regular user"));
    }
    remove_selected(None, false)
}

fn remove_selected(requested: Option<&[String]>, remove_all: bool) -> io::Result<()> {
    let existing = managed_file(Path::new(RULE_PATH))?
        .ok_or_else(|| io::Error::other("no Afsun-managed permission file is installed"))?;
    let sections = rule_sections(&existing)?;
    if sections.is_empty() {
        return Err(io::Error::other(
            "the managed file contains no device permission sections",
        ));
    }
    let selected = if remove_all {
        sections.iter().map(|section| section.id.clone()).collect()
    } else if let Some(requested) = requested {
        if requested.is_empty() {
            return Err(io::Error::other("select a device ID or use `--all`"));
        }
        let ids: BTreeSet<_> = requested.iter().cloned().collect();
        if ids.len() != requested.len() {
            return Err(io::Error::other("duplicate device ID in removal selection"));
        }
        // Validate that all requested entries are present, including disconnected entries.
        without_device_sections(&existing, &ids)?;
        ids
    } else {
        println!("Afsun-managed permission sections (disconnected entries are retained here):");
        let live_ids: BTreeSet<_> = selectable()?.into_iter().map(|item| item.plan.id).collect();
        for (index, section) in sections.iter().enumerate() {
            println!(
                "  {}. {} · {} · {}",
                index + 1,
                section.name,
                section.id,
                if live_ids.contains(&section.id) {
                    "connected"
                } else {
                    "disconnected"
                }
            );
        }
        loop {
            let answer = read_line("Select sections to remove by number, `all`, or q to cancel: ")?;
            match parse_selection(&answer, sections.len()) {
                Ok(Some(indices)) => {
                    break indices
                        .into_iter()
                        .map(|i| sections[i].id.clone())
                        .collect();
                }
                Ok(None) => {
                    println!("Cancelled; no changes made.");
                    return Ok(());
                }
                Err(error) => println!("Selection error: {error}"),
            }
        }
    };
    if daemon_is_active()? {
        return Err(io::Error::other(
            "Afsun daemon is active. Run `afsun stop` before removing input permissions so all managed sessions release their devices first.",
        ));
    }
    let plans = current_managed_plans(&existing)?
        .into_iter()
        .filter(|plan| selected.contains(&plan.id))
        .collect::<Vec<_>>();
    if remove_all {
        println!(
            "This explicitly removes the complete Afsun-managed rule file, including its uinput rule. It preserves administrator-created rules, group membership, and all configuration."
        );
        if !confirm("Remove all Afsun-managed permission sections?")? {
            println!("Cancelled; no changes made.");
            return Ok(());
        }
        if daemon_is_active()? {
            return Err(io::Error::other(
                "Afsun daemon became active during confirmation. Run `afsun stop` before removing input permissions.",
            ));
        }
        apply_rules("", &plans, Some(&existing), None, true)?;
    } else {
        println!(
            "Only the selected Afsun device sections will be removed. Other selected and disconnected device sections, the uinput rule, administrator rules, group membership, and configuration are preserved."
        );
        if !confirm("Remove the selected Afsun permission section(s)?")? {
            println!("Cancelled; no changes made.");
            return Ok(());
        }
        let reduced = without_device_sections(&existing, &selected)?;
        validate_generated_rules(&reduced)?;
        if daemon_is_active()? {
            return Err(io::Error::other(
                "Afsun daemon became active during confirmation. Run `afsun stop` before removing input permissions.",
            ));
        }
        apply_rules(&reduced, &plans, Some(&existing), Some(&selected), false)?;
    }
    println!(
        "Afsun rule update completed. The `{GROUP}` group and memberships were preserved; file removal alone does not guarantee effective access revocation."
    );
    report_effective_access(&selected)
}

pub fn repair() -> io::Result<()> {
    if unsafe { libc::geteuid() } == 0 {
        return Err(io::Error::other("run Afsun as your regular user"));
    }
    let existing = managed_file(Path::new(RULE_PATH))?.ok_or_else(|| {
        io::Error::other("no Afsun-managed permission file exists; use `afsun permissions add`")
    })?;
    let verify = Command::new(udevadm_path()?)
        .args(["verify", RULE_PATH])
        .output()?;
    if !verify.status.success() {
        return Err(io::Error::other(
            "installed Afsun udev rules fail validation; preserve the file and ask an administrator to review it before repair",
        ));
    }
    let plans = current_managed_plans(&existing)?;
    println!(
        "Repair reloads the validated Afsun rule and retriggers only currently verified Afsun-capable interfaces. It does not rewrite rules, enable devices, alter memberships, or open input nodes."
    );
    if !confirm("Reload and reapply the existing Afsun permission rules?")? {
        println!("Cancelled; no changes made.");
        return Ok(());
    }
    validate_rule_snapshot(
        managed_file(Path::new(RULE_PATH))?.as_deref(),
        Some(&existing),
    )?;
    let udevadm = udevadm_path()?;
    run_sudo_text(&[udevadm, "control", "--reload-rules"])?;
    for path in trigger_paths(&plans) {
        let status = Command::new(sudo_path()?)
            .arg("--")
            .arg(udevadm)
            .args(["trigger", "--action=change"])
            .arg(path)
            .status()?;
        if !status.success() {
            return Err(io::Error::other(
                "udevadm failed while reapplying a selected interface rule",
            ));
        }
    }
    run_sudo_text(&[udevadm, "settle"])?;
    println!("Permission repair finished. Check `afsun doctor`.");
    Ok(())
}

pub fn setup(config_path: &Path) -> io::Result<()> {
    if unsafe { libc::geteuid() } == 0 {
        return Err(io::Error::other(
            "do not run `afsun setup` with sudo; run it as your regular user",
        ));
    }
    println!(
        "Afsun setup\n===========\nThis setup detects verified devices and can request narrowly scoped permissions. Permission consent does not enroll devices. A separate opt-in later can save selected devices as managed; setup never changes bindings or starts a daemon."
    );
    let udev = udevadm_path().and_then(|path| Command::new(path).arg("--version").output());
    match udev {
        Ok(output) if output.status.success() => println!(
            "udev: available (version {})",
            String::from_utf8_lossy(&output.stdout).trim()
        ),
        _ => {
            return Err(io::Error::other(
                "udevadm/udev is unavailable. Afsun will not weaken permissions; install a supported udev implementation or use administrator-reviewed manual setup.",
            ));
        }
    }
    let uinput_available = access(Path::new("/dev/uinput"), libc::R_OK | libc::W_OK);
    println!(
        "Synthetic input interface /dev/uinput: {}. Afsun will not load kernel modules or weaken permissions.",
        if uinput_available {
            "read/write available"
        } else {
            "read/write unavailable"
        }
    );
    if !uinput_available {
        println!(
            "If `/dev/uinput` is absent, ask an administrator to check kernel support and load `uinput` if available. If it exists but is unreadable, the confirmed `afsun-input` rule and a new login are needed."
        );
    }
    let devices = selectable()?;
    let enrolled = configured_ids(config_path)?;
    let Some(plans) = selected_plans(&devices, &enrolled)? else {
        println!("Setup cancelled; no changes made.");
        return Ok(());
    };
    let existing = managed_file(Path::new(RULE_PATH))?;
    let rules = merge_rules(existing.as_deref(), &plans)?;
    validate_generated_rules(&rules)?;
    println!(
        "\nPreview: selected interfaces only\n{rules}\nRead access can expose keyboard input; uinput can inject input. Rules do not enroll devices."
    );
    let already_satisfied = plan_is_satisfied(existing.as_deref(), &rules, &plans);
    if already_satisfied {
        println!(
            "The selected permission plan is already installed and effective; no privileged rule changes are needed."
        );
    } else {
        display_admin_plan(&plans)?;
        if !confirm("Proceed with these system permission changes?")? {
            println!("Setup cancelled; no system or configuration changes made.");
            return Ok(());
        }
    }
    initialize_configuration(config_path)?;
    if !already_satisfied {
        apply_rules(&rules, &plans, existing.as_deref(), None, false)?;
    }
    enroll_selected_devices(&plans, config_path)?;
    println!(
        "Next: run `afsun doctor`, then `afsun start` and `afsun wizard`. Reconnect a selected device if doctor still reports it inaccessible. If setup just added your group membership, log out and back in first."
    );
    Ok(())
}

fn initialize_configuration(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if !metadata.file_type().is_file()
                || metadata.nlink() != 1
                || metadata.uid() != unsafe { libc::geteuid() }
                || metadata.mode() & 0o077 != 0
                || !access(path, libc::R_OK | libc::W_OK)
            {
                return Err(io::Error::other(
                    "existing configuration is not a private regular file owned by the current user; setup did not alter it",
                ));
            }
            println!("Existing configuration preserved: {}", path.display());
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            afsun::config::Config::initial()
                .map_err(|e| io::Error::other(e.to_string()))?
                .create(path)
                .map_err(|e| io::Error::other(e.to_string()))?;
            println!(
                "Created a private version 1 configuration at {}",
                path.display()
            );
            Ok(())
        }
        Err(error) => Err(error),
    }
}

pub fn command(args: &[String]) -> io::Result<()> {
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["status"] => status(),
        ["add"] => add(),
        ["remove"] => remove(),
        ["remove", "--all"] => {
            if unsafe { libc::geteuid() } == 0 {
                return Err(io::Error::other("run Afsun as your regular user"));
            }
            remove_selected(None, true)
        }
        ["remove", ids @ ..] if !ids.is_empty() => {
            if unsafe { libc::geteuid() } == 0 {
                return Err(io::Error::other("run Afsun as your regular user"));
            }
            let ids: Vec<_> = ids.iter().map(|id| (*id).to_owned()).collect();
            remove_selected(Some(&ids), false)
        }
        ["repair"] => repair(),
        _ => Err(io::Error::other(
            "usage: afsun permissions status|add|repair|remove [DEVICE_ID ...]|remove --all",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input_target(role: Role, selector: IdentitySelector) -> InputRuleTarget {
        InputRuleTarget {
            name: "Fixture Keyboard".into(),
            node: PathBuf::from("/dev/input/event99"),
            bus: 3,
            vendor: 0x1234,
            product: 0xabcd,
            role,
            selector,
        }
    }

    fn plan(id: &str, role: Role, path: &str) -> DeviceRulePlan {
        DeviceRulePlan {
            id: id.into(),
            name: "Fixture Device".into(),
            driver: match role {
                Role::Keyboard => "usb-keyboard",
                Role::Mouse => "usb-mouse",
            }
            .into(),
            input: vec![input_target(role, IdentitySelector::Location(path.into()))],
            hid: None,
            trigger_paths: vec![],
        }
    }

    #[test]
    fn vendor_permission_plan_requires_hidraw_write_but_standard_hid_does_not() {
        let mut standard = plan("remote", Role::Keyboard, "usb-path");
        standard.driver = RemoteDriver::ID.into();
        standard.hid = Some(HidRuleTarget {
            bus: 3,
            vendor: 0x28bd,
            product: 0x0202,
            hid_phys: None,
            hid_uniq: None,
            interface_number: None,
        });
        assert!(!hid_write_required(&standard));

        let mut vendor = standard.clone();
        vendor.hid.as_mut().unwrap().interface_number = Some("02".into());
        assert!(hid_write_required(&vendor));

        let mut bluetooth_vendor = vendor;
        bluetooth_vendor.hid = None;
        assert!(!hid_write_required(&bluetooth_vendor));
    }

    fn temp_dir(label: &str) -> PathBuf {
        let path = env::temp_dir().join(format!(
            "afsun-permissions-test-{label}-{}-{}",
            std::process::id(),
            STAGE_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        path
    }

    #[test]
    fn generated_input_rules_use_stable_model_role_and_identity_not_node_numbers() {
        let rule = input_rule(&input_target(
            Role::Keyboard,
            IdentitySelector::Location("test-controller-usb-0:4:1.0".into()),
        ))
        .unwrap();
        assert!(rule.contains("SUBSYSTEM==\"input\""));
        assert!(rule.contains("ID_INPUT_KEYBOARD"));
        assert!(rule.contains("ENV{ID_VENDOR_ID}==\"1234\""));
        assert!(rule.contains("ENV{ID_MODEL_ID}==\"abcd\""));
        assert!(rule.contains("test-controller-usb-0:4:1.0"));
        assert!(rule.contains("GROUP=\"afsun-input\", MODE=\"0660\""));
        assert!(!rule.contains("event99"));
        assert!(!rule.contains("hidraw"));
    }

    #[test]
    fn serial_and_bluetooth_rules_require_exact_unique_identity() {
        let usb = input_rule(&input_target(
            Role::Keyboard,
            IdentitySelector::Serial("SN-123".into()),
        ))
        .unwrap();
        assert!(usb.contains("ENV{ID_SERIAL_SHORT}==\"SN-123\""));
        assert!(!usb.contains("ID_PATH"));

        let mut bluetooth = input_target(
            Role::Keyboard,
            IdentitySelector::Bluetooth("aa:bb:cc:dd:ee:ff".into()),
        );
        bluetooth.bus = 5;
        let rule = input_rule(&bluetooth).unwrap();
        assert!(rule.contains("ATTRS{id/bustype}==\"0005\""));
        assert!(rule.contains("ATTRS{uniq}==\"aa:bb:cc:dd:ee:ff\""));
    }

    #[test]
    fn hid_properties_are_imported_before_exact_identity_rule() {
        let rules = hid_rules(&HidRuleTarget {
            bus: 5,
            vendor: 0x28bd,
            product: 0x0202,
            hid_phys: None,
            hid_uniq: Some("aa:bb:cc:dd:ee:ff".into()),
            interface_number: None,
        })
        .unwrap();
        assert_eq!(rules.len(), 2);
        assert!(rules[0].contains("IMPORT{program}"));
        assert!(!rules[0].contains("ENV{HID_ID}"));
        assert!(rules[1].contains("ENV{HID_ID}==\"0005:000028BD:00000202\""));
        assert!(rules[1].contains("ENV{HID_UNIQ}==\"aa:bb:cc:dd:ee:ff\""));
        assert!(rules[1].contains("GROUP=\"afsun-input\""));
    }

    #[test]
    fn vendor_hid_rule_is_limited_to_verified_interface_two() {
        let rules = hid_rules(&HidRuleTarget {
            bus: 3,
            vendor: 0x28bd,
            product: 0x0202,
            hid_phys: Some("usb-1/input0".into()),
            hid_uniq: None,
            interface_number: Some("02".into()),
        })
        .unwrap();
        assert!(rules[1].contains("ATTRS{bInterfaceNumber}==\"02\""));
        assert!(rules[1].contains("ENV{HID_ID}==\"0003:000028BD:00000202\""));
    }

    #[test]
    fn hid_uevent_is_read_from_interface_parent_not_hidraw_class_directory() {
        let parent = Path::new("/sys/devices/usb1/0005:28BD:0202.0001");
        let node = parent.join("hidraw/hidraw17");
        assert_eq!(hid_interface_parent(&node).unwrap(), parent);
        assert!(hid_interface_parent(Path::new("/sys/devices/hidraw17")).is_err());
    }

    #[test]
    fn receiver_functions_are_independent_and_unmanaged_siblings_are_absent() {
        let keyboard = plan("receiver-keyboard", Role::Keyboard, "pci-usb-0:12:1.0");
        let mouse = plan("receiver-mouse", Role::Mouse, "pci-usb-0:12:1.1");
        let rules = render_rules(&[keyboard, mouse]).unwrap();
        assert!(rules.contains("ID_INPUT_KEYBOARD"));
        assert!(rules.contains("ID_INPUT_MOUSE"));
        assert!(rules.contains("pci-usb-0:12:1.0"));
        assert!(rules.contains("pci-usb-0:12:1.1"));
        assert!(!rules.contains("consumer-control"));
        assert!(!rules.contains("event99"));
        assert_eq!(rules.matches("KERNEL==\"uinput\"").count(), 1);
    }

    #[test]
    fn unsafe_rule_values_fail_closed() {
        for value in ["bad\"value", "wild*card", "line\nbreak", "brace{match}"] {
            let result = input_rule(&input_target(
                Role::Keyboard,
                IdentitySelector::Location(value.into()),
            ));
            assert!(result.is_err(), "accepted unsafe selector: {value:?}");
        }
    }

    #[test]
    fn merging_is_idempotent_and_preserves_existing_sections() {
        let first = plan("device-a", Role::Keyboard, "usb-0:1:1.0");
        let second = plan("device-b", Role::Mouse, "usb-0:2:1.0");
        let one = merge_rules(None, std::slice::from_ref(&first)).unwrap();
        let twice = merge_rules(Some(&one), std::slice::from_ref(&first)).unwrap();
        assert_eq!(one, twice);
        let added = merge_rules(Some(&one), std::slice::from_ref(&second)).unwrap();
        assert!(added.contains("# AFSUN-DEVICE device-a"));
        assert!(added.contains("# AFSUN-DEVICE device-b"));
        assert!(merge_rules(Some("# administrator rules\n"), &[first]).is_err());
    }

    #[test]
    fn selective_removal_preserves_other_and_disconnected_device_sections() {
        let usb = plan("remote-usb", Role::Keyboard, "usb-0:4:1.0");
        let bluetooth = plan("remote-bluetooth", Role::Keyboard, "usb-0:5:1.0");
        let mouse = plan("mouse", Role::Mouse, "usb-0:6:1.0");
        let original = render_rules(&[usb, bluetooth, mouse]).unwrap();

        // A newly connected device can be added without losing disconnected entries.
        let merged = merge_rules(
            Some(&original),
            &[plan("new-keyboard", Role::Keyboard, "usb-0:7:1.0")],
        )
        .unwrap();
        assert!(merged.contains("# AFSUN-DEVICE remote-usb"));
        assert!(merged.contains("# AFSUN-DEVICE remote-bluetooth"));
        assert!(merged.contains("# AFSUN-DEVICE mouse"));

        // Remove one saved transport identity even though inventory discovery is not involved.
        let reduced =
            without_device_sections(&merged, &BTreeSet::from(["remote-bluetooth".to_owned()]))
                .unwrap();
        assert!(reduced.contains("# AFSUN-DEVICE remote-usb"));
        assert!(!reduced.contains("# AFSUN-DEVICE remote-bluetooth"));
        assert!(reduced.contains("# AFSUN-DEVICE mouse"));
        assert!(reduced.contains("# AFSUN-DEVICE new-keyboard"));
        assert!(reduced.contains("KERNEL==\"uinput\""));
    }

    #[test]
    fn remove_add_remove_same_device_changes_complete_rule_contents_each_time() {
        let hp_mouse = plan("hp-mouse", Role::Mouse, "usb-0:2:1.0");
        let original = render_rules(&[
            hp_mouse.clone(),
            plan("hp-keyboard", Role::Keyboard, "usb-0:3:1.0"),
            plan("mosart-keyboard", Role::Keyboard, "usb-0:4:1.0"),
            plan("mosart-mouse", Role::Mouse, "usb-0:4:1.1"),
            plan("bluetooth-remote", Role::Keyboard, "bt-remote"),
        ])
        .unwrap();
        let selected = BTreeSet::from(["hp-mouse".to_owned()]);

        let removed_once = without_device_sections(&original, &selected).unwrap();
        validate_removed_sections(&removed_once, &selected).unwrap();
        assert_eq!(
            removed_once,
            without_device_sections(&original, &selected).unwrap()
        );
        assert_eq!(managed_rule_ids(&removed_once).len(), 4);
        assert!(!removed_once.contains("# AFSUN-DEVICE hp-mouse"));

        let readded = merge_rules(Some(&removed_once), std::slice::from_ref(&hp_mouse)).unwrap();
        assert_eq!(managed_rule_ids(&readded).len(), 5);
        assert!(readded.contains("# AFSUN-DEVICE hp-mouse"));

        // The access-based add no-op must not suppress a later removal.
        let removed_twice = without_device_sections(&readded, &selected).unwrap();
        validate_removed_sections(&removed_twice, &selected).unwrap();
        assert_eq!(removed_twice, removed_once);
        assert_eq!(managed_rule_ids(&removed_twice).len(), 4);
        for id in [
            "hp-keyboard",
            "mosart-keyboard",
            "mosart-mouse",
            "bluetooth-remote",
        ] {
            assert!(managed_rule_ids(&removed_twice).contains(id));
        }

        // Legacy `permissions add` builds could append a device block after
        // the shared uinput rule. Removal must still find and remove that block.
        let legacy_base = without_device_sections(&original, &selected).unwrap();
        let single = render_rules(std::slice::from_ref(&hp_mouse)).unwrap();
        let device_start = single.find("# AFSUN-DEVICE ").unwrap();
        let device_end = single
            .find("# Afsun synthetic virtual input device.")
            .unwrap();
        let late_section = single[device_start..device_end].trim();
        let legacy_layout = format!("{}\n\n{late_section}\n", legacy_base.trim_end());
        assert!(
            legacy_layout.find("KERNEL==\"uinput\"").unwrap()
                < legacy_layout.find("# AFSUN-DEVICE hp-mouse").unwrap()
        );
        let legacy_removed = without_device_sections(&legacy_layout, &selected).unwrap();
        validate_removed_sections(&legacy_removed, &selected).unwrap();
        assert_eq!(managed_rule_ids(&legacy_removed).len(), 4);
    }

    #[test]
    fn section_removal_refuses_unknown_ids_and_keeps_unmanaged_content_untouched() {
        let original = render_rules(&[plan("keyboard", Role::Keyboard, "usb-0:1:1.0")]).unwrap();
        assert!(without_device_sections(&original, &BTreeSet::from(["missing".into()])).is_err());
        assert!(original.contains("# AFSUN-DEVICE keyboard"));
        let cancelled = parse_selection("q", 1).unwrap();
        assert_eq!(cancelled, None);
        // Cancellation means the caller does not run the pure section rewrite.
        assert!(original.contains("# AFSUN-DEVICE keyboard"));
    }

    #[test]
    fn revocation_reporting_distinguishes_effective_access_from_rule_removal() {
        assert_eq!(effective_access_label(Some(true)), "still readable");
        assert_eq!(
            effective_access_label(Some(false)),
            "not readable to this login"
        );
        assert!(effective_access_label(None).contains("disconnected"));
        // A current group membership or another administrator rule may leave
        // the node usable after the Afsun section is removed; this must not be
        // described as successful revocation.
        assert_eq!(effective_access_label(Some(true)), "still readable");
    }

    #[test]
    fn refresh_selection_is_limited_to_ids_in_the_afsun_rule_file() {
        let contents = render_rules(&[
            plan("receiver-keyboard", Role::Keyboard, "usb-0:12:1.0"),
            plan("hp-mouse", Role::Mouse, "usb-0:2:1.0"),
        ])
        .unwrap();
        let ids = managed_rule_ids(&contents);
        assert_eq!(
            ids,
            BTreeSet::from(["hp-mouse".into(), "receiver-keyboard".into()])
        );
        let unrelated =
            render_rules(&[plan("unselected-device", Role::Keyboard, "usb-0:8:1.0")]).unwrap();
        assert!(
            !managed_rule_ids(&contents)
                .contains(managed_rule_ids(&unrelated).iter().next().unwrap())
        );
    }

    #[test]
    fn permission_plan_rejects_stale_file_and_preserves_changed_content() {
        assert!(validate_rule_snapshot(None, None).is_ok());
        assert!(validate_rule_snapshot(Some("old rules"), Some("old rules")).is_ok());
        assert!(
            validate_rule_snapshot(Some("new administrator change"), Some("old rules")).is_err()
        );
        assert!(validate_rule_snapshot(None, Some("old rules")).is_err());
    }

    #[test]
    fn selection_is_bounded_deduplicated_and_cancellable() {
        assert_eq!(parse_selection("2,1,2", 3).unwrap(), Some(vec![0, 1]));
        assert_eq!(parse_selection("all", 3).unwrap(), Some(vec![0, 1, 2]));
        assert_eq!(parse_selection("q", 3).unwrap(), None);
        assert!(parse_selection("4", 3).is_err());
        assert!(parse_selection("1,wat", 3).is_err());
    }

    #[test]
    fn managed_rule_file_rejects_symlink_and_unmarked_admin_content() {
        let dir = temp_dir("managed-target");
        let target = dir.join("target");
        fs::write(&target, "admin content").unwrap();
        let link = dir.join("managed.rules");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(managed_file(&link).is_err());
        fs::remove_file(&link).unwrap();
        fs::write(&link, "# administrator content\n").unwrap();
        assert!(managed_file(&link).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ambiguous_hardware_is_rejected_before_rule_generation() {
        let device = Device {
            function: None,
            parent: PathBuf::from("/sys/devices/fixture"),
            identity: inventory::Identity {
                bus: Some(3),
                vendor: Some(0x1234),
                product: Some(0xabcd),
                serial: None,
                physical_path: None,
            },
            identification: Identification::Ambiguous,
            interfaces: vec![],
        };
        let interface = Interface {
            sysfs: PathBuf::from("/sys/devices/fixture/input0"),
            node: PathBuf::from("/dev/input/event99"),
            name: Some("Fixture".into()),
            identity: device.identity.clone(),
            capabilities: inventory::Capabilities {
                event_types: None,
                keys_and_buttons: None,
                relative_axes: None,
                absolute_axes: None,
            },
        };
        assert!(identity_selector(&device, &interface).is_err());
    }

    #[test]
    fn staged_preview_is_private_and_cleaned_up_without_privileged_changes() {
        let staged = StagedRules::create("# test only\n").unwrap();
        let directory = fs::symlink_metadata(&staged.directory).unwrap();
        let file = fs::symlink_metadata(&staged.file).unwrap();
        assert_eq!(directory.mode() & 0o777, 0o700);
        assert_eq!(file.mode() & 0o777, 0o600);
        let staged_path = staged.file.clone();
        drop(staged);
        assert!(!staged_path.exists());
    }

    #[test]
    fn setup_preserves_existing_configuration_and_creates_only_missing_private_config() {
        let dir = temp_dir("config-preserve");
        let existing = dir.join("config.toml");
        fs::write(&existing, "owner configuration\n").unwrap();
        fs::set_permissions(&existing, fs::Permissions::from_mode(0o600)).unwrap();
        initialize_configuration(&existing).unwrap();
        assert_eq!(
            fs::read_to_string(&existing).unwrap(),
            "owner configuration\n"
        );

        let link = dir.join("linked-config.toml");
        std::os::unix::fs::symlink(&existing, &link).unwrap();
        assert!(initialize_configuration(&link).is_err());
        assert_eq!(
            fs::read_to_string(&existing).unwrap(),
            "owner configuration\n"
        );

        let new_config = dir.join("new").join("config.toml");
        initialize_configuration(&new_config).unwrap();
        let metadata = fs::symlink_metadata(&new_config).unwrap();
        assert_eq!(metadata.mode() & 0o777, 0o600);
        assert!(afsun::config::Config::load(&new_config).is_ok());
        fs::remove_dir_all(dir).unwrap();
    }
}
