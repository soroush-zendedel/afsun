# Cyclic Bindings

**Status:** Implemented as Stage 9. Automated validation is offline; physical
validation is pending.

## Editor removal semantics

The saved cycle invariant is 2–32 actions. Removing an action that would
leave fewer than two is not an implicit conversion to an ordinary binding.
The wizard asks the user to remove the whole cycle or cancel. Whole-cycle
removal on a device can either inherit the profile cycle or explicitly
disable it for that device; when disabled, the underlying ordinary binding or
native passthrough is effective. If no cycle is saved, a current ordinary
binding may appear as the first draft action, labeled as unsaved draft state.

A cycle assigns an ordered list of actions to one physical control. Every
accepted activation runs the next action and wraps to the first. Existing
single bindings remain intact unless a cycle is explicitly configured. The
shared design and state rules are documented in
[`0011-cyclic-bindings.md`](../architecture/0011-cyclic-bindings.md).

Cycle activation has three optional modes. Native Repeat remains the default
and preserves existing behavior. No Repeat emits one action per physical
press. Cycle Repeat emits the next cycle action at 300 ms initial delay and
100 ms intervals by default, while the supported physical key/button remains
held. Timers are runtime-only; release keeps the next cycle position, while
disconnect, selection changes, config edits, and restart stop/reset state.
Wheel and dial-turn activations remain discrete and cannot use Cycle Repeat.
Profile `cycle_repeat` settings can be overridden per saved device.

Shared profile examples:

```toml
[[profiles.groups]]
name = "drawing"
buttons = { K1 = "F13" }
cycles = { K1 = ["Ctrl+Z", "Ctrl+Shift+Z"] }
```

The original `F13` binding remains available when the profile cycle is
cleared. A per-device cycle is an optional `cycles` map in that saved device
entry; omitting it inherits the shared profile cycle. The device override
only affects the specified control and device.

Commands use one-based action indices:

```sh
afsun cycle personal drawing K1 list
afsun cycle personal drawing K1 add Ctrl+Shift+S
afsun cycle personal drawing K1 set 2 Ctrl+Y
afsun cycle personal drawing K1 move 3 1
afsun cycle personal drawing K1 remove 2
afsun cycle personal drawing K1 clear

afsun devices cycle DEVICE_ID K1 list
afsun devices cycle DEVICE_ID K1 add Ctrl+Shift+S
afsun devices cycle DEVICE_ID K1 replace Ctrl+Z Ctrl+Shift+Z
afsun devices cycle DEVICE_ID K1 inherit
```

The wizard offers a cycle editor after detecting a physical control. It edits
a local proposal and requires confirmation before replacing the selected
device's cycle. Profile editing stays explicit through the `afsun cycle`
commands. Hold-to-Repeat and cycles cannot apply to the same control.

## Runtime policy

Cycle positions are runtime-only and independent per device Engine/control.
They begin at action one after daemon restart or reconnect, and reset after
profile/group/dial selection changes, capture cleanup, or a relevant cycle
edit. Releases, native key repeats, filtered dial reports, and duplicate
high-resolution/conventional wheel reports do not advance a cycle. Actions
are executed through the shared remapping engine and existing output
ownership path.

## Validation and physical procedure

Automated tests check order and wraparound, per-device isolation, keyboard
repeat handling, dial reversal filtering, wheel pair deduplication, profile
inheritance, device overrides, CLI edits, and action validation. They are
offline evidence only.

For physical validation, keep the independently available keyboard and mouse
as recovery devices. On a saved test device, configure a harmless two-action
cycle on a key or button, verify first/second/first activation, and confirm
release or native repeat does not advance. Test one wheel direction with two
actions and verify each accepted step advances once. For a remote, test one
button and a dial direction; verify filtered opposite turns do not advance.
Test one per-device override beside another device sharing the profile, then
test inherit, daemon restart, disconnect/reconnect, group switching, and
wizard cancellation. Confirm all other bindings, filters, and devices remain
unchanged.
