# Sequential macros

## Scope and compatibility

Stage 16 adds macros as a binding value alongside ordinary bindings, cycles,
and repeat policies. It uses the existing per-device resolution architecture:

1. Device-profile macro override.
2. Global device macro override.
3. Shared profile/group macro.
4. The next lower-scope binding or native/default behavior.

Creating a macro at a scope replaces the ordinary binding, cycle, and repeat
configuration at that same scope. A more-specific macro overrides lower-scope
values without deleting them. Removing it exposes the next lower scope.
Configuration version remains 1; optional `macros` maps default to empty, so
older files preserve their behavior.

Each Engine owns macro runtime state. One accepted physical activation emits
the first action immediately and schedules the remaining actions from the
daemon's monotonic clock. The fleet timer wakeup includes macro deadlines;
execution never sleeps in or blocks the daemon event loop. There is one
in-flight sequence per device/control. Further activations of that control
are ignored until the sequence finishes. A sequence does not continue after a
profile/group change, changed binding, capture start, session removal, or
daemon shutdown. A fresh Engine starts at the beginning after reconnect or
restart. Other devices have separate Engines and remain responsive.

Macros emit through the existing action and output path. Key chords are
pressed and released using the shared Engine ownership tracker; mouse button
clicks include synchronization framing. A macro tap does not release a
synthetic control owned elsewhere. If the same synthetic mouse button is
already held by another active binding, the shared output ownership layer
retains that owner and does not manufacture an independent overlapping
release. Macro output consists of pulses, so cancellation discards future
steps and has no macro-owned held control to strand.

Wheel steps are ordinary discrete scroll actions. Dial-direction triggers
pass the existing reversal filter before a macro starts; filtered reports
cannot trigger or advance one. Text is expanded to evdev key taps for
printable ASCII on a US-QWERTY physical layout. Linux's active layout
interprets those key events, so the resulting characters differ on other
layouts. Unicode, clipboard injection, compositor APIs, and shell execution
are not supported.

The saved definition is an ordered list of action, text, and delay steps with
a default inter-action interval. Definitions are limited to 64 source steps,
256 characters per text step, 10 seconds for a default interval, 60 seconds
per explicit delay, and two minutes of calculated duration. Empty sequences,
internal profile/group/dial switching, Bash, cycles, and Hold-to-Repeat are
rejected. Macros have no recursion, loops, or queued instances.

## Example

```toml
[profiles.groups.macros.KEY_F1]
default_interval_ms = 30
steps = [
  { type = "text", text = "clear" },
  { type = "delay", delay_ms = 100 },
  { type = "action", action = "Enter" },
]
```

The shared table is relative to the selected `[[profiles]]` and its selected
`[[profiles.groups]]` array entry. Device-level maps are `macros` on
`[[devices]]`; profile-local device maps are `macros` under
`[devices.profile_overrides."profile name"]`. These keep shared and device
scopes independent.

## CLI and frontends

The device commands create/replace, inspect, and clear macros:

```sh
afsun devices macro ID K1 replace 30 action:Ctrl+L delay:100 action:Enter
afsun devices macro ID K1 list
afsun devices macro ID K1 inherit
afsun devices profile-macro ID Firefox K1 replace 30 text:clear delay:100 action:Enter
afsun devices shared-macro personal drawing K1 replace 30 action:Ctrl+Z
```

Text tokens use percent escapes for shell-safe IPC; the TUI and Wizard encode
them automatically. For a literal space use `%20`. The TUI's binding editor
offers ordered action/text/delay editing, timing, removal, inheritance,
review, and confirmation. The Wizard offers a line-oriented macro editor
after physical control detection. Neither editor runs macro steps. An edit
defaults to the viewed device profile; the user explicitly selects global
device or shared profile scope for broader changes.

## Evidence

Stage 15 and 15.1 profile switching and profile-scoped binding editing were
owner-reported as physically validated before this stage. The owner also
reported a successful physical Stage 16 test: the sequential macro typed
`clear` character by character and then pressed Enter. That report is
separate from offline regression evidence and does not validate every text
layout, wheel timing, simultaneous ownership conflict, long sequence, hotplug
cancellation, or multi-device macro workflow.
