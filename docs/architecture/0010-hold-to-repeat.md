# 0010. Shared Hold-to-Repeat activation

## Decision

Hold-to-Repeat is a policy on an existing binding, separate from the action
string and hardware driver. Drivers continue to report normalized physical
presses and releases. `Engine` owns repeat scheduling for keyboards, mouse
buttons, and remote buttons. The daemon advances active engines using its
monotonic clock and shortens its poll wait to the nearest repeat deadline.
Fleet sessions keep separate held-source and repeat state.

A missing policy preserves all version 1 behavior. In particular, ordinary
key mappings continue holding their synthetic key until physical release,
while existing scroll actions execute once. A repeat-enabled binding executes
one action on physical press, waits its configured delay, and executes the
action at each configured interval until release.

## Configuration and resolution

The existing configuration version remains 1. Repeat policy is an additive
optional map on each shared group and each saved device:

```toml
[profiles.groups.repeat.BTN_LEFT]
repeat_enabled = true
repeat_delay_ms = 300
repeat_interval_ms = 100

[[devices]]
# existing identity and profile fields
repeat = { BTN_LEFT = { repeat_enabled = true, repeat_delay_ms = 300, repeat_interval_ms = 100 } }
```

A device repeat-map entry overrides the selected profile's policy for that
physical control in every group. `repeat_enabled = false` is an explicit
device override that masks an enabled profile policy. Removing the device map
entry restores the profile policy. With no policy at either level, repeat is
off. Profile bindings and repeat policies remain shared; a device can override
its own repeat policy without copying its action or profile.

Only held keyboard keys, mouse buttons, and K1–K10 remote buttons can be
repeat sources. Wheel directions and remote dial directions are discrete
reports, not held controls. Repeat accepts key/button actions, scrolling, and
simple action sequences. Named Bash and profile/group/dial switching actions
are rejected to prevent a held control from launching commands or repeatedly
mutating configuration state. Delay is 0–60000 ms; interval is 1–60000 ms.

## Runtime semantics

The initial action runs on press. Keyboard and mouse-button actions in repeat
mode are discrete taps; scrolling emits one scroll action. A repeated keyboard
key already held by another source uses an evdev repeat event. An already-held
synthetic mouse button is skipped rather than released or toggled. Shared Fleet
ownership still filters cross-device edges, so one device's repeat cannot
release another device's held output.

Physical release removes that source's timer. Disconnect, explicit device
shutdown, profile/group selection that releases held state, and daemon
shutdown use the existing Engine/Fleet release path and clear timers. Native
keyboard repeat notifications do not add extra activations for a source with
an active repeat policy. Default bindings retain native repeat behavior.

The scheduler uses monotonic microseconds from daemon start. It emits at most
one action for each held source on a poll, then schedules the next interval
from that poll. A late poll does not produce a burst of missed actions. A
runtime policy change is read by the next scheduler pass; changing policy
restarts its delay. No wall-clock timestamps or node numbers are persisted.

## CLI and validation

For one saved device:

```text
afsun devices repeat ID CONTROL enable
afsun devices repeat ID CONTROL DELAY_MS INTERVAL_MS
afsun devices repeat ID CONTROL disable
afsun devices repeat ID CONTROL inherit
```

`enable` uses 300 ms and 100 ms. `disable` stores a false device override;
`inherit` removes it. The operation works while disconnected, is persisted by
the existing atomic configuration writer, and applies to active Fleet state
without reopening hardware. Invalid controls, actions, or intervals are
rejected before save. Profile-wide policies can be edited in the profile's
TOML group table.

The interactive binding wizard collects the physical binding action and its
repeat policy before saving. Its final device-targeted `bind` operation can
keep the current policy, inherit the profile policy, explicitly disable
repeat, or enable repeat with validated delay and interval values. The daemon
validates the resulting effective device configuration and writes the action
and policy together through the atomic configuration writer. Invalid or
cancelled proposals leave both values unchanged. The wizard uses the same
repeat validation as configuration loading and the device CLI.

Automated tests cover delay and interval boundaries, release cancellation,
native repeat suppression for configured sources, keyboard tap output,
no-catch-up behavior, policy validation, serialized device overrides, and
isolation between active managed sessions. These tests do not establish
physical timing on a particular desktop or device.

The project owner reports successful physical Hold-to-Repeat use on the PixArt
HP USB Optical Mouse, with its left and right buttons producing continuous
scrolling while held. This is separate from automated evidence; no timing
accuracy measurements or validation on other device types are claimed.
The owner later confirmed the interactive wizard, wheel-to-click remapping,
and Hold-to-Repeat configuration workflow all worked correctly on that mouse.
This remains owner-reported physical evidence and does not establish wizard
validation on other device types.
