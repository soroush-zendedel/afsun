# Architecture decision 0015: ACK05 Native Vendor Mode

**Status:** Implemented as an explicit per-device acquisition mode. Standard
HID remains the compatibility default.

## Evidence

Owner-reported physical diagnostics confirmed USB activation through the
36-byte vendor HID descriptor on USB interface 02 and Bluetooth activation
over the FFE0 service without sudo using heartbeat-gated
write-without-response. The owner observed K1–K11 press, hold and release,
both dial directions, and K11 held while the dial rotated on both transports.
USB input frames are 32 bytes and Bluetooth input frames are 10 bytes; their
verified control-state layout is shared. Some simultaneous button states may
not retain every held bit in firmware. This evidence is recorded separately
from offline regression tests in `docs/hardware/stage6-transports.md`.

## Decision

Vendor Mode is an additive `remote_mode` field on a saved ACK05 device. Its
omitted value is `standard-hid`, preserving configuration version 1 behavior.
USB and Bluetooth entries remain independent and may retain the same profile
with different settings. The command
`afsun devices driver-mode ID vendor` is an explicit opt-in; a failed vendor
session remains paused and never falls back to Standard HID automatically.
Returning uses `afsun devices driver-mode ID standard-hid`.

`hardware::Managed` selects one session according to the saved mode. Fleet
releases the selected device's synthetic output and drops its old session
before reopening it in another mode. Other device sessions are preserved. No
remote mode is activated during discovery, preview or enrollment.

The existing experimental `VendorDecoder` is reused. It maps verified button
bits to the existing remote button ordinals, with K11 represented as
`DIAL_PRESS`, and maps dial steps to the existing `+`/`-` controls. The normal
engine therefore retains profile/group selection, cycles, repeat validation,
output ownership, and dial reversal filtering. Vendor Mode does not create a
second remapping engine or duplicate the filter. Filter timing remains the
existing monotonic engine/session timing; any Bluetooth delivery batching is
therefore reflected in host receipt times. Existing 10 ms default and saved
per-device overrides are unchanged.

USB acquisition re-resolves the selected saved identity, verifies the
36-byte descriptor and interface 02, locks only that hidraw node, and grabs
only the matching remote keyboard interface before sending the single
documented activation request. Bluetooth acquisition verifies the saved
Bluetooth identity against BlueZ and Linux HID identity, grabs only the
verified keyboard evdev interface, subscribes to FFE0 input/ack notifications,
waits for the observed heartbeat, and sends one write-without-response mode
request. It does not pair, connect, use OTA, or reset the radio. Handles,
subscriptions and grabs are released on error, disconnection, disable, mode
change or daemon shutdown. The daemon's normal engine cleanup releases held
synthetic controls.

Permission planning follows the saved mode. Standard HID entries retain their
existing required interfaces. USB Vendor Mode adds access only for the
descriptor-verified hidraw interface and constrains its rule to the verified
USB interface number 02, alongside the exact keyboard evdev function needed
for shortcut suppression. Bluetooth Vendor Mode uses rootless BlueZ GATT and
the keyboard evdev interface; it does not add a vendor hidraw permission.
Permission operations remain explicit and use the existing Afsun-managed
rule workflow. Changing a mode does not silently install permissions.

The kernel HID-BPF implementation and external protocol documents informed
independent protocol implementation; external code was not copied. The
RomainGehrig repository has no declared license and the Linux kernel BPF file
is GPL-2.0-only.

## Recovery and limitations

To return to Standard HID, stop Afsun, issue the explicit mode command, ensure
the standard-HID permission plan is installed with `afsun permissions repair`,
then reconnect only that remote if the device does not return to its normal
interface state. USB and Bluetooth recovery are separate and revision
dependent; neither a reconnect nor this procedure is claimed to recover every
firmware state. The previous physical owner report confirmed that the
standard-HID daemon started after Bluetooth vendor diagnostics, but did not
establish every recovery path.

Firmware may not preserve every held bit for all simultaneous button
combinations. No unrestricted rollover claim is made. Vendor Mode is limited
to the verified ACK05 transports and report format. No pairing/radio
management, firmware update, LED, group-setting or OTA command is supported.

Offline tests cover decoder transitions, mode persistence/compatibility,
Fleet session isolation, and generated permission selector scope. They do not
replace physical validation of each mode transition, reconnection path, or
device revision.
