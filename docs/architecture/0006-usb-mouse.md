# 0006. Managed USB mice

Stage 5 adds usb-mouse to the shared inventory, session and ownership
model. Stage 4 owner evidence remains in [0005](0005-usb-keyboard.md).
The [legacy wheel observations](../observations/wheel-reversal-filter.md)
motivate the 10 ms default. The [remote dial](../observations/remote-dial-reversal-filter.md)
has separate state and confirmation logic.

## Isolation

Require one USB HID boot mouse interface (03/01/02), relative X and Y,
left button and only representable event families, buttons 272–279 and
relative axes 0, 1, 6, 8, 11, 12. Reject absolute axes, mixed controls,
ambiguous pointer candidates, virtual device paths, specialized remote
ownership and known tablet or receiver markers. The existing full keyboard
driver retains priority where both functions share a single inventory
identity. A separate unsupported sibling does not become a grab target.
Capability and name checks cannot establish wireless pairing. No receiver
or tablet support is inferred.

Resolve by saved policy in a fresh scan. The shared evdev acquisition code
verifies the device number, sysfs path, model, input uniq, physical path,
event types, keys and relative axes before grabbing. Require idle controls
around acquisition. The kernel's exclusive EVIOCGRAB arbitrates with the
legacy wheel proxy. Busy sessions fail closed and the managed daemon retries
without affecting unrelated devices. No process takes over another grab.

## Frame and output contract

Buffer ordered pointer controls across reads through SYN_REPORT. Drop the
session on lost synchronization, unsupported data, EOF or excessive frame
size. Relative motion bypasses bindings and filters. Each nonempty output
pointer report is submitted as one uinput packet, with one trailing sync.
Empty suppressed frames emit nothing. Keyboard outputs use a separate
virtual device. Kernel scheduling across devices and the desktop's
acceleration, DPI, timestamps and scroll interpretation are not reproduced
by Afsun. The virtual pointer is shared, so the desktop may apply one
acceleration profile across several physical devices.

Unbound mouse buttons hold their own Linux button codes through the engine.
Explicit bindings replace those holds. Release uses the original held
outputs even after a group change. The ownership map combines holds across
sessions. Removing an engine releases its remaining keys in reverse order.
Mouse motion never goes to the activity log.

## Wheel contract

Use evdev timestamps in microseconds. The legacy proxy keeps its separate
conventional and fine vertical filters. Managed mice reuse those filters
and add a second pair for horizontal reports. Each stream compares against
its last accepted report, including same-direction updates. Strictly earlier
opposite reports are rejected. Zero disables rejection. This applies before
both native and mapped output. A saved mouse reversal_ms overrides only
wheel_reversal_ms. Changing the effective window retires that mouse session.

Native scrolling retains accepted conventional and high-resolution values.
The shared virtual pointer advertises both resolutions, so conventional-only
sources and synthetic scroll actions also emit the matching 120-unit value
for high-resolution consumers. For mapped directions, an advertised fine
axis is authoritative. Suppress conventional companions and accumulate
120 fine units per action. Direction changes discard opposite residuals.
Conventional-only mapped axes dispatch per signed step. Malformed reports
above 256 detents per event fail closed. Devices advertising fine events
without sending them may fail to trigger mapped actions. No detent inference
or timing rule can perfectly identify unintended hardware reversals.

Software validation uses synthetic sysfs trees, session stand-ins, timestamped
event replay and a recording output sink. Live pointer fidelity and desktop
scroll compatibility require the separate operator checklist.

## Stage 5 owner-reported physical validation

The owner reports that the PixArt HP USB Optical Mouse (03f0:094a,
usb-mouse, location) passed movement and responsiveness, left/right/middle
clicks, dragging, vertical scrolling, rapid reversals, button and direction
remapping, restoration, independent second mouse, disconnect/reconnect,
disable/re-enable and shutdown cleanup. Horizontal and high-resolution
wheels remain physically unverified. These observations are separate from
automated fixtures.

The owner also confirmed that an elevated save replaced config.toml with
a root-owned mode 0600 file. The Stage 5 writer created a private sibling as
the effective account, synced and renamed it. Rename installs that inode
including its owner. This compounds the Stage 4 sudo path discrepancy.
The permission stage should keep configuration writes in the user process
and separate privileged device access. If privileged replacement is ever
necessary, verify the intended owner and directory, preserve ownership on
the temporary descriptor before rename and fail closed. Never relax 0600.

[Stage 6B](0007-wireless-transports.md#atomic-configuration-ownership) implements the targeted replacement fix.
