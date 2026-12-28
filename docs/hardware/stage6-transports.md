# Stage 6 transport investigation

## Initial read-only metadata

Regular-user sysfs metadata only. No input reads, pairing or driver changes.
The MOSART 062a:4101 receiver had no serial or input uniq. USB HID boot
interface 00 (03/01/01, 65 descriptor bytes) had one keyboard event stream,
163 key bits, no axes. Interface 01 (03/01/02, 168 bytes) had four event
streams. One has five mouse buttons and relative bitmap 1943 (X/Y, both
wheels and fine companions), no absolute axes. Consumer Control, System
Control and absolute-axis siblings must be left alone. There is one raw
node per HID parent. Physical paths end in /input0 and /input1 at the same
USB port. These facts identify receiver functions only. Neither paired
peripheral IDs nor the radio protocol were established. Reuse evdev
keyboard and mouse sessions with role-specific verification.

The directly connected Shortcut Remote uses bus 0005 and 28bd:0202 under
UHID. HID_UNIQ agreed with input uniq and the owner-reported address.
HID_PHYS identifies the local connection, unsuitable as a remote ID.
One scan cannot prove address stability or distinguish a randomized address.
USB 8087:0a2a is the controller, not an enrollment target.

| Descriptor | Bytes | Input report ID and total bytes including ID |
|---|---:|---|
| USB 0 | 102 | 9 (8), 6 (8) |
| USB 1 | 109 | 7 (10) |
| USB 2 | 36 | 2 (32) |
| Bluetooth | 286 | 9 (8), 1 (8), 6 (8), 7 (10) |

The report 6 declaration matches USB byte for byte. Bluetooth has one
shared hidraw node (root, 0600) and three evdev children. The keyboard has
163 keys, no axes. Mouse has six buttons, wheels and three absolute axes.
Stylus has four buttons and five absolute axes. Never grab either sibling.
The shared descriptor alone cannot establish shortcut usages, timing,
neutral behavior, dial signs or disconnect behavior. Subsequent owner captures are recorded below.

## Stage 6B preliminary owner capture

The owner received these Bluetooth frames using the original passive
diagnostic. Factory shortcuts reached the desktop and interrupted the
button sequence. These are individual observations, not an ordered trace.

| Observed bytes (hex) | Existing USB decoder output | Physical interpretation pending |
|---|---|---|
| 06 01 57 00 00 00 00 00 | `[("+", true)]` | positive, possibly clockwise |
| 06 01 56 00 00 00 00 00 | `[("-", true)]` | negative, possibly counterclockwise |
| 06 00 00 00 00 00 00 00 | `[]` | neutral in the observed context |
| 06 03 1d 00 00 00 00 00 | `[("K9", true)]` | possible K9 press |

The owner observed opposite dial reports less than 10 ms apart during
rapid reversals. The diagnostic applies no reversal filter. The USB decoder
is stateful, so a neutral snapshot following a held key can produce a
release. Physical mapping, direction and release parity remain open.

## Controlled capture

The owner can opt into `bluetooth-test --grab --seconds 60`. The default
remains passive for 30 seconds. Both accept 1 through 120 seconds.
Require one matching Bluetooth remote, consistent identity, the captured
descriptor, one raw node and one keyboard on the same HID parent with
163 keys, event bitmap 100013 and no axes. Recheck the opened raw device
and fresh inventory. Reserve the raw node with an advisory file lock.
The optional evdev grab additionally verifies the opened keyboard's bus,
model, physical path, uniq and capabilities, requires idle keys and fails
on conflicting exclusive access. No fallback grab is attempted.

Only this keyboard is suppressed. Other clients can read hidraw outside
the advisory locking convention. Mouse, stylus and other independent
paths may still deliver actions. Log every recognized frame with elapsed
microseconds at read time. These timestamps include scheduling delays.
Only ID 06 enters the unchanged USB decoder. Other reports cannot change
the keyboard state. Unexpected framing ends the session with the bytes
recorded. Passive and controlled capture timestamp reports at read time
and send complete lines to a separate writer that flushes each one.
Only trace lines go to stdout. START and END use stderr. The reader never
waits for terminal or pipe writes during a grab. If the 65,536-message
queue fills, stop capture, release the keyboard and raw HID lock, then
forward the last line and report the overflow. A stalled destination can
delay log completion after release. A broken pipe or failed write can
leave an incomplete log and causes an error.
The command neither creates virtual devices nor loads mappings.

Follow the [guided test and separate disconnect check](../usage.md#bluetooth-shortcut-remote-checklist).
The owner has since completed controlled captures. Repeat diagnostic checks only with managed Bluetooth disabled.

## Stage 6B controlled physical evidence

The owner captured 123 reports in owner button capture and 716 in
earlier owner capture. A third file, empty owner capture, was empty. Both nonempty
logs contained eight-byte report 06 frames and transitions for K1 through
K10. The shorter trace contains 58 neutral frames, 22 button frames,
30 positive and 13 negative turns. Each button had two decoded press and
release pairs except K4, which had four. These are counts from the trace,
not a measurement of mechanical switch behavior.

| Owner control or interpretation | Observed bytes in hex |
|---|---|
| K1 | 06 01 1d 00 00 00 00 00 |
| K2 | 06 02 00 00 00 00 00 00 |
| K3 | 06 01 12 00 00 00 00 00 |
| K4 | 06 00 2c 00 00 00 00 00 |
| K5 | 06 01 00 00 00 00 00 00 |
| K6 | 06 01 11 00 00 00 00 00 |
| K7 | 06 04 00 00 00 00 00 00 |
| K8 | 06 00 3e 00 00 00 00 00 |
| K9 | 06 03 1d 00 00 00 00 00 |
| K10 | 06 01 16 00 00 00 00 00 |
| Positive dial | 06 01 57 00 00 00 00 00 |
| Negative dial | 06 01 56 00 00 00 00 00 |
| Neutral | 06 00 00 00 00 00 00 00 |

The longer trace includes multi-usage snapshots such as
`06 01 1d 2c 00 00 00 00`. Exact physical overlaps and sustained holds
still need independent checks. Neutral snapshots can release held controls.
Those initial captures did not independently label a center signal.

## Later owner-reported Bluetooth center observation

The owner later physically confirmed that pressing the Bluetooth remote's
dial center produces `06 00 00 00 00 00 00 00`, no reports arrive while the
center is held, and release produces a second identical report. The behavior
was repeatable. The preserved `the owner-provided capture` trace
contains two pairs of this frame (four reports total). This is owner-reported
physical evidence, separate from automated fixture replay. The capture has no
idle/action annotation beyond the owner's labeled physical test.

Review of the earlier unlabeled `the owner-provided capture` capture found
three neutral frames after a negative dial frame and twelve after a positive
dial frame (the latter run spans about 43.599–44.874 seconds). Those runs
were not labeled as center presses and show why duplicate neutral counting
alone is insufficient.

The pair alone is not yet a safe decoder rule. Ordinary key releases and
dial-neutral transitions can also produce a neutral snapshot. The evidence
does not yet answer how center overlaps a held key or dial rotation, or how a
missing press/release report is recovered. USB center behavior remains
unconfirmed and must be tested separately. The current driver intentionally
does not emit `DIAL_PRESS` from these reports.

## Correlated Bluetooth center capture

The newer owner capture `the owner-provided capture` records the
center sequence together with evdev events. A center-neutral report at
5.280928 s and its matching release-neutral at 8.273056 s have no nearby
EV_KEY events. Between them, K1 press/release has evdev records around
5.829/5.993 s; its release-neutral is therefore distinguishable in this
sample. The capture repeats the pattern with K5: a no-event neutral at
18.578003 s, K5 events around 20.086/20.251 s, and a no-event neutral at
20.896135 s. These observations support retaining center state across a
tracked key press/release.

Dial release reports also have nearby evdev key-release activity in this
capture, including the rapid-reversal sequence. HID and evdev read lines are
asynchronous; the observed correlated records are only microseconds apart,
and reversal bursts can place release/press events close together. This one
trace does not characterize larger buffering delays. Offline candidate replay
of the older raw-only H4xx2l trace produces seven possible neutral pairs in
unlabeled post-dial runs. Because those captures have no evdev stream, this is
a false-positive warning for neutral toggling rather than a verified count of
center presses.

The paired sequence is not yet sufficient for live decoding. A neutral after
a key or dial release can be recognized in some cases, but duplicate neutral
frames with no EV_KEY activity remain ambiguous with center edges. A missed
center report cannot be detected from hidraw bytes alone, and simultaneous
center/dial behavior has not been captured. The offline candidate tool and
regression tests are deliberately separate from the live decoder.

Opposite dial frames in the shorter capture occurred 27, 6417, 7794 and
9841 microseconds apart. Bluetooth delivery can batch several reports.
The host read interval does not establish a mechanical reversal interval.
The owner requires reversal suppression. The default 10 ms filter suppresses
six turns during offline replay of this trace using the last accepted turn.
The observed bytes and elapsed read times are preserved in
[the replay fixture](../../tests/fixtures/bluetooth-remote.hex).
USB and Bluetooth paths produced identical normalized events for all 123
frames in software. Physical live output remains unvalidated.
That statement described evidence available at the time. The owner later
reported successful live Bluetooth remapping; see the physical validation
section below.

The owner disconnected the Bluetooth link through bluetoothctl. The
diagnostic stopped early with EIO (5). After reconnecting, hidraw0 had
become hidraw3. The same matching HID_UNIQ and input uniq, model and
286-byte descriptor were observed. One successful reconnect supports
explicit address-based selection on this setup. Adapter changes, privacy
addresses, firmware changes and re-pairing still need separate evidence.
No pairing or connection changes were made by Afsun.

MOSART keyboard and mouse discovery and offline tests passed. Physical managed
remapping was pending at this point; the owner's later reported validation is
recorded below.

## Stage 6 owner-reported physical validation

The owner later reported successful concurrent management of five devices:

| Device | Transport | Hardware ID |
|---|---|---|
| HP Business Slim Keyboard | Wired USB | 03f0:334a |
| PixArt HP Optical Mouse | Wired USB | 03f0:094a |
| MOSART Keyboard | USB wireless receiver | 062a:4101 |
| MOSART Mouse | USB wireless receiver | 062a:4101 |
| XP-Pen Shortcut Remote | Native Bluetooth | 28bd:0202 |

Reported checks included ordinary keyboard and pointer behavior, independent
MOSART management, independent enable/disable, receiver disconnect/reconnect,
synthetic key/button cleanup, Bluetooth remapping, live target dial-mode
changes, independent reversal windows, persistence across daemon restarts,
runtime inspection, and preserved configuration ownership after elevated
saves. This is owner-reported physical validation, separate from offline
fixtures; no hardware logs or timing measurements are implied.

The preferred settings on that setup are 10 ms for the USB remote, 200 ms
for the Bluetooth remote, and 10 ms for mouse wheel filtering. The Bluetooth
200 ms value is a user override, not a default. During one disconnect while a
Ctrl-mapped remote button was held, synthetic Ctrl was released and other
keyboards remained usable. The remote did not reconnect normally on that
occasion; toggling the host Bluetooth controller restored the link. Cause is
unknown. This observation does not establish an Afsun defect. No automatic
adapter recovery or pairing changes are implemented.

## Experimental vendor-mode diagnostic

`afsun vendor-test usb` verifies one USB 28bd:0202 parent, the checked-in
36-byte vendor HID descriptor, USB interface ancestry, endpoint metadata, and
the corresponding standard-HID keyboard. Activation is an explicit,
time-bounded diagnostic only: after a typed confirmation it sends one 32-byte
HID output report beginning `02 b0 04`, reads raw reports, and decodes
full-state `02 f0` frames plus `02 f2` heartbeats. It grabs only the verified
remote keyboard event interface to suppress its standard factory shortcuts;
no synthetic output is created. At the time this diagnostic was first
implemented, its decoder was not connected to production remapping. The later
ACK05 Vendor Mode integration described in
`docs/architecture/0015-ack05-vendor-mode.md` now reuses that decoder through
explicit per-device driver selection.

The protocol facts were implemented independently from the Linux
`XPPen__ACK05.bpf.c` descriptor/bit definitions and published protocol
descriptions. The RomainGehrig repository does not declare a license, and the
kernel BPF source is GPL-2.0-only; neither implementation was copied into
Afsun. The diagnostic uses the separately documented mode-request bytes. USB
physical activation and recovery were subsequently confirmed by the owner;
the kernel driver binding is displayed before activation, but Afsun does not
unbind it or send additional report/string-descriptor, LED, group, firmware,
or OTA operations.

`afsun vendor-test bluetooth` only reads BlueZ's existing managed objects. It
reports FFE0 service/characteristic paths, properties, and flags without
subscribing or writing. The separate `bluetooth activate` command requires an
already connected and resolved remote, matching current BlueZ address and
Linux HID unique identifier, verified model/descriptor, and the expected
characteristic flags. It subscribes to 0002 and 0003, captures notifications
from both, waits for a heartbeat, then sends one request to 0001 using the
explicitly selected write-without-response or write-with-response behavior.
It does not pair, connect, use OTA, or automatically retry with another write
type. The source protocol implementations disagree on readiness/write details
and may describe different revisions. `--ready immediate` is a separately
selectable readiness policy for a revision with evidence that requires the
command before a heartbeat; it is never tried automatically. If the mode does
not return, use normal operating-system disconnect/reconnect and report the
exact transport and capture; do not reset the adapter or change pairing as
part of this test.

## Owner-confirmed ACK05 vendor-mode evidence

The owner successfully activated USB vendor mode using the verified 36-byte
vendor HID descriptor on interface 02 and Bluetooth vendor mode over FFE0
without sudo. Bluetooth used heartbeat-gated write-without-response. The owner
observed every physical button, including K11 center, its press, hold and
release independently, both dial directions, and dial rotation while holding
K11 on both transports. USB report frames were 32 bytes; Bluetooth frames
were 10 bytes. Both transports exposed the same confirmed control-state
structure. These transport facts support sharing the decoder, with distinct
acquisition and frame-length checks.

Rapid opposite-direction dial reports still occur on USB and Bluetooth.
Production Vendor Mode feeds dial turns through the existing per-session
configured reversal filter; it does not add another filter or change the
default. Firmware may omit some bits from certain simultaneous button
combinations, so Afsun does not claim unrestricted multi-button rollover.
After Bluetooth testing, Standard-HID daemon startup succeeded with five
active devices and preserved settings. This is owner-reported physical
evidence, separate from offline tests; it does not prove every revision or
every Bluetooth recovery sequence.
