use super::bluetooth;
use super::inventory::{
    self, Control, Device, Driver, Identification, Input, Interface, Inventory, Session,
};
pub(super) mod linux;
use evdev::{KeyCode, raw_stream::RawDevice};
use linux::{Reader, is_remote, open_remote, raw_node, sys_path};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{self, Read},
    os::fd::AsRawFd,
    path::PathBuf,
};

fn require_idle(keys: &RawDevice) -> io::Result<()> {
    let held: Vec<_> = keys.get_key_state()?.iter().collect();
    if !held.is_empty() {
        return Err(io::Error::other(format!(
            "remote still reports {held:?} held. Release the controls or reconnect the remote, then retry."
        )));
    }
    Ok(())
}

pub struct RemoteDriver;

type Nodes = (PathBuf, PathBuf);

pub fn verified(device: &Device) -> io::Result<Vec<Nodes>> {
    let id = &device.identity;
    if (id.bus, id.vendor, id.product) != (Some(3), Some(0x28bd), Some(0x0202)) {
        return Ok(vec![]);
    }
    let mut result = vec![];
    for interface in &device.interfaces {
        let Some(hid) = interface.sysfs.ancestors().nth(2) else {
            continue;
        };
        if !is_remote(hid)
            || !interface
                .capabilities
                .keys_and_buttons
                .as_ref()
                .is_some_and(|keys| keys.contains(&Control::Key(KeyCode::KEY_Z.0)))
        {
            continue;
        }
        if super::matches_descriptor(
            hid,
            include_str!("../../docs/hardware/descriptors/usb-0.hex"),
        )? {
            result.push((interface.node.clone(), hid.to_owned()));
        }
    }
    Ok(result)
}

pub fn remote_nodes() -> io::Result<Vec<Nodes>> {
    let mut nodes = vec![];
    for device in inventory::scan()?.devices {
        nodes.extend(verified(&device)?);
    }
    nodes.sort();
    Ok(nodes)
}

impl RemoteDriver {
    pub fn reserved(d: &Device) -> bool {
        (d.identity.vendor, d.identity.product) == (Some(0x28bd), Some(0x0202))
            || d.interfaces.iter().any(|i| is_remote(&i.sysfs))
    }
    pub const BLUETOOTH_ID: &'static str = "bluetooth-28bd-0202";
    pub const BLUETOOTH_MODEL: &'static str = "0005-28bd-0202";
    pub const MODEL: &'static str = "0003-28bd-0202";
    pub fn managed_interface(device: &Device) -> io::Result<Nodes> {
        if device.identification == Identification::Ambiguous {
            return Err(io::Error::other("ambiguous device identity"));
        }
        if device.identity.bus == Some(5) {
            return Ok((
                bluetooth::keyboard(device)?.node.clone(),
                raw_node(&device.parent)?,
            ));
        }
        let mut nodes = verified(device)?;
        if nodes.len() != 1 {
            return Err(io::Error::other(
                "expected exactly one verified keyboard interface",
            ));
        }
        let (event, hid) = nodes.pop().unwrap();
        Ok((event, raw_node(&hid)?))
    }

    /// Resolve only the verified Bluetooth keyboard event interface. Vendor
    /// GATT acquisition does not require opening the standard HID report node.
    pub fn bluetooth_keyboard_node(device: &Device) -> io::Result<PathBuf> {
        Ok(bluetooth::keyboard(device)?.node.clone())
    }

    pub fn unique_nodes() -> io::Result<Option<Nodes>> {
        Ok(Self::select(&inventory::scan()?)?.map(|(_, nodes)| nodes))
    }

    /// Revalidate a previous selection after a fresh scan. Only use the
    /// new interface for opening, even if the old node still exists.
    pub fn resolve<'a>(
        expected: &Device,
        snapshot: &'a Inventory,
    ) -> io::Result<(&'a Interface, PathBuf)> {
        let current = Self::current(expected, snapshot)?;
        Self::interface(current)
    }
    fn current<'a>(expected: &Device, snapshot: &'a Inventory) -> io::Result<&'a Device> {
        let mut matches = snapshot
            .devices
            .iter()
            .filter(|d| d.identification == expected.identification);
        let current = matches.next().ok_or(io::ErrorKind::NotFound)?;
        if matches.next().is_some() || current.identification == Identification::Ambiguous {
            return Err(io::Error::other("ambiguous remote identity"));
        }
        Ok(current)
    }
    fn interface(current: &Device) -> io::Result<(&Interface, PathBuf)> {
        if current.identity.bus == Some(5) {
            let keys = bluetooth::keyboard(current)?;
            raw_node(&current.parent)?;
            return Ok((keys, current.parent.clone()));
        }
        let mut nodes = verified(current)?;
        if nodes.len() != 1 {
            return Err(io::Error::other("expected one verified remote interface"));
        }
        let (path, hid) = nodes.pop().unwrap();
        let interface = current
            .interfaces
            .iter()
            .find(|i| i.node == path)
            .ok_or(io::ErrorKind::NotFound)?;
        Ok((interface, hid))
    }

    /// Resolve a single verified interface without opening any input stream.
    pub fn select(snapshot: &Inventory) -> io::Result<Option<(&Device, Nodes)>> {
        let mut selected = None;
        for device in &snapshot.devices {
            for nodes in verified(device)? {
                if selected.is_some() || device.identification == Identification::Ambiguous {
                    return Err(io::Error::other(
                        "ambiguous remote identity or keyboard interface",
                    ));
                }
                selected = Some((device, nodes));
            }
        }
        Ok(selected)
    }
}

impl Driver for RemoteDriver {
    const ID: &'static str = "usb-28bd-0202";
    type Session = Remote;

    fn supports(device: &Device) -> bool {
        if device.identity.bus == Some(5) {
            return bluetooth::probe(device).is_ok();
        }
        verified(device).is_ok_and(|nodes| nodes.len() == 1)
    }

    fn open(device: &Device) -> io::Result<Remote> {
        Remote::open_verified(device, &inventory::scan()?)
    }
}

impl Remote {
    fn open_verified(device: &Device, snapshot: &Inventory) -> io::Result<Self> {
        let current = RemoteDriver::current(device, snapshot)?;
        let (expected, hid) = RemoteDriver::interface(current)?;
        if current.identity.bus == Some(5) {
            let (raw, node) = bluetooth::open_raw(current, false)?;
            let keys = super::evdev_io::acquire_on_bus(expected, 5)?;
            return Self::start_bluetooth(raw, Some(keys), node);
        }
        let Reader::Events(mut keys) = open_remote(&expected.node)? else {
            unreachable!()
        };
        if sys_path(&keys)?.parent() != Some(expected.sysfs.as_path())
            || !keys
                .supported_keys()
                .is_some_and(|s| s.contains(KeyCode::KEY_Z))
        {
            return Err(io::Error::other("unexpected remote node"));
        }
        let raw_path = raw_node(&hid)?;
        require_idle(&keys)?;
        keys.grab()?;
        require_idle(&keys)?;
        let Reader::Reports(raw) = open_remote(&raw_path)? else {
            unreachable!()
        };
        if !sys_path(&raw)?.starts_with(&hid) {
            return Err(io::Error::other("device changed"));
        }
        Ok(Remote {
            _grab: Some(keys),
            raw,
            decoder: Decoder::default(),
            neutral: false,
            bluetooth_node: None,
        })
    }
}

/// The file descriptors own the grab and raw stream. Closing the evdev
/// descriptor also releases the grab on every early return from open.
pub struct Remote<R = File> {
    _grab: Option<RawDevice>,
    raw: R,
    bluetooth_node: Option<PathBuf>,
    decoder: Decoder,
    neutral: bool,
}

impl Remote {
    pub fn connect() -> io::Result<Option<Self>> {
        let snapshot = inventory::scan()?;
        let Some((device, _)) = RemoteDriver::select(&snapshot)? else {
            return Ok(None);
        };
        let fresh = inventory::scan()?;
        RemoteDriver::select(&fresh)?.ok_or(io::ErrorKind::NotFound)?;
        Self::open_verified(device, &fresh).map(Some)
    }
    pub fn fd(&self) -> i32 {
        self.raw.as_raw_fd()
    }
    pub fn reset(&mut self) {
        self.decoder = Decoder::default();
        self.neutral = false;
    }
    pub fn neutral(&self) -> bool {
        self.neutral
    }
}

impl<R: Read> Remote<R> {
    fn start_bluetooth(mut raw: R, keys: Option<RawDevice>, node: PathBuf) -> io::Result<Self> {
        // Never replay factory shortcuts queued before exclusive ownership.
        match raw.read(&mut [0; 64]) {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
            Err(e) => return Err(bluetooth::read_error(e, &node)),
            Ok(_) => return Err(io::Error::other("Bluetooth remote busy during acquisition")),
        }
        Ok(Remote {
            _grab: keys,
            raw,
            bluetooth_node: Some(node),
            decoder: Decoder::default(),
            neutral: false,
        })
    }
}

impl<R: Read> Session for Remote<R> {
    fn next_input(&mut self) -> io::Result<Vec<Input>> {
        let mut b = [0; 64];
        let n = self
            .raw
            .read(&mut b)
            .map_err(|e| match &self.bluetooth_node {
                Some(node) => bluetooth::read_error(e, node),
                None => e,
            })?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if self.bluetooth_node.is_some() && b[0] != 6 {
            return Ok(vec![]);
        }
        self.neutral = b[..n] == [6, 0, 0, 0, 0, 0, 0, 0];
        self.decoder.inputs(&b[..n])
    }
}

const BUTTONS: [&str; 11] = [
    "K1",
    "K2",
    "K3",
    "K4",
    "K5",
    "K6",
    "K7",
    "K8",
    "K9",
    "K10",
    "DIAL_PRESS",
];

/// Translate this driver's physical button ordinals to version 1 bindings.
pub fn binding(input: Input) -> io::Result<(&'static str, bool)> {
    match input {
        Input::Press(Control::Button(n @ 1..=11)) | Input::Release(Control::Button(n @ 1..=11)) => {
            Ok((BUTTONS[n as usize - 1], matches!(input, Input::Press(_))))
        }
        Input::Turn(Control::Dial, 1) => Ok(("+", true)),
        Input::Turn(Control::Dial, -1) => Ok(("-", true)),
        Input::TurnAt(Control::Dial, direction, _) if direction > 0 => Ok(("+", true)),
        Input::TurnAt(Control::Dial, direction, _) if direction < 0 => Ok(("-", true)),
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

#[derive(Default)]
pub struct Decoder {
    held: BTreeSet<u16>,
}
impl Decoder {
    /// Compatibility view for the control diagnostic.
    pub fn decode(&mut self, bytes: &[u8]) -> io::Result<Vec<(&'static str, bool)>> {
        self.inputs(bytes)?.into_iter().map(binding).collect()
    }

    // Neutral snapshots are indistinguishable from ordinary key releases.
    pub fn inputs(&mut self, b: &[u8]) -> io::Result<Vec<Input>> {
        if b.first() != Some(&6) {
            return Ok(vec![]);
        }
        if b.len() != 8 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid keyboard report length",
            ));
        }
        let mut next = BTreeSet::new();
        let mut changes = vec![];
        let mut remaining = b[1];
        let mut turn = None;
        for &usage in &b[2..] {
            let (key, mask) = match usage {
                0 => continue,
                0x1d if b[1] & 3 == 3 => (9, 3),
                0x1d => (1, 1),
                0x12 => (3, 1),
                0x2c => (4, 0),
                0x11 => (6, 1),
                0x3e => (8, 0),
                0x16 => (10, 1),
                0x56 | 0x57 if b[1] & 1 != 0 => {
                    remaining &= !1;
                    turn = Some(if usage == 0x57 { 1 } else { -1 });
                    continue;
                }
                _ => continue,
            };
            if b[1] & mask == mask {
                next.insert(key);
                remaining &= !mask;
            }
        }
        for (bit, key) in [(1, 5), (2, 2), (4, 7)] {
            if remaining & bit != 0 {
                next.insert(key);
            }
        }
        // Preserve the original lexical order (K10 follows K1).
        const ORDER: [u16; 10] = [1, 10, 2, 3, 4, 5, 6, 7, 8, 9];
        for key in ORDER {
            if self.held.contains(&key) && !next.contains(&key) {
                changes.push(Input::Release(Control::Button(key)));
            }
        }
        for key in ORDER {
            if next.contains(&key) && !self.held.contains(&key) {
                changes.push(Input::Press(Control::Button(key)));
            }
        }
        self.held = next;
        if let Some(step) = turn {
            changes.push(Input::Turn(Control::Dial, step))
        }
        Ok(changes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::{Config, DEFAULT},
        engine::Engine,
    };
    use Control::{Button, Dial};
    use Input::{Press, Release, Turn};
    use std::collections::VecDeque;

    struct Reports(VecDeque<Vec<u8>>);
    impl Read for Reports {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let frame = self.0.pop_front().unwrap_or_default();
            buf[..frame.len()].copy_from_slice(&frame);
            Ok(frame.len())
        }
    }
    fn replay(frames: impl IntoIterator<Item = Vec<u8>>) -> Remote<Reports> {
        Remote {
            _grab: None,
            raw: Reports(frames.into_iter().collect()),
            decoder: Decoder::default(),
            neutral: false,
            bluetooth_node: None,
        }
    }

    #[test]
    fn snapshots_preserve_lexical_release_press_and_turn_order() {
        let first = vec![6, 1, 0x16, 0x1d, 0x2c, 0, 0, 0];
        let second = vec![6, 1, 0x57, 0x3e, 0x12, 0, 0, 0];
        let mut remote = replay([
            first.clone(),
            first.clone(),
            vec![9, 1],
            second.clone(),
            second,
            vec![6, 0, 0, 0, 0, 0, 0, 0],
        ]);
        let initial = [Press(Button(1)), Press(Button(10)), Press(Button(4))];
        assert_eq!(remote.next_input().unwrap(), initial);
        assert!(remote.next_input().unwrap().is_empty());
        assert!(remote.next_input().unwrap().is_empty());
        assert_eq!(
            remote.next_input().unwrap(),
            [
                Release(Button(1)),
                Release(Button(10)),
                Release(Button(4)),
                Press(Button(3)),
                Press(Button(8)),
                Turn(Dial, 1)
            ]
        );
        assert_eq!(remote.next_input().unwrap(), [Turn(Dial, 1)]);
        assert_eq!(
            remote.next_input().unwrap(),
            [Release(Button(3)), Release(Button(8))]
        );
        assert_eq!(
            remote.next_input().unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
        assert_eq!(replay([first]).next_input().unwrap(), initial);
    }

    #[test]
    fn configured_dial_replay_accepts_exact_boundary_and_repeated_turns() {
        let mut engine = Engine::new(Config::parse(DEFAULT).unwrap());
        let sequence = [
            (0, 0x57, true),
            (1, 0x57, true),
            (10000, 0x56, false),
            (10001, 0x56, true),
            (10002, 0x57, false),
            (20001, 0x57, true),
        ];
        let mut remote = replay(sequence.map(|(_, usage, _)| vec![6, 1, usage, 0, 0, 0, 0, 0]));
        for (us, usage, accepted) in sequence {
            let batch = remote.next_input().unwrap();
            assert_eq!(batch.len(), 1);
            let (key, down) = binding(batch.into_iter().next().unwrap()).unwrap();
            assert!(down);
            let action = engine.activate(key, us).unwrap();
            assert_eq!(action.is_some(), accepted);
            if let Some((name, events)) = action {
                assert_eq!(
                    name,
                    if usage == 0x57 {
                        "Ctrl+KPPlus"
                    } else {
                        "Ctrl+KPMinus"
                    }
                );
                assert_eq!(events.len(), 4);
            }
        }
        assert!(engine.release_all().is_empty());
    }

    fn bt_replay(frames: impl IntoIterator<Item = Vec<u8>>) -> Remote<Reports> {
        let mut r = replay(frames);
        r.bluetooth_node = Some("offline".into());
        r
    }

    #[test]
    fn captured_bluetooth_trace_matches_usb_and_filters_each_turn_once() {
        let trace: Vec<_> = include_str!("../../tests/fixtures/bluetooth-remote.hex")
            .lines()
            .map(|line| {
                let (time, hex) = line.split_once(' ').unwrap();
                (
                    time.parse::<u64>().unwrap(),
                    hex.split_whitespace()
                        .map(|b| u8::from_str_radix(b, 16).unwrap())
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        let frames = trace.iter().map(|(_, b)| b.clone());
        let mut bt = bt_replay(frames.clone());
        let mut usb = replay(frames);
        let mut engine = Engine::new(Config::initial().unwrap());
        assert_eq!(engine.cfg.profiles[0].dial_reversal_ms, 10);
        let mut downs = [0; 10];
        let mut ups = [0; 10];
        let mut turns = [0; 2];
        let mut filtered = 0;
        for (us, bytes) in &trace {
            let events = bt.next_input().unwrap();
            assert_eq!(events, usb.next_input().unwrap());
            for event in events {
                match event {
                    Press(Button(n)) => {
                        let reports = [
                            (1, 0x1d),
                            (2, 0),
                            (1, 0x12),
                            (0, 0x2c),
                            (1, 0),
                            (1, 0x11),
                            (4, 0),
                            (0, 0x3e),
                            (3, 0x1d),
                            (1, 0x16),
                        ];
                        assert_eq!((bytes[1], bytes[2]), reports[n as usize - 1]);
                        downs[n as usize - 1] += 1;
                    }
                    Release(Button(n)) => ups[n as usize - 1] += 1,
                    Turn(Dial, step) => {
                        turns[usize::from(step < 0)] += 1;
                        let key = if step > 0 { "+" } else { "-" };
                        if engine.activate(key, *us).unwrap().is_none() {
                            filtered += 1;
                        }
                    }
                    _ => panic!(),
                }
            }
        }
        assert_eq!(downs, [2, 2, 2, 4, 2, 2, 2, 2, 2, 2]);
        assert_eq!(ups, downs);
        assert_eq!(turns, [30, 13]);
        assert_eq!(filtered, 6);
    }

    #[test]
    fn synthetic_bluetooth_overlap_ignores_siblings_and_rejects_malformed_frames() {
        // Constructed sequence using an observed multi-usage snapshot.
        let pair = vec![6, 1, 0x1d, 0x2c, 0, 0, 0, 0];
        let mut remote = bt_replay([
            pair.clone(),
            vec![1; 8],
            vec![7; 10],
            vec![99, 1],
            vec![9; 8],
            pair,
            vec![6, 0, 0x2c, 0, 0, 0, 0, 0],
            vec![6, 0, 0, 0, 0, 0, 0, 0],
            vec![6, 1],
        ]);
        assert_eq!(
            remote.next_input().unwrap(),
            [Press(Button(1)), Press(Button(4))]
        );
        for _ in 0..5 {
            assert!(remote.next_input().unwrap().is_empty());
        }
        assert_eq!(remote.next_input().unwrap(), [Release(Button(1))]);
        assert_eq!(remote.next_input().unwrap(), [Release(Button(4))]);
        assert!(remote.neutral);
        assert!(remote.next_input().is_err());
    }

    #[test]
    fn bluetooth_filter_windows_and_confirmation_streaks_are_per_engine() {
        let mut cfg = Config::initial().unwrap();
        cfg.profiles[0].dial_reversal_ms = 15;
        let mut first = Engine::new(cfg.clone());
        cfg.profiles[0].dial_confirmations = 2;
        let mut second = Engine::new(cfg);
        let mut remote =
            bt_replay([0x57, 0x57, 0x56, 0x56, 0x56].map(|u| vec![6, 1, u, 0, 0, 0, 0, 0]));
        for (us, a, b) in [
            (0, true, true),
            (100, true, true),
            (6700, false, false),
            (14400, false, true),
            (15100, true, true),
        ] {
            let (key, _) = binding(remote.next_input().unwrap().pop().unwrap()).unwrap();
            assert_eq!(first.activate(key, us).unwrap().is_some(), a);
            assert_eq!(second.activate(key, us).unwrap().is_some(), b);
        }
    }

    #[test]
    fn bluetooth_start_refuses_pending_shortcuts_and_restarts_with_empty_decoder() {
        use std::io::Write;
        // UnixStream stands in for nonblocking hidraw, one write before each read.
        use std::os::unix::net::UnixStream;
        let (reader, mut source) = UnixStream::pair().unwrap();
        reader.set_nonblocking(true).unwrap();
        let k5 = [6, 1, 0, 0, 0, 0, 0, 0];
        source.write_all(&k5).unwrap();
        assert!(
            Remote::start_bluetooth(reader.try_clone().unwrap(), None, "offline".into()).is_err()
        );
        for _ in 0..2 {
            let mut session =
                Remote::start_bluetooth(reader.try_clone().unwrap(), None, "offline".into())
                    .unwrap();
            source.write_all(&k5).unwrap();
            assert_eq!(session.next_input().unwrap(), [Press(Button(5))]);
        }
    }
}
