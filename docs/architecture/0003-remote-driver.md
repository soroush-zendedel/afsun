# 0003. Remote migration and parity criteria

## Addendum: explicit ACK05 Vendor Mode

The verified ACK05 vendor reports are an opt-in acquisition mode of the same
remote driver family. See [decision 0015](0015-ack05-vendor-mode.md) for the
owner-confirmed physical evidence, Standard HID compatibility, session
lifecycle and permission scope. The existing HID decoder and mode remain the
default.

Use the shared inventory for candidate selection. Expose the canonical
input directory for driver-specific ancestry checks. Keep USB HID identity,
descriptor bytes, KEY_Z, idle checks and post-open verification in hardware.
Re-resolve the candidate by identity before grabbing. Never use an event
number as identity. Reject missing or duplicate identity and multiple
verified interfaces.

One read can yield zero or several transitions. Return one batch per read
so poll never strands queued events. Preserve the previous lexical K-name
order within releases and presses, releases before presses, then one signed
dial step. Ignore unrelated report IDs and reject malformed keyboard frames.
Repeated held keys stay quiet. Repeated turns remain separate. Only a
neutral snapshot with no transitions gets the preview's neutral annotation.

Parity requires the same configured outputs, filter decisions at 9,999 and
10,000 microseconds, and reverse-order cleanup on termination. Preserve
the daemon's existing retry cadence and reset decoder state on config
replacement. Do not retain a device preference or add a reconnect policy.

## Implementation

`RemoteDriver` matches the recorded USB interface through inventory metadata
and the HID report descriptor. `select` rejects ambiguous snapshots.
`resolve` compares the original candidate with a fresh scan and returns
the current interface. The opened evdev descriptor must resolve to that
input directory and advertise KEY_Z. The opened hidraw descriptor must
belong to the same HID parent. Idle checks bracket the keyboard grab.
The live session owns both descriptors. Dropping it closes both, including
the evdev grab. Diagnostics can list all matches without selecting one.

`Session::next_input` returns a vector instead of one input. Button ordinals
1 through 10 are local to this driver. The binding adapter maps them to K1
through K10 and signed dial steps to + and -. The engine owns filtering.
The daemon still timestamps each activation, and preview uses one timestamp
per report. No input event represents an inferred center press.

The daemon releases engine outputs on read loss and on exit. A transient
would-block with only read readiness keeps the session alive. Malformed
keyboard frames trigger cleanup and propagate the error. A new session
starts with empty decoder state. Config replacement clears decoder state
without giving up the grab. Engine cleanup clears held outputs and filter
history, so a second cleanup emits nothing.

## Offline and physical checks

Run `make check` as a regular user. The remote replay tests use a framed
reader and the packaged version 1 profile. Inventory fixtures supply the
recorded descriptor and synthetic sysfs paths. Daemon tests check the
ordered release events without opening uinput. During migration a temporary
differential harness compared the previous decoder at 659557e with the
new binding adapter over 590,592 reports. It exercised every modifier byte
and first usage with nine second usages, plus malformed, unrelated and
neutral reports. All transitions and errors matched.

## Owner-reported physical validation

The project owner reports that the Stage 2 physical regression checklist
passed, including interface verification, button and dial operation, profile
and group changes, held-output cleanup on unplug and shutdown, reconnection
after renumbering, and independent input devices. This is the owner's report
for the tested setup. No logs or measurements were supplied. It is separate
from automated replay and does not validate Stage 3 or other hardware.
