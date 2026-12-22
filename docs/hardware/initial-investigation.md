# Initial hardware investigation

Observed on 2026-12-23. This is discovery evidence, not a compatibility report.

## Host and repository

- Ubuntu 24.04.3 LTS, x86_64; Linux `6.14.0-27-generic`.
- Original workspace contained README.md and AGENTS.md. Baseline commit:
  `bcbdacb`; development branch: `hardware-discovery`.
- GCC/cc, lsusb, and udevadm are available. Rust, Cargo, and evtest were initially
  absent. Rust installation was started using official rustup with no shell
  startup modifications; consult the validation report below for its outcome.
- Kernel config: INPUT, INPUT_EVDEV, INPUT_UINPUT, HIDRAW enabled; HID, USB_HID,
  and BT_HIDP configured as modules. `/dev/uinput` exists.

## Remote identity and interface correlation

The owner confirms a direct USB cable connection. USB identifies `28bd:0202`,
manufacturer `HANVON UGEE`, product `Shortcut Remote`, revision `0100`.
lsusb labels it `XP-Pen Shortcut Remote`. This is consistent with published ACK05
reports; the exact physical model and firmware behavior still require validation.

USB parent: `/sys/bus/usb/devices/1-7`, full-speed 12 Mbit/s.
All three interfaces use `usbhid`, with HID children bound to `hid-generic`.

| USB interface | HID instance | evdev nodes | Raw node | Descriptor |
| --- | --- | --- | --- | --- |
| 0 | `0003:28BD:0202.0007` | event9 (Mouse), event10 (Keyboard) | hidraw3 | 102 bytes; reports 9 and 6 |
| 1 | `0003:28BD:0202.0008` | event11 | hidraw4 | 109 bytes; report 7 |
| 2 | `0003:28BD:0202.0009` | none observed | hidraw5 | 36 bytes; report 2 |

These names are temporary kernel assignments. Rediscover before each capture.
Correlation is based on sysfs ancestry, HID_ID, and udev properties, rather than
device names alone. Other keyboard and mouse interfaces were not opened.

Interface 0 declares mouse and keyboard usages. Interface 1 declares digitizer
usages; evdev advertises absolute axes. Interface 2 declares vendor usage page
`0xff0a`, a 31-byte input report and a 31-byte output report, plus report ID 2.
No feature/output report or vendor initialization command was sent.

Raw descriptors, obtained from sysfs without elevation, are preserved as hex in
`descriptors/usb-{0,1,2}.hex`. SHA-256 of decoded bytes:

```text
usb-0 4db6640636e7727f04e07225beb240e8bd909e746cfcbec375376c8adda9c00c
usb-1 bf02c04df6f2f40910db38cb91da5666650f6e269d69ed844c967e3eb85f61fe
usb-2 e0e38409b97c7333222f8e33bb0b21a83f126ff7b62d0a439281a150cb8cb17b
```

## Permissions and current blocker

Event nodes are `root:input` mode 0660; hidraw and uinput nodes are `root:root`
mode 0600. The current user is not in the input group. `sudo -n true` reports
that a password is required. The owner authorized read-only elevated inspection,
but this agent session cannot authenticate it. No permissions, drivers, services,
or persistent hardware settings were changed.

## External research

- [ACK05 protocol notes](https://github.com/junosuarez/xppen-ack05/blob/main/ACK05_PROTOCOL.md)
  describe keyboard emulation and a vendor bitmask mode from another host.
- [Linux phase-zero findings](https://github.com/RomainGehrig/XPPen-ACK05-driver/blob/main/docs/spike/phase0-findings.md)
  discuss USB initialization and raw-mode reports for the same USB ID.

These are research leads, not observations of this remote. In particular, default
keyboard emulation may not uniquely expose every physical control. Do not copy
vendor commands or assume control mappings without a separately reviewed test.
No third-party implementation code has been incorporated.

## Backend decision and physical validation

Backend selection remains open. Compare all evdev interfaces and hidraw reports
for every physical control before deciding whether evdev alone is sufficient.
If controls are missing, document that evidence before proposing a vendor mode.
Bluetooth, wireless receiver transport, input suppression, uinput injection,
terminal/console/SSH behavior, and reconnect handling have not been tested.

Follow [control-discovery.md](control-discovery.md) for the next physical test.

## Validation and outstanding work

- `python3 -m unittest discover -s tests -v`: three offline tests passed for
  event record parsing (including negative values and truncation), exact USB
  identity filtering, and rejection of ordinary files as input nodes.
- `python3 tools/capture-controls.py`: found exactly the six remote nodes in
  the table without opening them.
- `--seconds 0`: rejected before opening devices. `--seconds 1` as the normal
  user failed with permission denied on hidraw3, as expected. No input captured.
- `git diff --check`: passed.
- Rust bootstrap: the 21 MB rustup installer downloaded less than half after
  several minutes. A second bounded request timed out after 30 seconds. The
  installer was stopped; no Rust toolchain or shell changes were installed.
  Temporary download files remain only under `/tmp`.
- Rust source and Cargo manifest are unbuilt. Cargo.lock, cargo test, rustfmt,
  clippy, and release build validation are pending toolchain availability.
  The evdev 0.13.2 API was checked against its downloaded source, which does not
  substitute for compiler verification.

Next: run the temporary read-only Python capture with sudo locally, operate the
controls in the documented order, and analyze the resulting log before selecting
a backend. Resolve Rust installation and validate the Rust diagnostic separately.
