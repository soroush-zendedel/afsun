# Development Proposal: Device Selection and Management

**Status:** Stage 3 implements persistent CLI device selection. Stage 12 adds
`afsun tui` as a unified device browser over the current inventory, saved
configuration and daemon runtime. It delegates changes to the existing device
operations and does not enroll devices implicitly. Owner physical validation
of the TUI remains pending.

Stage 7 extends the current CLI with persisted per-device profile, group,
dial, binding, disable and reversal overrides while keeping shared profile
definitions. See [the unified configuration decision](../architecture/0008-unified-configuration.md).
The wizard does not enroll or enable a device; it captures only an already
enabled active Fleet session and edits the existing device override.

## Goal

Let the user see supported input devices, select which devices Afsun manages,
and configure each selected device independently. A newly connected device
should appear in discovery. It should not be grabbed or remapped until the
user enables management for it.

## User experience

Add a `devices` command and a device-management view in the TUI.

The view should show each device's display name, verified hardware identity,
transport, connection state, detected controls, and management state. It
should offer actions to inspect, preview, enable or disable management, edit
bindings, and remove a saved device entry.

Example CLI flow:

```text
afsun devices
afsun devices inspect <device-id>
afsun devices enable <device-id>
afsun devices disable <device-id>
afsun devices forget <device-id>
```

Interactive selection
should be available without requiring users to remember identifiers. If
multiple supported devices match, display every candidate and ask the user to
choose explicitly. Never choose an arbitrary device.

## Discovery and identity

Discovery should identify devices from USB or other transport identifiers,
HID descriptors, capabilities, and interface relationships. Kernel node names
such as `event10` and `hidraw3` are temporary and must not be persisted as
identity. Correlate sibling interfaces and present a single physical device
with its relevant input and raw interfaces.

Show unknown and unsupported devices as informational entries only when they
can be enumerated without reading unrelated input events. Do not monitor or
capture unrelated keyboards, mice, tablets, or styluses.

Track connection state separately from user preference. If a managed device
is disconnected, retain its selection and bindings, release any synthetic
held keys, and resume when the saved policy matches again. If the identity
is ambiguous, pause management and report the candidates for user selection.

### Approved Stage 3 enrollment policy

Prefer a unique usable serial across ports. Duplicate serials block selection.
For missing or placeholder serials, offer explicit location enrollment with
`afsun devices enable ID --allow-location-identity`. Save identity_policy
as serial or location. Verify bus, vendor, product, driver and the chosen
evidence on every reconnect. A location selects a compatible model at one
physical connection. Port changes can invalidate it and an identical
replacement at the same port can be indistinguishable. Pause ambiguous
matches. Never automatically switch policies. See the
[management decision](../architecture/0004-managed-devices.md).

## Configuration proposal

The exact schema remains open. A possible shape is:

```toml
[devices]
selected = ["ack05-usb-serial-or-stable-id", "mouse-hp-usb"]

[devices.ack05-usb-serial-or-stable-id]
driver = "xppen-ack05"
profile = "personal"
enabled = true

[devices.mouse-hp-usb]
driver = "generic-wheel"
wheel_reversal_ms = 10
enabled = true
```

Resolve profiles, button groups, dial modes, and wheel settings per device.
Preserve the current independent button-group and dial-mode behavior. The
current ACK05 dial default and center-button behavior remain governed by their
own configuration and detection limits. Ordinary mouse wheel correction must
remain independent from remote dial correction.

Persist stable identity and user choices, not discovered event numbers.
Migrate the existing profile configuration without silently enabling newly
discovered devices. Invalid or ambiguous entries should be reported while
unaffected managed devices continue operating.

## Runtime management

The foreground daemon and detached service should monitor device hotplug and
apply the selected-device list. Enabling or disabling one device must not
restart mappings for unrelated devices. Reconfiguration should release any
held synthetic controls from that device before changing its state.

The CLI and TUI should communicate through the existing private local IPC
interface. The device view should distinguish discovery from permission
availability and management state. Preview mode should explain what would be
managed without grabbing a device or emitting input.

Do not create a service manager dependency. Keep manual foreground operation
available on minimal systems.

## Safety and permissions

Only grant access to interfaces belonging to a selected, verified device.
Preserve keyboard, mouse, tablet, and stylus operation. Explain the required
read access for selected input nodes and write access to `/dev/uinput` before
live management. Do not silently change ACLs, groups, driver bindings, or
persistent system settings.

Bash actions remain an explicit per-session opt-in and must never run under
an elevated service identity. Device selection must not implicitly authorize
commands or other configured actions.

## Validation plan

- Test discovery with no optional hardware, one supported device, multiple
  supported devices, and unrelated input devices attached.
- Verify stable identity across reconnects and changing event node numbers.
- Test explicit selection when several identical devices are present.
- Confirm unselected devices are not opened, grabbed, or logged.
- Confirm new devices appear as discovered but disabled until selected.
- Disconnect and reconnect a selected device while keys are held. Verify
  release behavior and recovery.
- Verify enabling, disabling, and editing one device leaves other devices
  operational.
- Test malformed configuration and migration while preserving the last
  valid active configuration.
- Separately document offline tests and physical hardware results.

## Open decisions

- Which stable identity components should be required for identical devices?
- Should per-device configuration live inline or in separate profile files?
- Should discovery and permission status be separate screens or one list?
- How should users bind a device to an existing profile?
- Should supported generic mouse wheels use one device driver or configurable
  capability-based discovery?
