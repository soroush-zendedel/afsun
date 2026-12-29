# 0007. USB receiver functions and native Bluetooth HID

See the [read-only investigation](../hardware/stage6-transports.md) for
the observed topology and report lengths and [usage](../usage.md#stage-6-wireless-validation)
for physical checks. Stage 5 owner evidence is in [0006](0006-usb-mouse.md).

## One USB parent, separate streams

Inventory builds physical identity before splitting the observed MOSART
062a:4101 topology. Duplicate evidence across physical parents pauses all
their functions, including partially enumerated receivers. A candidate
includes the function in the fresh-open comparison. Saved IDs append
`-00-keyboard` or `-01-mouse` to the usual receiver model and encoded
serial or explicitly accepted location. Validation requires the corresponding
usb-keyboard or usb-mouse driver. An unmanaged sibling group has no driver.
These suffixes identify USB interfaces and stream roles. The receiver can
multiplex paired units and Afsun cannot tell those units apart. Pairing
changes may change which peripheral supplies input.

Only this observed receiver layout bypasses generic wireless name rejection.
Require the correct parent, HID_ID, exact saved report descriptor, interface
number, USB boot protocol and one isolated, representable event interface per
role. Consumer, system and absolute siblings remain outside both sessions.
No receiver hidraw access is needed. A different firmware descriptor needs
review. Other USB devices keep existing selection rules. USB bus metadata
alone cannot prove whether a cable or a radio connects a peripheral.

Each function uses its own existing Fleet slot, engine, profile, filter state
and exclusive evdev grab. The shared output owner table releases the last
owner only. A busy legacy wheel grab blocks the managed mouse and vice
versa. Nothing falls back to reading an ungrabbed stream. Loss of the USB
receiver removes both sessions. Power loss of one peripheral while its
receiver stays connected may be invisible to Linux. No per-unit disconnect
signal or radio protocol is assumed.

## Native Bluetooth

The [controlled trace](../hardware/stage6-transports.md#stage-6b-controlled-physical-evidence)
supports the existing RemoteDriver and Remote session for bus 0005,
model 28bd:0202. The driver has transport-specific saved identifiers
`usb-28bd-0202` and `bluetooth-28bd-0202`. Legacy automatic selection,
USB diagnostics and raw discovery stay USB-only.

The Bluetooth policy uses the existing `-b` ID with the hex-encoded
lowercase address. Require consistent input uniq across siblings matching
HID_UNIQ, uniqueness in inventory, exact descriptor, HID_ID, isolated
keyboard capabilities and a single raw interface. No local adapter path
fallback is permitted. An address is a connection identifier. Re-pairing,
privacy rotation or firmware changes can invalidate it. It is not proof
of a permanent hardware identity. Missing, changed or conflicting evidence
pauses the saved selection. USB and Bluetooth require separate opt-in
and may use the same profile. No BlueZ dependency or transport merging.

Fresh inventory resolves current nodes. Diagnostics and managed sessions
share a nonblocking exclusive file lock on the checked raw descriptor.
Verify its opened sysfs target and recheck inventory. Only the matching
keyboard evdev node is acquired, verified and exclusively grabbed for live
use. Reject pending data at acquisition to avoid duplicating factory
shortcuts. The shared raw stream supplies input. Reports other than ID 6
never reach the engine. Invalid ID 6 lengths fail the session. Mouse and
stylus evdev siblings stay available. The passive diagnostic still works
when the remote is unmanaged. Its optional grab uses the same checks.

Direct-read transports timestamp dial actions with elapsed monotonic host time
at dispatch. Bluetooth Vendor Mode attaches a monotonic host timestamp to each
dial report when the GATT notification is received and preserves it through
the session queue. This avoids compressing report intervals when the daemon
drains a batch; it is still a host receipt timestamp, not a radio or encoder
timestamp. Each Fleet engine applies its existing filter exactly once.
Without confirmations a reversal strictly inside the window measured
from the last accepted step is dropped. Same-direction steps are accepted.
The exact boundary passes. With confirmations the existing consecutive
opposite-step logic applies. The default is 10 ms, with the same profile
settings and optional device reversal_ms override as USB. No transport gets a
second filter or direction inference.

EIO or ENODEV with confirmed disappearance of the original sysfs raw node
is reported as a Bluetooth disconnect. Preserve the underlying error if
the node remains or disappearance cannot be established. On read failure,
loss or ambiguous identity, Fleet drops the session and releases only
its synthetic ownership. A verified reconnect gets a fresh decoder and
engine. Saved preferences survive. No pairing or radio operations occur.

## Atomic configuration ownership

Stage 5 exposed a root-owned replacement after an elevated save. The writer
now opens directory components without following symlinks, pins the directory
through /proc/self/fd and validates a single-link regular file owned by the
invoking UID. Sudo replacement requires an existing configuration and an
invoking-user-owned directory without group or other write access. Initialize
new files as the regular user. The elevated writer stages in a private
directory, restores the original UID and GID on the new file descriptor and
keeps only the original owner read/write bits. It syncs the file and rechecks
destination identity and permissions before atomic rename. Validation,
ownership or permission failure aborts publication. Existing root-owned user
files require explicit recovery. No directory ownership is changed.
Long-term separation of device privileges from configuration editing remains
a separate stage.
