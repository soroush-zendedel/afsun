# 0008. Unified per-device configuration

## Stage 7A model and compatibility decision

Configuration version 1 remains in place. The managed-device table gains only
optional fields with defaults, so existing version 1 files continue to parse
without an implicit migration or changed enrollment state. `profile` remains
the required shared-profile reference. Optional `group` and `dial` values are
per-device selection overrides. `reversal_ms` remains the compatibility name
for the per-device filter override: it applies to the dial for remote drivers
and the wheel for mouse drivers, and is inapplicable to keyboard-only devices.
Optional `bindings` stores only device-specific control overrides.
Optional group and device `cycles` maps store ordered per-control actions;
they do not rewrite existing single bindings.

The model keeps these concepts separate:

1. `id`, `identity_policy`, `driver`, and `enabled` describe saved enrollment.
2. `profiles` contain shared bindings, groups, modes, and profile defaults.
3. Optional device fields contain only differences from the shared profile.
4. Discovery capabilities, connection state, current node names, and access
   checks remain transient inventory data.
5. Active selection and held output state live in each Fleet session.
6. Inspection resolves saved, inherited, and effective runtime values from
   the saved entry, shared profile, capabilities, and active session.

Resolution order is device override, then the associated shared profile, then
the existing application default. A missing binding override inherits the
profile binding. The literal action `disabled` is an explicit device override;
removing that override restores inheritance. For keyboard and mouse controls,
an absent effective binding retains existing native passthrough behavior.
An absent remote button binding remains disabled as before.

A shared group cycle overrides the profile's existing single action for that
control while retaining it underneath. A device cycle overrides that profile
cycle; a device single-binding override masks an inherited profile cycle.
Removing a device cycle restores the shared cycle, while removing a device
binding restores the shared cycle or single action. Cycle positions are
runtime state in each Engine, never saved configuration. See
[architecture 0011](0011-cyclic-bindings.md).

Hold-to-Repeat adds an optional `repeat` map to shared groups and saved
devices without changing version 1. A device entry overrides the selected
profile's per-control repeat policy; `repeat_enabled = false` explicitly
disables an inherited policy, and removing the device entry restores it.
Existing files omit the map and retain their previous activation behavior.
See [architecture 0010](0010-hold-to-repeat.md) for action eligibility and
runtime scheduling.

The existing profile structures retain control-specific names such as
`dial_reversal_ms` and `wheel_reversal_ms`, because their clocks and physical
semantics differ. The device-facing `reversal_ms` is common command syntax,
but it is validated and applied only to a compatible driver. A keyboard does
not acquire a meaningless wheel or dial setting. There is no schema version
bump: new fields are optional, legacy single-remote files omit `devices`, and
older managed entries omit all new optional fields, including cycle maps. No migration command is
needed for these additive defaults. Invalid references and incompatible
control overrides are rejected before atomic persistence; files are never
silently rewritten or devices enabled.

For example, one Bluetooth remote can keep the shared `personal` bindings
while choosing its own mode and filter, with one key override:

```toml
[[devices]]
id = "0005-28bd-0202-b..."
identity_policy = "bluetooth"
driver = "bluetooth-28bd-0202"
name = "Shortcut Remote Keyboard"
enabled = true
profile = "personal"
dial = "scroll"
reversal_ms = 200
bindings = { K1 = "F13" }
```

The USB remote can reference the same profile and omit `dial`, `reversal_ms`,
and `bindings` to inherit the profile values. The `bindings` inline map is
optional; the action `disabled` is a stored override, while removing a key
from this map restores profile inheritance.

## Stage 6 owner-reported physical validation

The owner reports concurrent successful management of the HP Business Slim
Keyboard (USB 03f0:334a), PixArt HP Optical Mouse (USB 03f0:094a), MOSART
receiver keyboard and mouse functions (USB receiver 062a:4101), and XP-Pen
Shortcut Remote over native Bluetooth (28bd:0202). They confirmed normal
keyboard and mouse use, independent receiver functions and enable/disable,
receiver disconnect/reconnect, synthetic key/button cleanup, Bluetooth live
remapping, device-targeted dial changes, independent filter settings,
daemon restart persistence, active inspection, and ownership-preserving
elevated saves. This is owner-reported physical evidence, distinct from
automated tests; it does not establish every possible Bluetooth lifecycle.

The owner prefers 10 ms for the USB remote, 200 ms for the Bluetooth remote,
and 10 ms for mouse wheels on this setup. These are individual preferences,
not global defaults. The default remains 10 ms. During one Bluetooth disconnect
while a Ctrl binding was held, Afsun released synthetic Ctrl and unrelated
keyboards continued working. The remote did not reconnect normally on that
occasion; toggling the host controller restored it. The cause is unresolved
and is not attributed to Afsun. Afsun does not reset adapters or change pairing.
