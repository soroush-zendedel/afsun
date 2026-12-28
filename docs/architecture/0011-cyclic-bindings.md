# 0011. Cyclic bindings

## Model and compatibility

A cycle is an optional ordered list of 2–32 existing action strings attached
to one physical control. Existing `buttons` and dial-mode values are left
unchanged. An absent cycle preserves the old binding semantics exactly.
Configuration version remains 1; optional `cycles` maps default to empty.

Shared group definitions use `cycles = { K1 = ["Ctrl+Z", "Ctrl+Shift+Z"] }`
in the group table. A saved device's optional `cycles` map overrides the
profile cycle for its control. A device single-binding override masks an
inherited profile cycle. Removing a device cycle override restores the
profile cycle; removing a device binding restores the profile's cycle or
single binding. The normal profile binding remains stored underneath a
profile cycle, so clearing that cycle restores the original action.

`disabled_cycles` is an optional device-level set that explicitly suppresses
an inherited profile cycle. It differs from having no device override:
`inherit` removes both a cycle override and the marker, while `disable`
removes a device cycle and records the opt-out. The ordinary profile binding
(or native passthrough when there is no binding) becomes effective. This
optional field defaults empty; configuration version remains 1.

Cycles are supported for keyboard keys, mouse buttons, wheel directions,
remote buttons K1–K10, and remote dial directions `+`/`-`. Dial direction
cycles live in the active shared group and are therefore common across dial
modes unless a device override is present. `DIAL_PRESS`, pointer movement,
and controls without verified activation semantics are not cycleable.

Each cycle has an optional `cycle_repeat` policy, defaulting to `native`.
`native` preserves the prior behavior, where a held output key may receive
native repeat. `none` dispatches the selected action once and suppresses native
repeat notifications. `cycle` pulses the first action immediately, then
advances one action at each configured repeat deadline while an eligible
physical key or button remains held. Wheel and dial-turn events are discrete
and cannot use hold-based `cycle` mode. Cycle Repeat uses the shared monotonic
repeat scheduler and the existing repeat action validator.

The optional `cycle_repeat` map lives beside `cycles` in a profile group; a
saved device can independently override the mode for one control. Missing
entries mean Native Repeat. Device `inherit` removes its override and resolves
to the shared profile policy or Native Repeat. Timing defaults are 300 ms
initial delay and 100 ms interval.

Cycle actions use the existing action parser and output/action path, including
shortcuts, mouse buttons, scrolling, sequences, internal switches, and named
Bash actions. Bash remains governed by the daemon's existing explicit
authorization. A cycle cannot share a control with a Hold-to-Repeat policy;
configuration validation rejects that combination.

## Runtime state

The next index is held only by each `Engine`, keyed by physical control. Two
devices sharing a profile therefore have independent positions. Each accepted
activation selects one action and wraps at the end. Keyboard release and
native repeat do not advance. Mouse wheel normalization and reversal filters
run before activation, so filtered reports and duplicate conventional/high
resolution companions do not advance. A multi-step accepted wheel event
advances once per normalized step.

Positions are not serialized. New sessions and daemon restarts begin at the
first action. Disconnect, release-all/capture cleanup, profile/group/dial
selection changes, and edits to the effective cycle reset the affected state
to the first action. Failed parsing/validation does not change configuration;
an accepted cycle activation advances when the action is selected for normal
dispatch. Existing key/button holds, pointer frames, synthetic output
ownership, and release cleanup remain in the shared engine.

Cycle Repeat timers are runtime-only. On release the next physical press
resumes at the next cycle action. Repeats stop on release, disconnect,
configuration changes, and daemon shutdown; repeated actions go through the
shared pulse and output ownership path.

## Interfaces

Shared profile editing is explicit:

```text
afsun cycle PROFILE GROUP CONTROL list
afsun cycle PROFILE GROUP CONTROL add ACTION
afsun cycle PROFILE GROUP CONTROL set INDEX ACTION
afsun cycle PROFILE GROUP CONTROL move FROM TO
afsun cycle PROFILE GROUP CONTROL remove INDEX
afsun cycle PROFILE GROUP CONTROL clear
```

Device operations use the saved device ID and affect only that device:

```text
afsun devices cycle ID CONTROL list|add ACTION|set INDEX ACTION
afsun devices cycle ID CONTROL move FROM TO
afsun devices cycle ID CONTROL remove INDEX
afsun devices cycle ID CONTROL replace ACTION ACTION...
afsun devices cycle ID CONTROL inherit
afsun devices cycle ID CONTROL disable
afsun devices cycle-repeat ID CONTROL native|none|inherit
afsun devices cycle-repeat ID CONTROL cycle DELAY_MS INTERVAL_MS
```

Profile policy uses `afsun cycle-repeat PROFILE GROUP CONTROL native|none`,
`cycle DELAY_MS INTERVAL_MS`, or `inherit` to restore the application default.
The wizard edits a cycle and its activation mode in one confirmed
device-targeted configuration update. Editing cycle actions preserves the
selected mode unless the user changes it.

Indices are one-based. `add` to a new cycle uses the current single action as
the first item when available. `replace` supports the wizard's one-operation
save. `inherit` removes the device override and restores profile inheritance.
`disable` suppresses a profile cycle for only that device and reveals the
ordinary binding or native passthrough. Removing an action that would leave a
one-action cycle is rejected; use `disable` or `inherit` to remove it. A shared `clear` removes a
profile cycle and exposes its stored single action again. Each edit validates
the whole resulting configuration and uses the existing atomic writer and
Fleet propagation path.

The wizard detects the original physical control, shows any saved cycle and
its source, and keeps edits local until review and confirmation. With no saved
cycle, it may seed the draft from the current ordinary binding; this is shown
as a draft, not as a saved one-action cycle. It can add, edit, reorder, remove,
replace, disable, or inherit cycles. When removal would leave fewer than two
actions, the wizard offers whole-cycle removal or cancellation. “Review and
save cycle” validates 2–32 actions. A confirmed proposal is persisted in one
device-targeted configuration update and applied through Fleet; cancellation
leaves saved configuration and runtime untouched.

Automated tests cover wraparound, key repeat/release, dial filtering, wheel
companion deduplication, per-engine isolation, profile/device inheritance,
edit operations, and Hold-to-Repeat conflicts. These tests are offline and do
not establish physical cycle behavior.
