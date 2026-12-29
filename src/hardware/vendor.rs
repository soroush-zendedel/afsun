//! Independently verified ACK05 vendor-mode protocol and transport support.
//!
//! The decoder emits the same normalized events used by the Standard HID
//! remote. Diagnostic commands can use it without synthetic output; managed
//! sessions pass those events into Fleet's existing engine.
use super::inventory::{self, Control, Device, Identification, Input, Session};
use evdev::raw_stream::RawDevice;
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::fd::AsRawFd,
    os::fd::OwnedFd,
    os::unix::fs::OpenOptionsExt,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};
use zbus::{
    blocking::{Connection, Proxy, fdo::ObjectManagerProxy},
    proxy::CacheProperties,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

const USB_VENDOR_DESCRIPTOR: &str = include_str!("../../docs/hardware/descriptors/usb-2.hex");
const USB_ENABLE: [u8; 32] = [
    0x02, 0xb0, 0x04, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0,
];
const BLE_ENABLE: [u8; 10] = [0x02, 0xb0, 0x04, 0, 0, 0, 0, 0, 0, 0];
const MAX_SECONDS: u64 = 120;
const BLE_READY_SECONDS: u64 = 12;
// Every synchronous BlueZ request must be bounded so closing the connection
// can let the worker reach its cleanup and join path.
const BLUEZ_METHOD_TIMEOUT: Duration = Duration::from_secs(2);
// zbus 5.19's lazy property-cache initialization issues GetAll using
// call_method_raw, outside Connection::method_timeout. Do not let Connected
// reads wait for that unbounded cache initialization during session teardown.
const BLUEZ_PROXY_CACHE: CacheProperties = CacheProperties::No;

const IFACE_DEVICE: &str = "org.bluez.Device1";
const IFACE_SERVICE: &str = "org.bluez.GattService1";
const IFACE_CHARACTERISTIC: &str = "org.bluez.GattCharacteristic1";
const IFACE_PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const UUID_VENDOR: &str = "0000ffe0-0000-1000-8000-00805f9b34fb";
const UUID_COMMAND: &str = "00000001-0000-1000-8000-00805f9b34fb";
const UUID_ACK: &str = "00000002-0000-1000-8000-00805f9b34fb";
const UUID_INPUT: &str = "00000003-0000-1000-8000-00805f9b34fb";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VendorFrameKind {
    Input,
    Heartbeat,
    Unrelated,
}

#[derive(Debug, PartialEq, Eq)]
pub struct VendorFrame {
    pub kind: VendorFrameKind,
    pub events: Vec<Input>,
    pub held: Vec<&'static str>,
}

/// Stateful decoder for the independently reported full-state 0x02/f0 frames.
/// Bits are translated to physical Afsun controls; no actions are executed.
#[derive(Debug, Default)]
pub struct VendorDecoder {
    buttons: u16,
}

impl VendorDecoder {
    pub fn reset(&mut self) -> Vec<Input> {
        let previous = std::mem::take(&mut self.buttons);
        BUTTONS
            .iter()
            .enumerate()
            .filter(|(index, _)| previous & (1 << index) != 0)
            .map(|(_, (_, code))| Input::Release(Control::Button(*code)))
            .collect()
    }

    pub fn decode(&mut self, report: &[u8]) -> io::Result<VendorFrame> {
        if report.len() < 2 || report[0] != 0x02 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "vendor report must begin with report ID 02",
            ));
        }
        match report[1] {
            0xf2 => Ok(VendorFrame {
                kind: VendorFrameKind::Heartbeat,
                events: Vec::new(),
                held: self.held(),
            }),
            0xf0 => {
                if report.len() < 8 {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "input-state report is shorter than 8 bytes",
                    ));
                }
                let state = decode_buttons(report[2], report[3]);
                let changed = self.buttons ^ state;
                let mut events = Vec::new();
                for (index, (_, code)) in BUTTONS.iter().enumerate() {
                    if changed & (1 << index) != 0 {
                        events.push(if state & (1 << index) != 0 {
                            Input::Press(Control::Button(*code))
                        } else {
                            Input::Release(Control::Button(*code))
                        });
                    }
                }
                self.buttons = state;
                match report[7] {
                    0x01 => events.push(Input::Turn(Control::Dial, 1)),
                    0x02 => events.push(Input::Turn(Control::Dial, -1)),
                    _ => {}
                }
                Ok(VendorFrame {
                    kind: VendorFrameKind::Input,
                    events,
                    held: self.held(),
                })
            }
            _ => Ok(VendorFrame {
                kind: VendorFrameKind::Unrelated,
                events: Vec::new(),
                held: self.held(),
            }),
        }
    }

    fn held(&self) -> Vec<&'static str> {
        BUTTONS
            .iter()
            .enumerate()
            .filter_map(|(index, (name, _))| (self.buttons & (1 << index) != 0).then_some(*name))
            .collect()
    }
}

fn decode_transport_report(
    decoder: &mut VendorDecoder,
    report: &[u8],
    expected_len: usize,
    transport: &str,
) -> io::Result<Vec<Input>> {
    if report.len() != expected_len {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "{transport} vendor report has {} bytes, expected {expected_len}",
                report.len()
            ),
        ));
    }
    let frame = decoder.decode(report)?;
    Ok(if frame.kind == VendorFrameKind::Input {
        frame.events
    } else {
        Vec::new()
    })
}

// Match the existing remote's normalized button ordinals. The Linux HID-BPF
// mapping and physical names differ on the wire, so only this decoder knows it.
const BUTTONS: [(&str, u16); 11] = [
    ("K1", 1),
    ("K2", 2),
    ("K3", 3),
    ("K4", 4),
    ("K5", 5),
    ("K6", 6),
    ("K7", 7),
    ("K8", 8),
    ("K9", 9),
    ("K10", 10),
    ("K11 center", 11),
];

fn decode_buttons(low: u8, high: u8) -> u16 {
    // Wire byte 2 order: K1,K2,K3,K5,K6,K7,K4,K8.
    const LOW_TO_LOGICAL: [usize; 8] = [0, 1, 2, 4, 5, 6, 3, 7];
    let mut state = 0u16;
    for (wire, logical) in LOW_TO_LOGICAL.into_iter().enumerate() {
        if low & (1 << wire) != 0 {
            state |= 1 << logical;
        }
    }
    for wire in 0..3 {
        if high & (1 << wire) != 0 {
            state |= 1 << (8 + wire);
        }
    }
    state
}

#[derive(Debug)]
struct UsbTarget {
    hid: PathBuf,
    interface: PathBuf,
    usb: PathBuf,
    raw_node: PathBuf,
    keyboard_node: PathBuf,
    endpoint_info: Vec<String>,
    kernel_driver: String,
}

fn usb_target_for(expected_usb: Option<&Path>) -> io::Result<UsbTarget> {
    let root = Path::new("/sys");
    let snapshot = inventory::scan()?;
    let mut candidate_parents = snapshot
        .devices
        .iter()
        .filter(|d| {
            d.identity.bus == Some(3)
                && d.identity.vendor == Some(0x28bd)
                && d.identity.product == Some(0x0202)
                && expected_usb.is_none_or(|expected| d.parent == expected)
        })
        .map(|d| d.parent.clone())
        .collect::<Vec<_>>();
    candidate_parents.sort();
    candidate_parents.dedup();
    if candidate_parents.len() != 1 {
        return Err(io::Error::other(format!(
            "expected exactly one USB ACK05 parent, found {}",
            candidate_parents.len()
        )));
    }
    let usb = candidate_parents.remove(0);
    let mut vendor = Vec::new();
    for entry in fs::read_dir(root.join("class/hidraw"))? {
        let entry = entry?;
        let hid = match entry.path().join("device").canonicalize() {
            Ok(path) => path,
            Err(_) => continue,
        };
        let Some(usb_parent) = usb_parent(&hid) else {
            continue;
        };
        if usb_parent != usb || !super::is_remote(&hid) {
            continue;
        }
        if super::matches_descriptor(&hid, USB_VENDOR_DESCRIPTOR)? {
            vendor.push((hid, entry.file_name()));
        }
    }
    if vendor.len() != 1 {
        return Err(io::Error::other(format!(
            "expected exactly one verified 36-byte vendor HID interface, found {}",
            vendor.len()
        )));
    }
    let (hid, raw_name) = vendor.remove(0);
    let interface = usb_interface(&hid).ok_or_else(|| {
        io::Error::other("vendor HID interface has no verifiable USB interface ancestry")
    })?;
    let interface_number = fs::read_to_string(interface.join("bInterfaceNumber"))?
        .trim()
        .to_owned();
    if interface_number != "02" {
        return Err(io::Error::other(format!(
            "verified ACK05 vendor descriptor is on interface {interface_number}, expected interface 02"
        )));
    }
    let endpoint_info = endpoints(&interface);
    if !endpoint_info
        .iter()
        .any(|endpoint| endpoint.contains("direction=IN"))
        || !endpoint_info
            .iter()
            .any(|endpoint| endpoint.contains("direction=OUT"))
    {
        return Err(io::Error::other(
            "verified vendor interface does not expose both IN and OUT endpoint metadata; refusing activation",
        ));
    }
    let mut keyboards = snapshot
        .devices
        .iter()
        .filter(|d| d.parent == usb)
        .flat_map(|d| super::verified(d).into_iter().flatten())
        .filter(|(_, hid)| usb_parent(hid).as_ref() == Some(&usb))
        .collect::<Vec<_>>();
    keyboards.sort();
    keyboards.dedup();
    if keyboards.len() != 1 {
        return Err(io::Error::other(format!(
            "expected exactly one verified standard-HID keyboard interface for the same remote, found {}",
            keyboards.len()
        )));
    }
    let kernel_driver = interface
        .join("driver")
        .read_link()
        .map(|path| {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        })
        .unwrap_or_else(|_| "none".into());
    Ok(UsbTarget {
        hid,
        interface: interface.clone(),
        usb,
        raw_node: Path::new("/dev").join(raw_name),
        keyboard_node: keyboards.remove(0).0,
        endpoint_info,
        kernel_driver,
    })
}

fn usb_target() -> io::Result<UsbTarget> {
    usb_target_for(None)
}

/// Return the current node for the exact, descriptor-verified ACK05 vendor
/// interface. This is read-only and does not send an activation report.
pub fn verified_usb_vendor_interface(device: &Device) -> io::Result<(PathBuf, String)> {
    if device.identification == Identification::Ambiguous
        || device.identity.bus != Some(3)
        || device.identity.vendor != Some(0x28bd)
        || device.identity.product != Some(0x0202)
    {
        return Err(io::Error::other("not a verified USB ACK05 device"));
    }
    let target = usb_target_for(Some(&device.parent))?;
    let interface_number = fs::read_to_string(target.interface.join("bInterfaceNumber"))?
        .trim()
        .to_owned();
    Ok((target.raw_node, interface_number))
}

fn usb_parent(hid: &Path) -> Option<PathBuf> {
    hid.ancestors()
        .find(|path| path.join("idVendor").is_file() && path.join("idProduct").is_file())
        .map(Path::to_owned)
}

fn usb_interface(hid: &Path) -> Option<PathBuf> {
    hid.ancestors()
        .find(|path| path.join("bInterfaceNumber").is_file())
        .map(Path::to_owned)
}

fn endpoint_direction(address: &str) -> Option<&'static str> {
    let address = address
        .strip_prefix("0x")
        .or_else(|| address.strip_prefix("0X"))
        .unwrap_or(address);
    let number = u8::from_str_radix(address, 16).ok()?;
    Some(if number & 0x80 == 0 { "OUT" } else { "IN" })
}

fn endpoints(interface: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(interface) else {
        return Vec::new();
    };
    let mut output = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !entry.file_name().to_string_lossy().starts_with("ep_") {
            continue;
        }
        let read = |name: &str| {
            fs::read_to_string(path.join(name))
                .ok()
                .map(|s| s.trim().to_owned())
        };
        let address = read("bEndpointAddress").unwrap_or_else(|| {
            entry
                .file_name()
                .to_string_lossy()
                .trim_start_matches("ep_")
                .to_owned()
        });
        // USB endpoint addresses in sysfs and endpoint directory names are
        // hexadecimal (`0x81` or `81`). Parsing `81` as decimal would invert
        // the direction bit and could approve an interface without an OUT
        // endpoint.
        let direction = endpoint_direction(&address).unwrap_or("unknown");
        let attributes = read("bmAttributes").unwrap_or_else(|| "?".into());
        let packet = read("wMaxPacketSize").unwrap_or_else(|| "?".into());
        output.push(format!(
            "address={address} direction={direction} attributes={attributes} max_packet={packet}"
        ));
    }
    output.sort();
    output
}

pub fn usb_preview() -> io::Result<String> {
    let target = usb_target()?;
    let ifnum = fs::read_to_string(target.interface.join("bInterfaceNumber"))?
        .trim()
        .to_owned();
    let endpoints = if target.endpoint_info.is_empty() {
        "not exposed by sysfs".to_owned()
    } else {
        target.endpoint_info.join("; ")
    };
    Ok(format!(
        "USB ACK05 verified\n  USB parent: {}\n  vendor interface: {} (number {})\n  hidraw node: {}\n  descriptor: 36-byte Afsun vendor descriptor\n  endpoints: {endpoints}\n  kernel binding: {}\n  keyboard suppression target: {}\n  planned operation: one 32-byte HID output report beginning 02 b0 04; no string-descriptor, LED, group, firmware, or OTA writes\n  mode changes only after --activate and typed confirmation",
        target.usb.display(),
        target.interface.display(),
        ifnum,
        target.raw_node.display(),
        target.kernel_driver,
        target.keyboard_node.display(),
    ))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct GattCharacteristic {
    path: String,
    uuid: String,
    flags: Vec<String>,
    notifying: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct BluetoothTarget {
    path: String,
    name: String,
    address: String,
    connected: bool,
    resolved: bool,
    service: Option<String>,
    command: Option<GattCharacteristic>,
    acknowledgements: Option<GattCharacteristic>,
    input: Option<GattCharacteristic>,
}

fn string_prop(props: &HashMap<String, OwnedValue>, name: &str) -> Option<String> {
    props.get(name)?.try_clone().ok()?.try_into().ok()
}

fn bool_prop(props: &HashMap<String, OwnedValue>, name: &str) -> Option<bool> {
    props.get(name)?.try_clone().ok()?.try_into().ok()
}

fn path_prop(props: &HashMap<String, OwnedValue>, name: &str) -> Option<String> {
    let path: OwnedObjectPath = props.get(name)?.try_clone().ok()?.try_into().ok()?;
    Some(path.to_string())
}

fn strings_prop(props: &HashMap<String, OwnedValue>, name: &str) -> Vec<String> {
    props
        .get(name)
        .and_then(|value| value.try_clone().ok())
        .and_then(|value| value.try_into().ok())
        .unwrap_or_default()
}

fn bluetooth_target(objects: &zbus::fdo::ManagedObjects) -> io::Result<BluetoothTarget> {
    let mut candidates = objects
        .iter()
        .filter_map(|(path, interfaces)| {
            let props = interfaces
                .iter()
                .find(|(name, _)| name.as_str() == IFACE_DEVICE)
                .map(|(_, props)| props)?;
            let modalias = string_prop(props, "Modalias").unwrap_or_default();
            let name = string_prop(props, "Name").unwrap_or_default();
            (modalias.starts_with("usb:v28BDp0202") || name == "Shortcut Remote")
                .then(|| (path.to_string(), name, props))
        })
        .collect::<Vec<_>>();
    if candidates.len() != 1 {
        return Err(io::Error::other(format!(
            "expected one paired BlueZ ACK05 candidate, found {}; ambiguous candidates are refused",
            candidates.len()
        )));
    }
    let (path, name, props) = candidates.remove(0);
    let connected = bool_prop(props, "Connected").unwrap_or(false);
    let resolved = bool_prop(props, "ServicesResolved").unwrap_or(false);
    let address = string_prop(props, "Address").unwrap_or_else(|| "unavailable".into());
    let mut target = BluetoothTarget {
        path: path.clone(),
        name,
        address,
        connected,
        resolved,
        service: None,
        command: None,
        acknowledgements: None,
        input: None,
    };
    if !connected || !resolved {
        return Ok(target);
    }
    for (object_path, interfaces) in objects {
        if let Some(props) = interfaces
            .iter()
            .find(|(name, _)| name.as_str() == IFACE_SERVICE)
            .map(|(_, props)| props)
            && string_prop(props, "UUID").is_some_and(|uuid| uuid.eq_ignore_ascii_case(UUID_VENDOR))
            && path_prop(props, "Device").as_deref() == Some(path.as_str())
            && target.service.replace(object_path.to_string()).is_some()
        {
            return Err(io::Error::other(
                "multiple FFE0 services on the selected ACK05",
            ));
        }
    }
    let Some(service_path) = target.service.clone() else {
        return Ok(target);
    };
    for (object_path, interfaces) in objects {
        let Some(props) = interfaces
            .iter()
            .find(|(name, _)| name.as_str() == IFACE_CHARACTERISTIC)
            .map(|(_, props)| props)
        else {
            continue;
        };
        if path_prop(props, "Service").as_deref() != Some(service_path.as_str()) {
            continue;
        }
        let Some(uuid) = string_prop(props, "UUID") else {
            continue;
        };
        let characteristic = GattCharacteristic {
            path: object_path.to_string(),
            uuid: uuid.clone(),
            flags: strings_prop(props, "Flags"),
            notifying: bool_prop(props, "Notifying").unwrap_or(false),
        };
        let slot = if uuid.eq_ignore_ascii_case(UUID_COMMAND) {
            &mut target.command
        } else if uuid.eq_ignore_ascii_case(UUID_ACK) {
            &mut target.acknowledgements
        } else if uuid.eq_ignore_ascii_case(UUID_INPUT) {
            &mut target.input
        } else {
            continue;
        };
        if slot.replace(characteristic).is_some() {
            return Err(io::Error::other(format!(
                "duplicate GATT characteristic {uuid}"
            )));
        }
    }
    Ok(target)
}

fn discover_bluetooth() -> io::Result<(Connection, BluetoothTarget)> {
    // Keep service discovery, notification setup, and shutdown bounded when
    // BlueZ is unavailable or stops answering while a managed session closes.
    let connection = zbus::blocking::connection::Builder::system()
        .and_then(|builder| builder.method_timeout(BLUEZ_METHOD_TIMEOUT).build())
        .map_err(|e| {
            io::Error::other(format!(
                "cannot connect to system D-Bus: {e}; verify that BlueZ is installed and running"
            ))
        })?;
    let manager = ObjectManagerProxy::new(&connection, "org.bluez", "/")
        .map_err(|e| io::Error::other(format!("BlueZ ObjectManager unavailable: {e}")))?;
    let objects = manager
        .get_managed_objects()
        .map_err(|e| io::Error::other(format!("cannot read BlueZ device inventory: {e}")))?;
    let target = bluetooth_target(&objects)?;
    Ok((connection, target))
}

/// Read-only link monitor. Never acquires input, subscribes to GATT or
/// activates vendor mode. Dropping the sender signals loss of verification.
pub fn monitor_bluetooth_presence(address: String, tx: mpsc::SyncSender<Instant>) {
    let Ok((connection, target)) = discover_bluetooth() else {
        return;
    };
    if !target.connected || !same_bluetooth_identity(&target.address, &address) {
        return;
    }
    let Ok(proxy) = property_proxy(&connection, &target.path, IFACE_DEVICE) else {
        return;
    };
    while matches!(proxy.get_property::<bool>("Connected"), Ok(true)) {
        if tx.try_send(Instant::now()).is_err() {
            break;
        }
        thread::sleep(Duration::from_millis(500));
    }
}

pub fn bluetooth_preview() -> io::Result<String> {
    let (_connection, target) = discover_bluetooth()?;
    let mut text = format!(
        "Bluetooth ACK05 candidate\n  name: {}\n  current address: {} (connection metadata only)\n  BlueZ object: {}\n  connection: {}\n  services resolved: {}\n",
        target.name,
        target.address,
        target.path,
        if target.connected {
            "connected"
        } else {
            "disconnected"
        },
        target.resolved
    );
    if !target.connected || !target.resolved {
        text.push_str("  GATT: unavailable until the already-paired remote is connected by the operating system\n  no pairing or connection request was made\n");
        return Ok(text);
    }
    text.push_str(&format!(
        "  FFE0 service: {}\n",
        target.service.as_deref().unwrap_or("not found")
    ));
    for (label, characteristic) in [
        ("command", target.command.as_ref()),
        ("ack/status", target.acknowledgements.as_ref()),
        ("input/heartbeat", target.input.as_ref()),
    ] {
        if let Some(characteristic) = characteristic {
            text.push_str(&format!(
                "  {label}: {} · flags={} · currently notifying={}\n",
                characteristic.path,
                characteristic.flags.join(","),
                characteristic.notifying
            ));
        } else {
            text.push_str(&format!("  {label}: missing\n"));
        }
    }
    text.push_str("  heartbeat: not sampled; discovery did not subscribe or write\n  activation requires a separate vendor-test bluetooth activate command and confirmation\n");
    Ok(text)
}

fn verify_ble_activation(target: &BluetoothTarget, write_type: BleWriteType) -> io::Result<()> {
    if !target.connected || !target.resolved {
        return Err(io::Error::other(
            "ACK05 must already be connected and its GATT services resolved; Afsun will not pair or connect it",
        ));
    }
    if target.service.is_none() {
        return Err(io::Error::other("verified FFE0 vendor service is missing"));
    }
    let command = target
        .command
        .as_ref()
        .ok_or_else(|| io::Error::other("FFE0 command characteristic 0001 is missing"))?;
    let ack = target
        .acknowledgements
        .as_ref()
        .ok_or_else(|| io::Error::other("FFE0 notification characteristic 0002 is missing"))?;
    let input = target
        .input
        .as_ref()
        .ok_or_else(|| io::Error::other("FFE0 input characteristic 0003 is missing"))?;
    if !ack.flags.iter().any(|flag| flag == "notify")
        || !input.flags.iter().any(|flag| flag == "notify")
    {
        return Err(io::Error::other(
            "FFE0 characteristics 0002 and 0003 must advertise notify",
        ));
    }
    let expected = match write_type {
        BleWriteType::Command => "write-without-response",
        BleWriteType::Request => "write",
    };
    if !command.flags.iter().any(|flag| flag == expected) {
        return Err(io::Error::other(format!(
            "FFE0 command characteristic does not advertise {expected}; refusing an unverified write mode"
        )));
    }
    Ok(())
}

fn same_bluetooth_identity(bluez_address: &str, input_unique: &str) -> bool {
    !bluez_address.is_empty()
        && bluez_address != "unavailable"
        && bluez_address.eq_ignore_ascii_case(input_unique)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BleWriteType {
    Command,
    Request,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BleReadyPolicy {
    Heartbeat,
    Immediate,
}

fn write_ble_enable(
    connection: &Connection,
    target: &BluetoothTarget,
    write_type: BleWriteType,
) -> io::Result<()> {
    let path = target
        .command
        .as_ref()
        .ok_or(io::ErrorKind::NotFound)?
        .path
        .as_str();
    let proxy = Proxy::new(connection, "org.bluez", path, IFACE_CHARACTERISTIC).map_err(|e| {
        io::Error::other(format!("cannot address FFE0 command characteristic: {e}"))
    })?;
    let mut options = HashMap::<&str, Value<'_>>::new();
    match write_type {
        BleWriteType::Command => {
            options.insert("type", Value::from("command"));
        }
        BleWriteType::Request => {
            options.insert("type", Value::from("request"));
        }
    }
    proxy
        .call::<_, _, ()>("WriteValue", &(BLE_ENABLE.to_vec(), options))
        .map_err(|e| io::Error::other(format!("BlueZ vendor-mode write failed: {e}")))
}

fn confirm(transport: &str) -> io::Result<()> {
    let expected = format!("ACTIVATE {transport} VENDOR MODE");
    println!(
        "This changes the remote's input mode temporarily. Afsun will not emit synthetic input or edit configuration."
    );
    println!("Type exactly `{expected}` to continue, or press Enter to cancel:");
    io::stdout().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    if answer.trim() != expected {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "vendor-mode activation cancelled",
        ));
    }
    Ok(())
}

fn open_keyboard_grab(path: &Path, expected_parent: &Path) -> io::Result<RawDevice> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let mut keyboard = RawDevice::from_fd(OwnedFd::from(file))?;
    verify_opened_keyboard(&keyboard, expected_parent)?;
    if keyboard.get_key_state()?.iter().next().is_some() {
        return Err(io::Error::other(
            "release all remote buttons before vendor-mode capture",
        ));
    }
    keyboard.grab().map_err(|e| {
        io::Error::other(format!(
            "remote keyboard is already grabbed by Afsun or another driver: {e}"
        ))
    })?;
    verify_opened_keyboard(&keyboard, expected_parent)?;
    if keyboard.get_key_state()?.iter().next().is_some() {
        return Err(io::Error::other(
            "a remote key became held while the diagnostic acquired its interface",
        ));
    }
    Ok(keyboard)
}

fn verify_opened_keyboard(keyboard: &RawDevice, expected_parent: &Path) -> io::Result<()> {
    let actual = super::remote::linux::sys_path(keyboard)?;
    if !actual.ancestors().any(|path| path == expected_parent) {
        return Err(io::Error::other(format!(
            "opened keyboard interface {} is outside the verified remote parent {}",
            actual.display(),
            expected_parent.display()
        )));
    }
    Ok(())
}

fn open_usb_target(target: &UsbTarget) -> io::Result<(File, RawDevice)> {
    let fresh = usb_target_for(Some(&target.usb))?;
    if target.hid != fresh.hid
        || target.raw_node != fresh.raw_node
        || target.keyboard_node != fresh.keyboard_node
        || target.usb != fresh.usb
    {
        return Err(io::Error::other(
            "USB ACK05 interface changed during verification",
        ));
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&target.raw_node)
        .map_err(|error| {
            io::Error::other(format!(
                "cannot open verified vendor interface {} read/write: {error}",
                target.raw_node.display()
            ))
        })?;
    file.try_lock().map_err(|error| {
        io::Error::other(format!(
            "vendor interface is busy in another diagnostic or driver: {error}"
        ))
    })?;
    let node_name = target
        .raw_node
        .file_name()
        .ok_or(io::ErrorKind::InvalidData)?;
    let opened_hid = fs::canonicalize(
        Path::new("/sys/class/hidraw")
            .join(node_name)
            .join("device"),
    )?;
    if opened_hid != target.hid {
        return Err(io::Error::other(
            "opened hidraw node no longer matches the verified vendor interface",
        ));
    }
    let keyboard = open_keyboard_grab(&target.keyboard_node, &target.usb)?;
    Ok((file, keyboard))
}

pub struct UsbVendorSession {
    raw: File,
    _keyboard: RawDevice,
    decoder: VendorDecoder,
}

impl UsbVendorSession {
    pub fn open(device: &Device) -> io::Result<Self> {
        if device.identification == Identification::Ambiguous
            || device.identity.bus != Some(3)
            || device.identity.vendor != Some(0x28bd)
            || device.identity.product != Some(0x0202)
        {
            return Err(io::Error::other("not a verified USB ACK05 device"));
        }
        let target = usb_target_for(Some(&device.parent))?;
        let (mut raw, keyboard) = open_usb_target(&target)?;
        raw.write_all(&USB_ENABLE).map_err(|error| {
            io::Error::other(format!("USB vendor-mode activation failed: {error}"))
        })?;
        Ok(Self {
            raw,
            _keyboard: keyboard,
            decoder: VendorDecoder::default(),
        })
    }
}

impl Session for UsbVendorSession {
    fn next_input(&mut self) -> io::Result<Vec<Input>> {
        let mut bytes = [0u8; 64];
        let size = self.raw.read(&mut bytes)?;
        if size == 0 {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "USB vendor interface disconnected",
            ));
        }
        decode_transport_report(&mut self.decoder, &bytes[..size], 32, "USB")
    }
}

impl AsRawFd for UsbVendorSession {
    fn as_raw_fd(&self) -> i32 {
        self.raw.as_raw_fd()
    }
}

fn poll_read(file: &mut File, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
    let millis = timeout.as_millis().min(i32::MAX as u128) as i32;
    let mut descriptor = libc::pollfd {
        fd: std::os::fd::AsRawFd::as_raw_fd(file),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: descriptor points to one initialized pollfd for the duration of the call.
    let result = unsafe { libc::poll(&mut descriptor, 1, millis) };
    if result < 0 {
        return Err(io::Error::last_os_error());
    }
    if result == 0 {
        return Ok(None);
    }
    if descriptor.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
        return Err(io::Error::new(
            io::ErrorKind::NotConnected,
            "vendor HID interface disconnected",
        ));
    }
    let mut bytes = [0u8; 64];
    match file.read(&mut bytes) {
        Ok(0) => Err(io::Error::new(
            io::ErrorKind::NotConnected,
            "vendor HID interface closed",
        )),
        Ok(size) => Ok(Some(bytes[..size].to_vec())),
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
        Err(error) => Err(error),
    }
}

fn label(control: Control) -> String {
    match control {
        Control::Button(code) => BUTTONS
            .iter()
            .find(|(_, button)| *button == code)
            .map(|(name, _)| (*name).to_owned())
            .unwrap_or_else(|| format!("BTN_{code:03x}")),
        Control::Dial => "DIAL".into(),
        other => format!("{other:?}"),
    }
}

fn display_events(events: &[Input]) -> String {
    if events.is_empty() {
        return "no control edge".into();
    }
    events
        .iter()
        .map(|event| match event {
            Input::Press(control) => format!("{} press", label(*control)),
            Input::Release(control) => format!("{} release", label(*control)),
            Input::Turn(Control::Dial, direction) if *direction > 0 => "dial clockwise".into(),
            Input::Turn(Control::Dial, _) => "dial counterclockwise".into(),
            other => format!("{other:?}"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn output_frame(
    source: &str,
    decoder: &mut VendorDecoder,
    bytes: &[u8],
    started: Instant,
) -> io::Result<()> {
    let raw = bytes
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ");
    match decoder.decode(bytes) {
        Ok(frame) => {
            let report_id = bytes.first().copied().unwrap_or_default();
            let report_type = bytes.get(1).copied().unwrap_or_default();
            println!(
                "{:.6}s {source} ID={report_id:02x} type={report_type:02x} raw=[{raw}] {} held=[{}]",
                started.elapsed().as_secs_f64(),
                match frame.kind {
                    VendorFrameKind::Input => format!("INPUT · {}", display_events(&frame.events)),
                    VendorFrameKind::Heartbeat => "HEARTBEAT".into(),
                    VendorFrameKind::Unrelated => "unrelated report ignored".into(),
                },
                frame.held.join(",")
            );
        }
        Err(error) => println!(
            "{:.6}s {source} malformed raw=[{raw}] · {error}",
            started.elapsed().as_secs_f64()
        ),
    }
    io::stdout().flush()
}

fn usb_capture(seconds: u64, stopping: fn() -> bool) -> io::Result<()> {
    let target = usb_target()?;
    let (mut file, _keyboard) = open_usb_target(&target)?;
    file.write_all(&USB_ENABLE).map_err(|e| {
        io::Error::other(format!(
            "could not send the verified 32-byte HID output report: {e}"
        ))
    })?;
    println!(
        "USB vendor mode requested. This diagnostic emits no synthetic input; factory keyboard events are suppressed only on the verified remote keyboard interface."
    );
    io::stdout().flush()?;
    let started = Instant::now();
    let deadline = started + Duration::from_secs(seconds);
    let mut decoder = VendorDecoder::default();
    let result = loop {
        if stopping() {
            break Ok(());
        }
        let now = Instant::now();
        if now >= deadline {
            break Ok(());
        }
        match poll_read(&mut file, (deadline - now).min(Duration::from_millis(100))) {
            Ok(Some(bytes)) => output_frame("USB", &mut decoder, &bytes, started)?,
            Ok(None) => {}
            Err(error) => break Err(error),
        }
    };
    let releases = decoder.reset();
    if !releases.is_empty() {
        println!(
            "session ended; decoder reset: {}",
            display_events(&releases)
        );
    }
    println!("USB vendor diagnostic closed; interface and keyboard grab released.");
    println!(
        "If standard HID does not return, disconnect and reconnect the USB cable; do not change firmware or udev rules."
    );
    result
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VendorOptions {
    pub seconds: u64,
    pub activate: bool,
    pub write_type: String,
}

fn parse_usb_options(args: &[&str]) -> io::Result<VendorOptions> {
    let mut options = VendorOptions {
        seconds: 60,
        activate: false,
        write_type: String::new(),
    };
    let mut index = 0;
    while index < args.len() {
        match args[index] {
            "--activate" if !options.activate => {
                options.activate = true;
                index += 1;
            }
            "--seconds" if index + 1 < args.len() => {
                options.seconds = parse_seconds(args[index + 1])?;
                index += 2;
            }
            _ => {
                return Err(io::Error::other(
                    "usage: afsun vendor-test usb [--seconds 1..120] [--activate]",
                ));
            }
        }
    }
    Ok(options)
}

fn parse_seconds(value: &str) -> io::Result<u64> {
    value
        .parse::<u64>()
        .ok()
        .filter(|v| (1..=MAX_SECONDS).contains(v))
        .ok_or_else(|| {
            io::Error::other(format!(
                "capture duration must be from 1 to {MAX_SECONDS} seconds"
            ))
        })
}

fn parse_ble_options(args: &[&str]) -> io::Result<(VendorOptions, BleWriteType, BleReadyPolicy)> {
    let mut options = VendorOptions {
        seconds: 60,
        activate: false,
        write_type: String::new(),
    };
    let mut write_type = BleWriteType::Command;
    let mut ready_policy = BleReadyPolicy::Heartbeat;
    let mut index = 0;
    while index < args.len() {
        match args[index] {
            "--seconds" if index + 1 < args.len() => {
                options.seconds = parse_seconds(args[index + 1])?;
                index += 2;
            }
            "--write-type" if index + 1 < args.len() => {
                write_type = match args[index + 1] {
                    "command" => BleWriteType::Command,
                    "request" => BleWriteType::Request,
                    _ => return Err(io::Error::other("--write-type must be command or request")),
                };
                index += 2;
            }
            "--ready" if index + 1 < args.len() => {
                ready_policy = match args[index + 1] {
                    "heartbeat" => BleReadyPolicy::Heartbeat,
                    "immediate" => BleReadyPolicy::Immediate,
                    _ => return Err(io::Error::other("--ready must be heartbeat or immediate")),
                };
                index += 2;
            }
            _ => {
                return Err(io::Error::other(
                    "usage: afsun vendor-test bluetooth activate [--seconds 1..120] [--write-type command|request] [--ready heartbeat|immediate]",
                ));
            }
        }
    }
    options.activate = true;
    Ok((options, write_type, ready_policy))
}

pub fn command(
    args: &[&str],
    stopping: fn() -> bool,
    before_activation: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    match args {
        ["usb", rest @ ..] => {
            let options = parse_usb_options(rest)?;
            println!("{}", usb_preview()?);
            if !options.activate {
                println!(
                    "Preview only. Use `afsun vendor-test usb --activate --seconds N` to request vendor mode after typed confirmation."
                );
                return Ok(());
            }
            confirm("USB")?;
            before_activation()?;
            usb_capture(options.seconds, stopping)
        }
        ["bluetooth"] => {
            println!("{}", bluetooth_preview()?);
            Ok(())
        }
        ["bluetooth", "activate", rest @ ..] => {
            let (options, write_type, ready_policy) = parse_ble_options(rest)?;
            let (_connection, target) = discover_bluetooth()?;
            verify_ble_activation(&target, write_type)?;
            println!("{}", bluetooth_preview()?);
            println!(
                "Activation plan: subscribe to 0002 and 0003; {} before writing only 02 b0 04 00 00 00 00 00 00 00 to 0001 using {} semantics; capture for {}s. No pairing, connection, OTA, LED, group, or synthetic-input operation.",
                match ready_policy {
                    BleReadyPolicy::Heartbeat => {
                        format!("wait up to {BLE_READY_SECONDS}s for a heartbeat")
                    }
                    BleReadyPolicy::Immediate => {
                        "write immediately after both subscriptions are ready (no heartbeat gate)"
                            .into()
                    }
                },
                if write_type == BleWriteType::Command {
                    "write-without-response"
                } else {
                    "write-with-response"
                },
                options.seconds
            );
            confirm("BLUETOOTH")?;
            before_activation()?;
            bluetooth_capture(options.seconds, write_type, ready_policy, stopping)
        }
        _ => Err(io::Error::other(
            "usage: afsun vendor-test usb [--seconds 1..120] [--activate] | bluetooth | bluetooth activate [--seconds 1..120] [--write-type command|request] [--ready heartbeat|immediate]",
        )),
    }
}

fn property_proxy<'a>(
    connection: &'a Connection,
    path: &'a str,
    interface: &'a str,
) -> io::Result<Proxy<'a>> {
    zbus::blocking::proxy::Builder::<Proxy>::new(connection)
        .destination("org.bluez")
        .and_then(|builder| builder.path(path))
        .and_then(|builder| builder.interface(interface))
        .map(|builder| builder.cache_properties(BLUEZ_PROXY_CACHE))
        .and_then(|builder| builder.build())
        .map_err(|e| io::Error::other(format!("BlueZ proxy failed: {e}")))
}

fn bluetooth_capture(
    seconds: u64,
    write_type: BleWriteType,
    ready_policy: BleReadyPolicy,
    stopping: fn() -> bool,
) -> io::Result<()> {
    // Re-resolve every BlueZ and Linux identity after the confirmation prompt.
    let (connection, target) = discover_bluetooth()?;
    verify_ble_activation(&target, write_type)?;
    let snapshot = inventory::scan()?;
    let mut remote_devices = snapshot.devices.iter().filter(|device| {
        device.identity.bus == Some(5)
            && device.identity.vendor == Some(0x28bd)
            && device.identity.product == Some(0x0202)
            && device.identification != Identification::Ambiguous
    });
    let device = remote_devices.next().ok_or_else(|| {
        io::Error::other("no uniquely verified Bluetooth HID remote; refusing GATT activation")
    })?;
    if remote_devices.next().is_some() {
        return Err(io::Error::other(
            "multiple Bluetooth ACK05 HID parents; refusing activation",
        ));
    }
    let keyboard = super::bluetooth::keyboard(device)?;
    let input_identity = device
        .identity
        .serial
        .as_deref()
        .ok_or_else(|| io::Error::other("Bluetooth HID unique identifier is missing"))?;
    if !same_bluetooth_identity(&target.address, input_identity) {
        return Err(io::Error::other(
            "BlueZ address and verified Linux HID unique identifier disagree; refusing vendor activation",
        ));
    }
    let _keyboard = open_keyboard_grab(&keyboard.node, &device.parent)?;

    let (tx, rx) = mpsc::sync_channel::<BleMessage>(64);
    let mut workers = Vec::new();
    for (name, characteristic) in [
        (
            "FFE0/0002 ack",
            target.acknowledgements.as_ref().expect("verified above"),
        ),
        (
            "FFE0/0003 input",
            target.input.as_ref().expect("verified above"),
        ),
    ] {
        let worker_connection = connection.clone();
        let path = characteristic.path.clone();
        let tx = tx.clone();
        match thread::Builder::new()
            .name(format!("afsun-ack05-{}", name.replace('/', "-")))
            .spawn(move || notification_worker(worker_connection, path, name, tx))
        {
            Ok(worker) => workers.push(worker),
            Err(error) => {
                let _ = connection.clone().close();
                for worker in workers {
                    let _ = worker.join();
                }
                return Err(error);
            }
        }
    }

    let started = Instant::now();
    let mut decoder = VendorDecoder::default();
    let mut activated = false;
    let mut ready = std::collections::BTreeSet::new();
    let mut heartbeat_seen = false;
    let capture_result = (|| -> io::Result<()> {
        let ready_deadline = started + Duration::from_secs(BLE_READY_SECONDS);
        while !activated && !stopping() && Instant::now() < ready_deadline {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(BleMessage::Ready(name)) => {
                    ready.insert(name);
                }
                Ok(BleMessage::Report(name, bytes, _received_at)) => {
                    heartbeat_seen |= bytes.len() == 10
                        && bytes.first() == Some(&0x02)
                        && bytes.get(1) == Some(&0xf2);
                    output_frame(name, &mut decoder, &bytes, started)?;
                }
                Ok(BleMessage::Failed(error)) => return Err(error),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::new(
                        io::ErrorKind::NotConnected,
                        "BlueZ notification stream ended",
                    ));
                }
                Err(RecvTimeoutError::Timeout) => {
                    let connected: bool = property_proxy(&connection, &target.path, IFACE_DEVICE)?
                        .get_property("Connected")
                        .map_err(|e| {
                            io::Error::other(format!("cannot verify Bluetooth link state: {e}"))
                        })?;
                    if !connected {
                        return Err(io::Error::new(
                            io::ErrorKind::NotConnected,
                            "Bluetooth remote disconnected",
                        ));
                    }
                }
            }
            let ready_to_write =
                ready.len() == 2 && (ready_policy == BleReadyPolicy::Immediate || heartbeat_seen);
            if ready_to_write {
                println!(
                    "{:.6}s heartbeat observed after both notification subscriptions",
                    started.elapsed().as_secs_f64()
                );
                write_ble_enable(&connection, &target, write_type)?;
                println!("vendor-mode command sent once; waiting for input-state frames");
                io::stdout().flush()?;
                activated = true;
            }
        }
        if !activated && !stopping() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                match ready_policy {
                    BleReadyPolicy::Heartbeat => {
                        "no FFE0 heartbeat arrived; vendor-mode command was not sent"
                    }
                    BleReadyPolicy::Immediate => {
                        "GATT subscriptions did not become ready; vendor-mode command was not sent"
                    }
                },
            ));
        }
        let deadline = Instant::now() + Duration::from_secs(seconds);
        while activated && !stopping() && Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(BleMessage::Ready(_)) => {}
                Ok(BleMessage::Report(name, bytes, _received_at)) => {
                    output_frame(name, &mut decoder, &bytes, started)?
                }
                Ok(BleMessage::Failed(error)) => return Err(error),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::new(
                        io::ErrorKind::NotConnected,
                        "BlueZ notification stream ended",
                    ));
                }
                Err(RecvTimeoutError::Timeout) => {
                    let connected: bool = property_proxy(&connection, &target.path, IFACE_DEVICE)?
                        .get_property("Connected")
                        .map_err(|e| {
                            io::Error::other(format!("cannot verify Bluetooth link state: {e}"))
                        })?;
                    if !connected {
                        return Err(io::Error::new(
                            io::ErrorKind::NotConnected,
                            "Bluetooth remote disconnected",
                        ));
                    }
                }
            }
        }
        Ok(())
    })();
    for characteristic in [target.input.as_ref(), target.acknowledgements.as_ref()]
        .into_iter()
        .flatten()
    {
        let _ = property_proxy(&connection, &characteristic.path, IFACE_CHARACTERISTIC).and_then(
            |proxy| {
                proxy
                    .call::<_, _, ()>("StopNotify", &())
                    .map_err(|e| io::Error::other(e.to_string()))
            },
        );
    }
    let _ = connection.clone().close();
    let mut worker_failed = false;
    for worker in workers {
        worker_failed |= worker.join().is_err();
    }
    let releases = decoder.reset();
    if !releases.is_empty() {
        println!(
            "session ended; decoder reset: {}",
            display_events(&releases)
        );
    }
    println!(
        "Bluetooth vendor diagnostic closed; notifications and remote keyboard grab released."
    );
    println!(
        "If standard HID does not return, use the operating system's normal Bluetooth disconnect/reconnect flow; Afsun did not change pairing or radio settings."
    );
    if worker_failed {
        return Err(io::Error::other("Bluetooth notification worker failed"));
    }
    capture_result
}

enum BleMessage {
    Ready(&'static str),
    Report(&'static str, Vec<u8>, Instant),
    Failed(io::Error),
}

fn timestamp_dial_turns(events: Vec<Input>, received_at: Instant) -> Vec<Input> {
    events
        .into_iter()
        .map(|event| match event {
            Input::Turn(control, direction) => Input::TurnAt(control, direction, received_at),
            other => other,
        })
        .collect()
}

fn notification_worker(
    connection: Connection,
    path: String,
    name: &'static str,
    tx: mpsc::SyncSender<BleMessage>,
) {
    let result = (|| -> io::Result<()> {
        let props = property_proxy(&connection, &path, IFACE_PROPERTIES)?;
        let signals = props.receive_signal("PropertiesChanged").map_err(|error| {
            io::Error::other(format!("cannot observe {name} notifications: {error}"))
        })?;
        property_proxy(&connection, &path, IFACE_CHARACTERISTIC)?
            .call::<_, _, ()>("StartNotify", &())
            .map_err(|error| io::Error::other(format!("cannot subscribe to {name}: {error}")))?;
        tx.try_send(BleMessage::Ready(name))
            .map_err(|_| io::Error::other("GATT diagnostic output queue is unavailable"))?;
        for message in signals {
            let parsed = message
                .body()
                .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
                .map_err(|error| {
                    io::Error::other(format!("malformed {name} PropertiesChanged: {error}"))
                })?;
            if parsed.0 != IFACE_CHARACTERISTIC || !parsed.1.contains_key("Value") {
                continue;
            }
            let bytes: Vec<u8> = parsed
                .1
                .get("Value")
                .and_then(|value| value.try_clone().ok())
                .and_then(|value| value.try_into().ok())
                .ok_or_else(|| io::Error::other(format!("{name} Value is not a byte array")))?;
            let received_at = Instant::now();
            match tx.try_send(BleMessage::Report(name, bytes, received_at)) {
                Ok(()) => {}
                Err(mpsc::TrySendError::Full(_)) => {
                    return Err(io::Error::other(
                        "GATT diagnostic output queue is full; stopping safely",
                    ));
                }
                Err(mpsc::TrySendError::Disconnected(_)) => break,
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = tx.try_send(BleMessage::Failed(error));
    }
}

pub struct BluetoothVendorSession {
    reader: UnixStream,
    notifications: mpsc::Receiver<io::Result<Vec<Input>>>,
    connection: Connection,
    worker: Option<thread::JoinHandle<()>>,
    cancelled: Arc<AtomicBool>,
    _keyboard: RawDevice,
}

impl BluetoothVendorSession {
    pub fn open(device: &Device) -> io::Result<Self> {
        if device.identification == Identification::Ambiguous
            || device.identity.bus != Some(5)
            || device.identity.vendor != Some(0x28bd)
            || device.identity.product != Some(0x0202)
        {
            return Err(io::Error::other("not a verified Bluetooth ACK05 device"));
        }
        let snapshot = inventory::scan()?;
        let mut matches = snapshot.devices.iter().filter(|candidate| {
            candidate.identification == device.identification
                && candidate.identification != Identification::Ambiguous
        });
        let current = matches.next().ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotConnected, "Bluetooth remote disappeared")
        })?;
        if current.parent != device.parent || current.identity.serial != device.identity.serial {
            return Err(io::Error::other(
                "Bluetooth remote identity changed before vendor session creation",
            ));
        }
        if current.identification == Identification::Ambiguous || matches.next().is_some() {
            return Err(io::Error::other(
                "Bluetooth ACK05 identity is ambiguous before vendor session creation",
            ));
        }
        let keyboard = super::bluetooth::keyboard(current)?;
        let (connection, target) = discover_bluetooth()?;
        verify_ble_activation(&target, BleWriteType::Command)?;
        let hid_unique = current
            .identity
            .serial
            .as_deref()
            .ok_or_else(|| io::Error::other("Bluetooth HID unique identifier is missing"))?;
        if !same_bluetooth_identity(&target.address, hid_unique) {
            return Err(io::Error::other(
                "BlueZ address and verified Linux HID unique identifier disagree",
            ));
        }
        let grab = open_keyboard_grab(&keyboard.node, &current.parent)?;
        let (reader, writer) = UnixStream::pair()?;
        reader.set_nonblocking(true)?;
        writer.set_nonblocking(true)?;
        let (input_tx, notifications) = mpsc::channel();
        let (ble_tx, ble_rx) = mpsc::sync_channel(64);
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_connection = connection.clone();
        let worker_target = target.clone();
        let worker_cancelled = Arc::clone(&cancelled);
        let worker = thread::Builder::new()
            .name("afsun-ack05-bluetooth-session".into())
            .spawn(move || {
                let _ = bluetooth_vendor_worker(
                    worker_connection,
                    worker_target,
                    worker_cancelled,
                    ble_rx,
                    ble_tx,
                    input_tx.clone(),
                    writer,
                );
            })?;
        // Keep the keyboard grab separate from the D-Bus worker. It is dropped
        // with the session on disable, error, disconnect, or daemon shutdown.
        Ok(Self {
            reader,
            notifications,
            connection,
            worker: Some(worker),
            cancelled,
            _keyboard: grab,
        })
    }
}

impl BluetoothVendorSession {
    fn wake_input(&mut self) -> io::Result<Vec<Input>> {
        let mut wake = [0u8; 1];
        self.reader.read_exact(&mut wake)?;
        let mut events = Vec::new();
        loop {
            match self.notifications.try_recv() {
                Ok(Ok(mut next)) => events.append(&mut next),
                Ok(Err(error)) => return Err(error),
                Err(mpsc::TryRecvError::Disconnected) if events.is_empty() => {
                    return Err(io::Error::new(
                        io::ErrorKind::NotConnected,
                        "Bluetooth vendor notification stream ended",
                    ));
                }
                Err(mpsc::TryRecvError::Disconnected | mpsc::TryRecvError::Empty) => break,
            }
        }
        Ok(events)
    }
}

impl Session for BluetoothVendorSession {
    fn next_input(&mut self) -> io::Result<Vec<Input>> {
        self.wake_input()
    }
}

impl AsRawFd for BluetoothVendorSession {
    fn as_raw_fd(&self) -> i32 {
        self.reader.as_raw_fd()
    }
}

impl Drop for BluetoothVendorSession {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        let _ = self.connection.clone().close();
        if self
            .worker
            .take()
            .is_some_and(|worker| worker.join().is_err())
        {
            eprintln!("afsun: Bluetooth vendor session worker terminated unexpectedly");
        }
    }
}

fn bluetooth_vendor_worker(
    connection: Connection,
    target: BluetoothTarget,
    cancelled: Arc<AtomicBool>,
    rx: mpsc::Receiver<BleMessage>,
    ble_tx: mpsc::SyncSender<BleMessage>,
    tx: mpsc::Sender<io::Result<Vec<Input>>>,
    mut waker: UnixStream,
) -> io::Result<()> {
    let mut listeners = Vec::new();
    for (name, characteristic) in [
        (
            "FFE0/0002 ack",
            target
                .acknowledgements
                .as_ref()
                .ok_or(io::ErrorKind::NotFound)?,
        ),
        (
            "FFE0/0003 input",
            target.input.as_ref().ok_or(io::ErrorKind::NotFound)?,
        ),
    ] {
        let listener_connection = connection.clone();
        let path = characteristic.path.clone();
        let listener_tx = ble_tx.clone();
        listeners.push(
            thread::Builder::new()
                .name(format!("afsun-ack05-{}", name.replace('/', "-")))
                .spawn(move || notification_worker(listener_connection, path, name, listener_tx))?,
        );
    }
    let result = (|| -> io::Result<()> {
        let started = Instant::now();
        let deadline = started + Duration::from_secs(BLE_READY_SECONDS);
        let mut subscribed = std::collections::BTreeSet::new();
        let mut heartbeat_seen = false;
        let mut activated = false;
        let mut decoder = VendorDecoder::default();
        while !cancelled.load(Ordering::Acquire) {
            if !activated && Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "no heartbeat after both FFE0 subscriptions; vendor activation did not occur",
                ));
            }
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(BleMessage::Ready(name)) => {
                    subscribed.insert(name);
                }
                Ok(BleMessage::Report(name, bytes, received_at)) => {
                    heartbeat_seen |= bytes.first() == Some(&0x02) && bytes.get(1) == Some(&0xf2);
                    if activated && name == "FFE0/0003 input" {
                        if bytes.first() != Some(&0x02)
                            || !matches!(bytes.get(1), Some(0xf0 | 0xf2))
                        {
                            continue;
                        }
                        let events =
                            decode_transport_report(&mut decoder, &bytes, 10, "Bluetooth")?;
                        if !events.is_empty() {
                            let events = timestamp_dial_turns(events, received_at);
                            tx.send(Ok(events)).map_err(|_| {
                                io::Error::new(
                                    io::ErrorKind::BrokenPipe,
                                    "Bluetooth vendor session receiver closed",
                                )
                            })?;
                            let _ = waker.write(&[1]);
                        }
                    }
                }
                Ok(BleMessage::Failed(error)) => return Err(error),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::new(
                        io::ErrorKind::NotConnected,
                        "Bluetooth GATT notification stream ended",
                    ));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let connected: bool = property_proxy(&connection, &target.path, IFACE_DEVICE)?
                        .get_property("Connected")
                        .map_err(|error| io::Error::other(error.to_string()))?;
                    if !connected {
                        return Err(io::Error::new(
                            io::ErrorKind::NotConnected,
                            "Bluetooth ACK05 disconnected",
                        ));
                    }
                }
            }
            if !activated && subscribed.len() == 2 && heartbeat_seen {
                write_ble_enable(&connection, &target, BleWriteType::Command)?;
                activated = true;
            }
        }
        Ok(())
    })();
    if let Err(error) = &result {
        let _ = tx.send(Err(io::Error::new(error.kind(), error.to_string())));
        let _ = waker.write(&[1]);
    }
    for characteristic in [target.input.as_ref(), target.acknowledgements.as_ref()]
        .into_iter()
        .flatten()
    {
        let _ = property_proxy(&connection, &characteristic.path, IFACE_CHARACTERISTIC).and_then(
            |proxy| {
                proxy
                    .call::<_, _, ()>("StopNotify", &())
                    .map_err(|error| io::Error::other(error.to_string()))
            },
        );
    }
    let _ = connection.clone().close();
    for listener in listeners {
        let _ = listener.join();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bluez_property_reads_bypass_unbounded_cache_and_use_method_timeout() {
        assert_eq!(BLUEZ_METHOD_TIMEOUT, Duration::from_secs(2));
        assert!(BLUEZ_METHOD_TIMEOUT < Duration::from_secs(10));
        assert_eq!(BLUEZ_PROXY_CACHE, CacheProperties::No);
    }

    fn frame(low: u8, high: u8, dial: u8) -> [u8; 10] {
        [0x02, 0xf0, low, high, 0, 0, 0, dial, 0, 0]
    }

    #[test]
    fn all_eleven_wire_bits_map_to_independent_physical_buttons() {
        let mut decoder = VendorDecoder::default();
        // K1,K2,K3,K5,K6,K7,K4,K8 in byte 2; K9,K10,K11 in byte 3.
        let expected = [
            ("K1", 1),
            ("K2", 2),
            ("K3", 3),
            ("K5", 5),
            ("K6", 6),
            ("K7", 7),
            ("K4", 4),
            ("K8", 8),
            ("K9", 9),
            ("K10", 10),
            ("K11 center", 11),
        ];
        let masks = [
            (0x01, 0),
            (0x02, 0),
            (0x04, 0),
            (0x08, 0),
            (0x10, 0),
            (0x20, 0),
            (0x40, 0),
            (0x80, 0),
            (0, 0x01),
            (0, 0x02),
            (0, 0x04),
        ];
        for (index, (low, high)) in masks.into_iter().enumerate() {
            let decoded = decoder.decode(&frame(low, high, 0)).unwrap();
            assert_eq!(
                decoded.events,
                vec![Input::Press(Control::Button(expected[index].1))],
                "{}",
                expected[index].0
            );
            assert_eq!(decoded.held, vec![expected[index].0]);
            let released = decoder.decode(&frame(0, 0, 0)).unwrap();
            assert_eq!(
                released.events,
                vec![Input::Release(Control::Button(expected[index].1))]
            );
        }
    }

    #[test]
    fn usb_and_bluetooth_report_envelopes_share_control_state_but_keep_lengths() {
        let short = frame(0, 0x04, 1);
        let mut usb = [0u8; 32];
        usb[..short.len()].copy_from_slice(&short);
        let mut usb_decoder = VendorDecoder::default();
        let mut bt_decoder = VendorDecoder::default();
        assert_eq!(
            decode_transport_report(&mut usb_decoder, &usb, 32, "USB").unwrap(),
            [
                Input::Press(Control::Button(11)),
                Input::Turn(Control::Dial, 1)
            ]
        );
        assert_eq!(
            decode_transport_report(&mut bt_decoder, &short, 10, "Bluetooth").unwrap(),
            [
                Input::Press(Control::Button(11)),
                Input::Turn(Control::Dial, 1)
            ]
        );
        assert_eq!(
            decode_transport_report(&mut usb_decoder, &usb[..10], 32, "USB")
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(
            decode_transport_report(&mut bt_decoder, &usb, 10, "Bluetooth")
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn usb_and_bluetooth_vendor_center_press_release_and_dial_directions_match() {
        let exercise = |transport: &str, expected_len: usize| {
            let mut decoder = VendorDecoder::default();
            let mut observed = Vec::new();
            for report in [
                frame(0, 0x04, 0x01), // K11 down and clockwise
                frame(0, 0x04, 0x02), // held K11 and counterclockwise
                frame(0, 0, 0),       // K11 up
            ] {
                let report = if expected_len == 32 {
                    let mut padded = vec![0; expected_len];
                    padded[..report.len()].copy_from_slice(&report);
                    padded
                } else {
                    report.to_vec()
                };
                let inputs =
                    decode_transport_report(&mut decoder, &report, expected_len, transport)
                        .unwrap();
                observed.extend(inputs.into_iter().map(|input| match input {
                    Input::Turn(Control::Dial, direction) => (
                        if direction > 0 { "+" } else { "-" }.to_owned(),
                        "turn".to_owned(),
                    ),
                    input @ (Input::Press(_) | Input::Release(_)) => {
                        let (control, down) = super::super::binding(input).unwrap();
                        (control.to_owned(), down.to_string())
                    }
                    _ => panic!("unexpected vendor input: {input:?}"),
                }));
            }
            observed
        };

        let expected = vec![
            ("DIAL_PRESS".into(), "true".into()),
            ("+".into(), "turn".into()),
            ("-".into(), "turn".into()),
            ("DIAL_PRESS".into(), "false".into()),
        ];
        assert_eq!(exercise("USB", 32), expected);
        assert_eq!(exercise("Bluetooth", 10), expected);
    }

    #[test]
    fn simultaneous_buttons_emit_ordered_edges_and_hold_state() {
        let mut decoder = VendorDecoder::default();
        let first = decoder.decode(&frame(0x81, 0x05, 0)).unwrap();
        assert_eq!(
            first.events,
            vec![
                Input::Press(Control::Button(1)),
                Input::Press(Control::Button(8)),
                Input::Press(Control::Button(9)),
                Input::Press(Control::Button(11)),
            ]
        );
        assert_eq!(first.held, vec!["K1", "K8", "K9", "K11 center"]);
        let same = decoder.decode(&frame(0x81, 0x05, 0)).unwrap();
        assert!(same.events.is_empty());
        let released = decoder.decode(&frame(0x80, 0x04, 0)).unwrap();
        assert_eq!(
            released.events,
            vec![
                Input::Release(Control::Button(1)),
                Input::Release(Control::Button(9))
            ]
        );
    }

    #[test]
    fn heartbeat_is_distinct_and_does_not_change_button_state() {
        let mut decoder = VendorDecoder::default();
        decoder.decode(&frame(0x01, 0, 0)).unwrap();
        let heartbeat = decoder
            .decode(&[0x02, 0xf2, 1, 60, 0, 0, 0, 0, 0, 0])
            .unwrap();
        assert_eq!(heartbeat.kind, VendorFrameKind::Heartbeat);
        assert!(heartbeat.events.is_empty());
        assert_eq!(heartbeat.held, vec!["K1"]);
    }

    #[test]
    fn dial_directions_are_normalized_without_button_state_changes() {
        let mut decoder = VendorDecoder::default();
        assert_eq!(
            decoder.decode(&frame(0, 0, 1)).unwrap().events,
            vec![Input::Turn(Control::Dial, 1)]
        );
        assert_eq!(
            decoder.decode(&frame(0, 0, 2)).unwrap().events,
            vec![Input::Turn(Control::Dial, -1)]
        );
        assert!(decoder.decode(&frame(0, 0, 0)).unwrap().events.is_empty());
    }

    #[test]
    fn bluetooth_vendor_dial_reports_keep_notification_receipt_time() {
        let received_at = Instant::now();
        let events = timestamp_dial_turns(
            vec![
                Input::Press(Control::Button(1)),
                Input::Turn(Control::Dial, -1),
            ],
            received_at,
        );
        assert_eq!(
            events,
            [
                Input::Press(Control::Button(1)),
                Input::TurnAt(Control::Dial, -1, received_at)
            ]
        );
    }

    #[test]
    fn malformed_incomplete_and_unrelated_frames_are_handled() {
        let mut decoder = VendorDecoder::default();
        assert_eq!(
            decoder.decode(&[]).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(
            decoder.decode(&[2, 0xf0, 0]).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
        assert_eq!(
            decoder.decode(&[2, 0xf2]).unwrap().kind,
            VendorFrameKind::Heartbeat
        );
        assert_eq!(
            decoder.decode(&[2, 0x99, 0, 0, 0, 0, 0, 0]).unwrap().kind,
            VendorFrameKind::Unrelated
        );
        assert_eq!(
            decoder
                .decode(&[1, 0xf0, 0, 0, 0, 0, 0, 0])
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn vendor_center_transitions_normalize_to_dial_press_and_use_existing_engine_action() {
        use crate::engine::Engine;

        let mut decoder = VendorDecoder::default();
        let press = decoder.decode(&frame(0, 0x04, 0)).unwrap();
        assert_eq!(press.events, [Input::Press(Control::Button(11))]);
        let (control, down) =
            super::super::binding(press.events.into_iter().next().unwrap()).unwrap();
        assert_eq!((control, down), ("DIAL_PRESS", true));

        let mut engine = Engine::new(crate::config::Config::initial().unwrap());
        let before = engine.status();
        engine.press(control, 100).unwrap();
        assert_ne!(engine.status(), before, "dial.next_mode must execute");
        engine.up(control);
        let release = decoder.decode(&frame(0, 0, 0)).unwrap();
        assert_eq!(release.events, [Input::Release(Control::Button(11))]);
        assert_eq!(
            super::super::binding(release.events.into_iter().next().unwrap()).unwrap(),
            ("DIAL_PRESS", false)
        );
    }

    #[test]
    fn disconnect_reset_releases_held_buttons_and_clears_state() {
        let mut decoder = VendorDecoder::default();
        decoder.decode(&frame(0x01, 0x04, 0)).unwrap();
        assert_eq!(
            decoder.reset(),
            vec![
                Input::Release(Control::Button(1)),
                Input::Release(Control::Button(11))
            ]
        );
        assert!(decoder.reset().is_empty());
        assert!(decoder.decode(&frame(0, 0, 0)).unwrap().events.is_empty());
    }

    #[test]
    fn capture_duration_bounds_and_ble_write_type_are_validated() {
        assert!(parse_seconds("1").is_ok());
        assert!(parse_seconds("120").is_ok());
        assert!(parse_seconds("0").is_err());
        assert!(parse_seconds("121").is_err());
        assert_eq!(
            parse_ble_options(&["--write-type", "command"]).unwrap().1,
            BleWriteType::Command
        );
        assert_eq!(
            parse_ble_options(&["--write-type", "request"]).unwrap().1,
            BleWriteType::Request
        );
        assert!(parse_ble_options(&["--write-type", "unknown"]).is_err());
        assert_eq!(parse_ble_options(&[]).unwrap().2, BleReadyPolicy::Heartbeat);
        assert_eq!(
            parse_ble_options(&["--ready", "immediate"]).unwrap().2,
            BleReadyPolicy::Immediate
        );
        assert!(parse_ble_options(&["--ready", "guess"]).is_err());
    }

    #[test]
    fn usb_endpoint_addresses_are_always_interpreted_as_hexadecimal() {
        assert_eq!(endpoint_direction("81"), Some("IN"));
        assert_eq!(endpoint_direction("0x81"), Some("IN"));
        assert_eq!(endpoint_direction("01"), Some("OUT"));
        assert_eq!(endpoint_direction("0X01"), Some("OUT"));
        assert_eq!(endpoint_direction("not-an-address"), None);
    }

    #[test]
    fn bluetooth_activation_requires_matching_current_bluez_and_hid_identity() {
        assert!(same_bluetooth_identity(
            "AA:BB:CC:DD:EE:FF",
            "aa:bb:cc:dd:ee:ff"
        ));
        assert!(!same_bluetooth_identity(
            "AA:BB:CC:DD:EE:FF",
            "aa:bb:cc:dd:ee:fd"
        ));
        assert!(!same_bluetooth_identity("unavailable", "aa:bb:cc:dd:ee:ff"));
    }
}
