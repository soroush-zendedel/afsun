# 0005. Managed USB keyboard

Stage 4 uses the Stage 3 inventory, policy-specific IDs, driver field,
per-device engines, ownership map and private service. Legacy discovery
continues to open only the remote. A saved driver must match the current
driver. The specialized remote takes precedence even if its descriptor
verification fails. A keyboard cannot take its place.

Accept a single USB HID boot keyboard interface (class 03, subclass 01,
protocol 01) beneath the USB device. Require the number and letter rows,
Tab, Enter, Backspace, space and modifiers. Reject multiple typing layouts,
known receiver name markers, axes, buttons, unexpected event families and
codes outside the virtual keyboard's 1–255 range. Names cannot prove a
wired connection. Receiver pairing and non-boot keyboards are unsupported.
Separate sibling interfaces remain untouched.

Rescan by identity before opening. Compare the node's device number with
the selected canonical event path before and after the nonblocking open.
Check the descriptor's bus, model, input uniq, physical path, key bitmap
and event families. Require idle state around EVIOCGRAB and reject queued
startup input. Session ownership closes the descriptor on every exit.
Lost sync, unexpected input or EOF retires the session. The existing
reconciliation loop retries enabled, verified devices.

One EV_KEY transition becomes a normalized press, release or repeat.
Suppress duplicate edges and orphan repeats. Ignore scan codes, LED and
repeat settings and ordinary sync boundaries. Synced physical frames are
emitted as ordered individual virtual events. The output forwards value 2
without enabling an additional virtual repeat timer. Lock indicator LEDs
are not mirrored. Desktop layout and repeat policies require live testing.

The engine uses existing group buttons tables with optional Linux KEY_ names.
An unmapped key holds itself. A mapped key holds its action's outputs until
release. Profile switches preserve existing keyboard holds. Repeat targets
the last keyboard key of a held shortcut and never reruns commands. Under
shared ownership only the final release goes to uinput. Keyboard input
bypasses activity history. Preview uses isolated synthetic presses for
advertised keys only, without any command dispatch or device open.

This describes native keyboard repeat and existing held-key output. The
optional shared Hold-to-Repeat activation policy is separate: it taps a
repeatable binding on its configured timer, suppresses the physical key's
native repeat notifications, and is implemented by the shared engine rather
than this keyboard driver. See [architecture 0010](0010-hold-to-repeat.md).

Validation is offline. See the operator guide for physical checks. Neither
the remote's validation nor synthetic tests establish keyboard compatibility.

## Stage 4 owner-reported physical validation

The owner reports successful location-based management of the Chicony HP
Business Slim Keyboard (USB 03f0:334a, usb-keyboard). Typing, native repeat,
modifiers and simultaneous keys, KEY_A mapped to KEY_B and restored, Caps
Lock and Num Lock, unplug with a held modifier, reconnect, disable and
re-enable passed. The MOSART Semi. 2.4G Keyboard Mouse remained independently
usable. This is separate from automated evidence and covers this setup only.

A suspended foreground daemon retained its IPC socket but stopped answering.
The owner observed “Resource temporarily unavailable (os error 11)” and
resumed the process to let it terminate. Consider distinguishing IPC timeouts
from unavailable endpoints in future diagnostics.
