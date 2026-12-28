# 0009. Interactive binding capture through the managed runtime

## Decision

The binding wizard is a terminal client of the existing private daemon IPC.
It does not create a driver, decoder, remapping engine, output backend, or
hardware session. It lists saved entries from the daemon's current
configuration and can request capture only for an already enabled active
Fleet entry. Device resolution and driver verification have already occurred
when Fleet opened that session.

The `wizard capture ID` request creates a single short-lived capture lease.
The daemon releases the selected engine's owned synthetic outputs, then taps
its normalized `Input` batch before `Engine` remapping. The first source
control candidate is recorded and that batch's configurable events are
suppressed. Thereafter the selected session immediately returns to normal
remapping. Other device sessions continue independently. The selected mouse's
relative X/Y motion is routed through `Engine::pointer_frame`; buttons and
wheel events are suppressed while capture is waiting.

Candidate identity is based on normalized physical inputs: keyboard `Key`
codes, remote K1–K10 button numbers, mouse `BTN_*` button codes, wheel axis
direction names, and remote `+`/`-` dial turns. Releases and repeat events
cannot select a control. Pointer motion cannot select a binding. When a
normalized mouse frame has conventional and high-resolution representations,
the high-resolution representation is preferred for the single candidate.
The source identity is observed before the active device override is applied.
No DIAL_PRESS signal is inferred from neutral remote reports.

## Capture lifetime and cleanup

Only one capture is allowed at a time. The server bounds capture at 45
seconds, while the client refreshes a three-second lease through polling. A
client exit or IPC loss expires the lease; cancellation removes the capture
state; device loss marks the capture failed and lets the existing Fleet
cleanup release hardware and synthetic output; daemon shutdown drops the
state and uses normal session cleanup. Capture never opens or grabs a second
evdev/hidraw node and never touches an unrelated input device.

Capture events do not go through the selected engine, so they cannot execute
configured commands or trigger profile/group/dial switching. A selected
device's existing held synthetic state is released before suppression starts.
The detected press itself is suppressed; the subsequent physical release is
harmless under the normal engine's held-state rules. Mouse relative frames
remain in source order and preserve movement values.

## Commit and persistence path

The terminal client presents the effective action and its profile/device
source. It collects an action using the existing action parser, displays a
non-executing review, and requires confirmation. Only after confirmation does
it call the existing `devices bind`, `devices disable-binding`, or `devices
unbind` IPC operation. Those operations validate the control and action,
atomically save the per-device override, and apply the configuration through
Fleet. Cancellation and invalid input do not write configuration. Shared
profile definitions are not changed by the wizard.

Bash actions are not offered. Command authorization remains governed by the
existing daemon startup mode. Internal dial operations are shown only for
remote transports. Inherited behavior remains distinct from explicit
`disabled` state.

## Limits

The first interface selects saved devices and does not enroll new devices.
It uses a short source-capture interval, rather than a continuous event
monitor. Destination shortcuts are typed into the terminal and are validated
by the common action parser; destination recording from arbitrary hardware is
not implemented. Device selection is through the wizard's focused terminal
view, not a redesign of the existing TUI or bare-command behavior.

## Stage 7 validation reference

The owner-reported five-device Stage 7 physical validation is recorded in
[`docs/Afsun-Stage-7-Validation-Report.md`](../Afsun-Stage-7-Validation-Report.md).
That report separately states the 103 Rust plus 24 Python automated result
reported at Stage 7 completion and the owner's physical observations. Stage 8
automated results and later physical evidence must remain separate. The owner
reports that Stage 8's wizard workflow, wheel-to-click remapping, and
Hold-to-Repeat configuration worked correctly on the PixArt HP mouse. This is
owner-reported physical evidence for that device only, separate from the
automated suite.
