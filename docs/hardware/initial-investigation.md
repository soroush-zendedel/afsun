# Initial hardware investigation

Observed on 2026-12-23. This is discovery evidence, not a compatibility report.

## Host and repository

- Ubuntu 24.04 LTS, x86_64.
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

## Permissions during discovery

Event nodes are `root:input` mode 0660; hidraw and uinput nodes are `root:root`
mode 0600. The regular development account needs elevation for some device reads.
Discovery through sysfs works without elevation. Later tests used temporary
evdev grabs for the remote. No persistent permissions or bindings changed.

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

The USB tests identified ten distinct shortcut reports and both dial signs.
The owner confirmed row order. Neutral reports alone cannot distinguish the
center button from ordinary releases. Keep hidraw for report comparisons and
evdev for Linux input events and temporary grabs. The production backend
remains open. Wireless remote transports, center detection, reconnect recovery,
live mouse forwarding and console behavior still need physical validation.

The HP 8711 host uses an Intel Comet Lake xHCI controller (`8086:06ed`).
The remote, HP mouse and MOSART receiver were directly connected. No controller
error appeared in the inspected boot log. The owner also saw poor HP wheel
behavior on Android, while the MOSART mouse worked well there. The Ubuntu
MOSART capture contained reversals in both hidraw and evdev. These observations
cannot identify a faulty component or establish an operating-system cause.

See [control discovery](control-discovery.md) for measurements and test procedures.

## Validation

- Discovery located six remote nodes. Invalid durations were rejected.
- The Python suite passed 24 offline tests. Hardware evidence is separate.
- The developer installed Rust and Cargo 1.100.1 after the original timeout.
  Cargo registry TLS failed during initial resolution. The dependencies were
  downloaded over HTTPS with curl and verified against crates.io index checksums.
  Cargo.lock was generated. Debug and release builds, two Rust tests, rustfmt
  and strict Clippy checks passed offline. The release binary discovered the
  six remote nodes as the ordinary user without reading events.


## Native implementation follow-up

The Rust remapper now selects the keyboard interface by its exact descriptor,
USB ancestry and Z key capability. The read-only inspect command selected
event10 on this host. It pairs this with the hidraw child on the same interface.
See the [operator guide](../usage.md). Simulated output and recorded reports
exercise software behavior only. The later owner-confirmed USB/Bluetooth
Vendor Mode center and dial evidence is recorded in
[`stage6-transports.md`](stage6-transports.md); it is distinct from this
Standard HID observation and does not establish every mode recovery path.

### Temporary live startup check

On 2026-12-23 the owner approved a bounded startup check using an isolated
runtime directory and a temporary configuration with all bindings disabled.
The daemon reported connected. Its only physical device descriptors were
event10 and hidraw3. Two uinput descriptors created Afsun keyboard and Afsun
pointer. After the stop request, the daemon exited and the virtual devices and
control socket disappeared. No synthetic actions were requested. The regular
account still lacked access to both input nodes and /dev/uinput. No permission
changes were applied. Run `afsun doctor` to check the current paths and access.
