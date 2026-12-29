# Interactive Binding Wizard

**Status:** Stage 8 implemented and owner-reported physical validation
completed on the PixArt HP mouse. The owner confirmed wizard operation,
wheel-to-click remapping, and Hold-to-Repeat configuration worked correctly.
This evidence is device-specific and separate from automated tests.

**Stage 12 integration:** The unified `afsun tui` Bindings screen selects an
active saved device, shows its current inspection output, then delegates to
this same wizard after returning the terminal to normal mode. There is still
one daemon-owned capture path and one per-device persistence operation. The
TUI itself has not yet been owner-validated on physical hardware.

The operator command is `afsun wizard`. It requires an already running Afsun
daemon and a saved, enabled, active managed device. It never enrolls a device,
starts a daemon, or opens a second hardware session. Stage 7 physical evidence
is recorded in [the validation report](../Afsun-Stage-7-Validation-Report.md);
the reported automated count was 103 Rust and 24 Python tests, separately
from the owner's successful five-device physical validation.

## Workflow

1. Use arrow up/down to select a saved device by name, transport, state,
   profile, and supported control summary. Enter selects; Escape or Ctrl+C
   cancels. Disabled, disconnected, paused, ambiguous, or unsupported entries
   are shown but cannot be captured.
2. The daemon starts a 45-second capture on that one active Fleet session.
   Press a key/button or rotate one wheel/dial direction. The detected
   physical source control is shown before its current action and source.
3. Choose a keyboard key/shortcut, mouse button, wheel action, supported
   internal action, explicit disable, inherited behavior, or cancel. Key and
   shortcut input uses the existing Afsun action syntax. Named Bash actions
   are not offered.
4. Choose repeat behavior when the physical control and action are eligible:
   keep, inherit, disable, or enable while held. Delay and interval default to
   300 ms and 100 ms and existing values are prefilled. The wizard uses the
   shared repeat validator and rejects unsupported actions and timing values.
5. Review the complete action and repeat proposal, then confirm with `y`. A
   single validated device-targeted binding update persists both settings;
   there is no intermediate action-only save. Cancellation and failed
   validation preserve the prior binding and repeat policy.
6. After a successful save, optionally learn another control on that device.

## Capture behavior

The daemon taps normalized source events before the selected device's
remapping engine; it does not monitor raw input or acquire another hardware
handle. Only the selected active session is suspended for configurable
controls. Key/button presses, releases, wheel actions, and dial actions are
suppressed during the brief learn interval, so captured shortcuts and
internal actions do not run. The selected engine releases its owned synthetic
outputs on capture entry. Mouse X/Y frames continue through the existing
pointer output path. Other Fleet sessions are not suspended.

Only a physical press, wheel direction, or dial direction is a candidate.
Repeat and release notifications are ignored as candidates. Mouse motion is
not a candidate. High-resolution wheel events win over conventional companion
events in one normalized frame. The original source identity is used even if
the control currently remaps to another output. The first detected control
ends suppression and normal remapping resumes. Dial center is not offered.

Capture is exclusive to one wizard client, expires after 45 seconds, and has
a three-second polling lease. Escape/Ctrl+C, client loss, selected-device
disconnect, or daemon shutdown ends capture. The daemon releases device-owned
synthetic holds before entering capture; regular Fleet cleanup still releases
them on device errors and shutdown. An unavailable device is never enabled
implicitly. If a device disconnects before the runtime binding inspection,
the wizard rejects the change. If it disconnects after review, the existing
device command can save the override for that same saved identity and reports
the paused/disconnected runtime state.

## Binding and action semantics

All changes are device-specific and use the Stage 7 override model. `bind`
replaces one device override; `disable-binding` stores the explicit
`disabled` action; `unbind` removes the override and restores profile
inheritance. A shared profile is never edited by the wizard. Native
passthrough remains the current behavior for an unmapped keyboard key or
mouse button. The current effective mapping, profile source, and device
override source are shown before replacement.

Action text is validated by the existing engine parser. Shortcuts such as
`Ctrl+Shift+S`, mouse button actions, scrolling, and supported profile/group
actions are accepted. Dial-only internal actions are rejected for keyboard
and mouse devices. Bash actions and command execution remain outside the
wizard. Sequential macro editing is available through the existing validated
device/profile/shared operations. Preview is a textual review only and never
emits input or executes an action.

Hold-to-Repeat is a separate activation policy on the selected binding, not a
new action string. Eligible controls are keyboard keys, mouse buttons, and
remote buttons K1–K10. Wheel directions, dial turns, pointer motion, and
unverified center controls do not repeat. Bash and profile/group/dial switching
actions remain rejected. The wizard edits only the selected device and can
keep the current policy, inherit the shared profile policy, explicitly disable
repeat, or set repeat timings. It submits action and policy in one atomic
configuration operation and applies the accepted change to the active Fleet
session without recreating hardware sessions. Existing CLI operations remain
available for non-interactive use.

## Recovery

Use Escape or Ctrl+C to cancel. A cancelled proposal leaves configuration
unchanged. If terminal output or input is interrupted, the foreground wizard
restores terminal settings on exit and the daemon expires an abandoned
capture lease. An independent keyboard remains the safest way to cancel or
run `afsun devices disable ID` if a hardware session has another problem. If
the wizard is forcibly SIGKILLed and the shell stays in raw mode, run
`stty sane` from the independent terminal.

## Validation

Automated tests cover device listing without implicit enrollment, capture
candidate extraction, repeat/release filtering, mouse movement passthrough,
wheel representation selection, competing capture rejection, timeout,
disconnect/client-loss cleanup, and generated key output after a device
override, and atomic action-plus-repeat configuration validation. The owner
reports physical success for the wizard, wheel-to-click remapping, and
Hold-to-Repeat configuration on the HP mouse, separately from these automated
tests. Cross-device wizard validation remains outside that owner report. Follow the Stage 8 physical checklist in
[usage](../usage.md#interactive-binding-wizard).
