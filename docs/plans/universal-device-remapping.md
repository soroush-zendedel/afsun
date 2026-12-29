# Development Proposal: Universal Device Remapping

**Status:** Planned product direction. This document defines a future Afsun
capability, not current behavior.

**Stage 7 update:** Version 1 now has additive per-device selection and
binding overrides for the drivers currently implemented. Shared profiles
remain reusable; see [architecture decision 0008](../architecture/0008-unified-configuration.md)
and the operator guide for the implemented inheritance rules. The proposed
schema below remains an early conceptual sketch and is not the literal TOML
layout.

**Stage 8 update:** `afsun wizard` now learns a source control from an
explicitly selected active managed session and commits only a confirmed
per-device binding through the existing Stage 7 operation. See
[architecture decision 0009](../architecture/0009-interactive-binding-capture.md)
and the [binding wizard implementation](binding-wizard.md). Enrollment and
shared profile editing remain explicit separate operations.

**Stage 11/11.1 owner validation:** Rootless setup, USB/Bluetooth permission
generation, selective permission removal and repeated remove/add/remove were
reported successful across five connected device functions. Effective HP mouse
access was revoked after physical reconnection. USB remote permission
re-enrollment in the current managed rule set remains unverified. Details are
recorded in [architecture decision 0013](../architecture/0013-first-run-installation.md).

**Stage 12/12.1 update:** `afsun tui` is the interactive no-argument entry
point when stdin and stdout are terminals. It is a presentation layer over the
existing daemon IPC, structured device inventory, device operations,
permission manager, configuration and binding wizard. It does not own
hardware or replace the CLI. Device rows reconcile live and saved entries by
stable identity and hide unsupported interfaces by default. See [architecture decision 0014](../architecture/0014-unified-tui.md) and the
[operator guide](../usage.md#unified-terminal-management-interface). Owner
physical validation of the TUI remains pending.

**ACK05 Vendor Mode update:** Owner-controlled USB and Bluetooth diagnostics
confirmed the same vendor control-state layout (32-byte USB / 10-byte
Bluetooth), K1–K11 including center press/hold/release, both dial directions,
and dial rotation during a held center press. Production acquisition is now
explicitly selected per saved remote with Standard HID still the default.
It reuses the normalized engine and dial reversal filter. Permission planning
is constrained to USB interface 02 for USB Vendor Mode and uses BlueZ GATT for
Bluetooth. Simultaneous firmware button-state limitations are documented; no
unrestricted rollover is claimed. See [decision 0015](../architecture/0015-ack05-vendor-mode.md).
Production session transitions are implemented and offline-tested; owner
physical validation of the persistent driver-mode selection and return path is
still required.

## Product direction

Afsun should become a general remapper for supported Linux input devices,
including physical keyboards, shortcut remotes, and mouse or remote wheels.
The current ACK05 work is one driver and one set of verified controls within
that broader product.

When a user runs `afsun` with no arguments, show a device selection and
management screen. List every device Afsun can currently handle, let the user
select or deselect each one, and save those choices. A later run should show
the saved selection and any supported devices that have appeared since then.
A newly connected device must be discoverable. It should remain inactive
until the user selects it.

Selections should survive disconnects, reconnects, and changed Linux device
node numbers. Removing a physical device does not delete its saved profile.
The user can deselect a device without forgetting its settings, or explicitly
forget it when desired.

## User experience

The no-argument CLI should provide a usable interactive interface. The TUI
should expose the same functions, and non-interactive commands should provide
scripts and automation with a way to list, select, deselect, inspect, and
forget devices.

The device screen should show:

- A readable device name and stable identity.
- Supported connection type, such as USB cable or wireless receiver.
- Connection state and whether permission checks pass.
- Device capability summary, including keyboard keys and wheel axes.
- Whether Afsun currently manages the device.
- Its active profile and shared remapping settings.

If a device has a selected profile but is disconnected, show it as selected
and disconnected. If multiple identical devices are present, let the user
identify and select the intended physical instance. Never pick an arbitrary
candidate.

## Abstract device model

Define a common device interface around supported input controls. A device
driver discovers and verifies hardware, opens only the required interfaces,
and translates platform events into normalized key, button, and wheel events.
The remapping engine applies shared configuration to those normalized events.
An output backend emits configured keyboard, mouse-button, and wheel actions.

The abstraction should include:

1. Stable identity and transport information.
2. Capability discovery for keys, buttons, and wheel axes.
3. Connection and permission status.
4. Event acquisition and normalized input events.
5. Safe release and recovery on device removal.
6. A driver identifier and versioned device-specific metadata where needed.

Keep hardware-specific decoding in drivers. Keep profiles and actions
independent of a vendor whenever the normalized controls support the same
behavior. A physical keyboard should use the same key binding, profile, group,
macro, logging, and remapping concepts as an ACK05 shortcut key.

## Supported scope

Afsun may manage physical keyboard keys, shortcut-remote keys, mouse buttons,
and mouse or dial wheel events. A mouse's left, right, and middle buttons may
be assigned shortcuts or other supported actions. Its wheel may be assigned
scroll, zoom, or another action and may use the common per-device reversal
filter.

Afsun does not manage pointer movement in this plan. Cursor position and
motion continue directly to the desktop. Pen position, tablet coordinates,
pressure, tilt, touch contacts, gestures, and display-monitor controls also
remain outside Afsun's scope. For a graphics tablet, preserve the drawing
surface, pen, touch, and pointer streams. Afsun targets separately
identifiable keys, mouse buttons, and wheel controls only.
When keys and pointer data share an indivisible interface, do not claim safe
support until the driver can suppress only the intended controls while
preserving pointer behavior. If the kernel interface cannot provide that
separation, explain the limitation and leave the device unmanaged.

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

## Common configuration model

Use one shared schema and one set of parameter names across every driver.
Device-specific values belong to the selected device instance, but use the
same names and meaning for all devices. For example, replace separate
`wheel-ms` and `dial-ms` concepts with a common `reversal_ms` setting under
each device's wheel control configuration.

A conceptual example follows. The final schema should be designed with the
existing TOML profiles and the device-selection proposal.

```toml
version = 1

[[devices]]
id = "stable-device-id"
driver = "generic-keyboard"
selected = true
profile = "personal"

[devices.controls]
reversal_ms = 10

[devices.controls.keys]
KEY_A = "Ctrl+Z"
KEY_B = "Enter"

[devices.controls.wheel]
vertical_reversal_ms = 10
horizontal_reversal_ms = 10
```

This example illustrates shared names and per-device values. It does not
require identical capabilities on every device. A keyboard with no wheel has
no wheel configuration. A shortcut remote can expose dial directions through
the same normalized wheel or direction control used by other supported
rotary inputs. If distinct processing is technically necessary, represent it
as a documented shared option and explain how it applies across drivers.

Avoid names that encode one product's hardware, such as `dial-ms`, when the
same behavior applies to mouse wheels or other rotary controls. Preserve
per-device tuning so the user can set a different reversal window for each
physical device.

## USB and wireless connections

Support USB cable devices and wireless devices exposed through supported
Linux input interfaces. A wireless receiver and its paired devices should be
represented according to the identities and capabilities Linux can verify.
Do not assume that receiver identity uniquely identifies one paired device.

Use the same discovery, selection, configuration, and remapping interface for
both transports. Transport-specific pairing, battery, vendor mode, or radio
features remain optional driver capabilities. Do not require proprietary
software or change persistent receiver state without a separately designed
and documented feature.

## Permissions and event isolation

Only open devices the user selected and whose driver and identity are
verified. Do not capture unrelated keyboard input. For every selected device,
show which interfaces Afsun will read or temporarily grab. Preserve unrelated
mouse, pen, tablet, and keyboard operation.

A physical keyboard is a sensitive input device. Its remapping flow must
clearly identify the chosen keyboard and provide a safe way to restore normal
input. Avoid making a user's only keyboard unusable. Support testing with an
independent keyboard or a bounded preview before enabling a binding. Release
synthetic keys on disconnect, configuration change, daemon stop, and errors.

Do not silently edit ACLs, groups, udev rules, driver bindings, or service
configuration. Explain the required access for selected devices. Keep Bash
execution an explicit opt-in, run it as the regular user, and never enable it
implicitly when selecting a device.

## Migration and compatibility

Migrate the current remote configuration into the common device schema while
preserving existing user bindings, profile, group, dial mode, and filter
values. Maintain a clear mapping from legacy `wheel_reversal_ms` and
`dial_reversal_ms` values to the common per-device option. Do not silently
change the effective filter during migration. Report conflicts for user
resolution.

Keep the current ACK05 implementation as a driver, not a separate product
mode. Do not claim support for hardware until its identity, controls, event
isolation, connection types, and recovery behavior have been verified.

## Implementation stages

1. Define normalized capabilities, stable device identity, and a driver API.
2. Move the ACK05 remote onto that API while retaining tested behavior.
3. Implement persistent device listing, selection, deselection, and forgetting.
4. Add a generic USB keyboard driver that remaps keys without reading or
   altering unrelated devices.
5. Add configurable mouse buttons and wheel handling while passing pointer
   motion through unchanged.
6. Add verified wireless receiver and paired-device discovery.
7. Migrate to common per-device filter and binding configuration.
8. Add TUI device management and make bare `afsun` open it.
9. Validate hotplug, permission reporting, rollback, event isolation, and
   recovery across supported device types.

## Validation plan

- Enumerate common USB and wireless keyboards, remotes, mice, receivers, and
  tablets without opening unrelated event streams.
- Verify only selected devices are opened and managed.
- Confirm every supported device appears in the list and unsupported devices
  are clearly identified.
- Test two identical devices and ensure explicit instance selection.
- Test unplug and reconnect with changed event node numbers.
- Test selection persistence and deselection across restarts.
- Verify a physical keyboard can be remapped while an independent keyboard
  stays unaffected.
- Verify mouse pointer motion and graphics tablet pen, touch, pressure, and
  display behavior remain intact while eligible keys or wheels are managed.
- Compare shared parameter behavior across drivers, including reversal
  filtering.
- Test USB cable and supported wireless paths independently.
- Keep automated results separate from physical hardware evidence.

## Open design questions

- Which properties can provide stable identity for wired and wireless devices?
- How should identical keyboards or receivers be individually identified?
- Which Linux interfaces allow key and wheel suppression while preserving
  pen and pointer streams?
- Should per-device actions inherit a shared profile with explicit overrides?
- How should users safely manage their only keyboard?
- Which wireless receiver implementations expose paired-device identities?

## Stage 15 implementation note

Per-device profile collections and device-profile binding overrides are
implemented in architecture note
[`0017-per-device-profiles.md`](../architecture/0017-per-device-profiles.md).
Existing device-wide overrides remain global across profiles. Profile
switching is manual and device-local; automatic application detection remains
out of scope. See the operator guide for CLI examples and the Terminal/Firefox
workflow.

## Future agent input API proposal

An authorized local API that reuses Afsun's input and scheduling facilities is
described in the [Agent-Controlled Input and Automation API
proposal](../proposals/agent-input-api.md). This is a future proposal only;
v0.1.0-alpha.2 does not expose a general-purpose agent-control API.
