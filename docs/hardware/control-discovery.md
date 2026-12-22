# Physical control discovery

## Available now: temporary capture script

The temporary Python capture tool needs only the system Python standard library (tested on this x86_64 host):

```sh
python3 tools/capture-controls.py
sudo python3 tools/capture-controls.py --grab --seconds 120 | tee /tmp/afsun-grab.log
```

Authenticate sudo in your own terminal. It affects only this diagnostic process.
The Python tool is investigation scaffolding, not an Afsun runtime requirement.
Its evdev decoder uses the native x86_64 input_event layout; other ABIs are
unverified. Raw reports are printed as hex and evdev records as numeric codes.

## Rust diagnostic

After [Rust setup](../../README.md#install-rust-on-linux), build and discover
as your ordinary user. Discovery found six USB nodes on the test host.
Only the optional monitor command below needs device access. Physical
capture with the Rust monitor still needs validation.

```sh
cargo build
./target/debug/afsun discover
sudo ./target/debug/afsun monitor 120 | tee /tmp/afsun-controls.log
```

If Cargo is not in PATH after a rustup installation, run
`export PATH="$HOME/.cargo/bin:$PATH"` in this terminal first.
Use `cargo build --frozen` when dependencies are cached and offline operation is required.

## Capture behavior and sequence

The monitor opens only USB `28bd:0202` nodes, checks each opened descriptor's
identity, and reads all evdev and hidraw interfaces. It exits on permission
failures, disconnects, or after the duration (1–600 seconds). Ctrl-C stops early.
Discovery uses sysfs without input access. By default, shortcuts remain active.
The Python tool's optional `--grab` requires `--seconds` and uses EVIOCGRAB on
each verified remote evdev node. It refuses missing evdev nodes or multiple
matching USB parents. Wait for "remote evdev nodes grabbed" before pressing
anything. Closing the descriptors on timeout, error or exit releases the grabs.
Other hidraw readers and newly connected devices can still trigger shortcuts.
Stop if applications react. Neither mode changes bindings or permissions.

Close sensitive documents and use a disposable terminal or editor. Keep the primary
keyboard and mouse available. Do not run Codex or Cargo under sudo.

When ready, capture the following sequence with two seconds between actions:

1. Leave the remote untouched for five seconds.
2. Press and release each button once, left to right within each row, top to bottom as viewed
   with the dial at the top. Label their positions in a separate note.
3. Press and release the dial center, if present.
4. Turn the dial three detents clockwise, pause, then three counterclockwise.
5. Hold one button for two seconds and release it.
6. Press two neighboring buttons together, then release them separately.
7. Leave the remote idle until capture ends.

Record approximate elapsed times, physical labels, and unexpected application
effects. Share the saved log and the physical notes for analysis.


Do not treat an absent event as proof that a control is unsupported. Compare raw
reports, repeat the isolated action, and distinguish release reports from center
button activity. The first mapping should record observed report IDs and bytes,
evdev codes, press/release behavior, and confidence for each control.

## Observed USB reports

In afsun-ordered.log, hidraw3 report 06 and event10 showed ten isolated
presses followed by releases. Times are seconds from capture start. The owner confirmed row order for labels A through J. The table shows the first three bytes in hex.
The remaining five bytes were zero.

| Label | Time | Report | Shortcut | evdev key codes |
| --- | --- | --- | --- | --- |
| A | 28.815 | 06 01 1d | Ctrl+Z | 29, 44 |
| B | 29.600 | 06 02 00 | Shift | 42 |
| C | 30.326 | 06 01 12 | Ctrl+O | 29, 24 |
| D | 31.067 | 06 00 2c | Space | 57 |
| E | 31.862 | 06 01 00 | Ctrl | 29 |
| F | 32.553 | 06 01 11 | Ctrl+N | 29, 49 |
| G | 34.795 | 06 04 00 | Alt | 56 |
| H | 35.320 | 06 00 3e | F5 | 63 |
| I | 36.121 | 06 03 1d | Ctrl+Shift+Z | 29, 42, 44 |
| J | 36.612 | 06 01 16 | Ctrl+S | 29, 31 |

Each returned to 06 followed by seven zero bytes. Five pairs of this same
neutral report at 22–27 seconds produced no evdev events. A standalone neutral
report cannot reliably identify a center press.

Candidate dial reports 06 01 56 and 06 01 57 represent Ctrl with keypad minus
and plus. Identical reports sometimes repeat before release. Direction and
reports per detent need physical confirmation. Retain hidraw for investigation
alongside evdev grabs because evdev alone misses repeated identical states.

## Assignment behavior

The ten keys switch groups together. Rotation starts with zoom and follows
the independently selected dial mode. Once a distinct center press can be
detected, it should advance one dial mode per press and wrap around.
A binding such as Enter replaces cycling without changing either selection.
The [Rust remapper](../usage.md) loads these profiles. The Python diagnostics
operate independently. `afsun inspect` verifies the descriptor and keyboard
capabilities without consuming events. `afsun daemon --simulate` accepts
`tap DIAL_PRESS` for testing independent mode selection.

## Identify unlabeled buttons

Run `sudo python3 tools/capture-controls.py --labels` in a visible terminal.
This enables the temporary grab for 120 seconds. Wait for the grab message.
Press and release one button at a time in any order. Sketch the remote and
write each displayed letter at its physical position. A through J correspond
to the ten table rows above in order. Letters identify shortcut reports,
so changing device bindings can change the labels. Overlapping presses can
look like a different button. Dial + and Dial - describe keypad shortcuts,
not verified directions. Neutral reports, including possible center activity,
are silent. The tool prints labels without injecting keys. Ctrl-C ends the test.

## Dial reversal test

Run `sudo python3 tools/capture-controls.py --dial-test > /tmp/afsun-dial-release.log`.
Wait for READY and turn only Dial +. Try slow steps and fast bursts.
Stop turning and press Enter on your keyboard to switch to Dial -.
Repeat in that direction and press Enter again to finish. There is no
timeout. The remote stays grabbed until completion or cancellation with Ctrl-C.
Repeat a run if you accidentally reversed or used the wrong direction.

The terminal shows each raw dial report live, marks opposite signs, and shows phase summaries. The file also records elapsed seconds per phase,
sign and gap since the preceding sign on that node in microseconds. Raw gaps
use userspace read times. Evdev gaps use kernel timestamps for keypad presses,
excluding repeats and releases. Rates use separate denominators. Neither count
measures physical detents. An unexpected raw sign is already present before
desktop processing. This test cannot distinguish encoder, firmware or actual
motion. An evdev-only reversal warrants checking the raw decoder and capture
loss before drawing conclusions. Desktop behavior is isolated by the grab.

The dial log also contains trace lines with complete raw reports (including
neutral states), evdev key transitions and synchronization events. Compare
Ctrl and keypad press/release pairs using kernel_us within each phase.
Try five isolated detents followed by several fast bursts in the same
direction. Rest for two seconds before pressing Enter to allow final releases.

## Observed dial timing

Five slow steps per direction each produced a complete Ctrl and keypad
press/release cycle lasting 9.712–10.120 ms. In one faulty negative step,
minus lasted 0.922 ms before plus replaced it for 8.974 ms. Ctrl stayed down.
During sustained negative rotation 27 cycles contained only positive reports.
A rule accepting only the first direction in each neutral-delimited cycle
therefore cannot reliably recover the physical direction.

## Offline direction lock experiment

Run `python3 tools/dial_replay.py /tmp/afsun-dial*.log` as an ordinary user.
Each phase starts unlocked. The first sign after an idle gap sets direction.
During motion, drop opposite reports until N consecutive opposite reports
arrive. Accept the Nth and switch. The expected phase sign is used only
for scoring. No events are emitted to the desktop.

Each cell counts retained intended / opposite raw reports across the two
phases. Physical step counts are unknown. The captures contain no labeled
intentional reversals within phases.

| Idle gap and N | Stress capture | Earlier dial capture |
| --- | --- | --- |
| Unfiltered | 187 / 148 | 260 / 199 |
| 50 ms, 3 | 178 / 47 | 212 / 76 |
| 100 ms, 3 | 161 / 62 | 168 / 109 |
| 100 ms, 5 | 178 / 29 | 212 / 46 |
| 200 ms, 5 | 149 / 66 | 170 / 79 |
| 200 ms, 10 | 187 / 2 | 144 / 48 |

The 100 ms, five-report setting is a candidate for further testing. It
preserved all ten isolated slow reports and removed the single extra sign
in the short fast capture. With a clean immediate reversal at 10 ms intervals,
it drops four intended reports and accepts the fifth 40 ms after the first.
A shorter reversal can disappear. The strictest setting lost all 116 intended
positive reports in the earlier capture after locking onto an initial minus.
Test intentional short reversals and wrong starts before adopting a default.

## Compare mouse wheel reports

Run as a regular user with elevation limited to the reader when needed.
Desktop scrolling remains active. Scroll up slowly and then in fast bursts,
pause two seconds, press Enter, and repeat downward. Press Enter to finish.
Use separate filenames for repeated runs.

```sh
sudo python3 tools/wheel_test.py --mouse hp > /tmp/afsun-mouse.log
sudo python3 tools/wheel_test.py --mouse mosart > /tmp/afsun-mosart.log
sudo python3 tools/wheel_test.py --mouse mosart --compare-raw > /tmp/afsun-mosart-raw.log
```

The reader verifies the mouse node and excludes keyboard nodes. For MOSART
`062a:4101`, raw comparison verifies the mouse interface descriptor and logs
only the signed vertical wheel byte at offset 5 in report 3. Compare ordered
values, since raw read times and evdev kernel timestamps use different clocks.
Code 8 is the standard wheel and code 11 is the corresponding high-resolution
stream. Count them separately. Diagnostic summaries describe unfiltered input.

| Recording | Upward opposites | Downward opposites |
| --- | --- | --- |
| HP 03f0:094a | 3/4 | 3/5 |
| MOSART evdev | 0/83 | 3/48 |
| MOSART raw comparison | 0/82 | 3/94 |

The HP sample is small. All 176 MOSART raw wheel values in the comparison
matched standard evdev values in order. Across both MOSART runs all six
reversals followed the preceding event by 7.948–8.019 ms. Some correct steps
also arrived about 8 ms apart. Timing alone is insufficient to identify noise.

## Experimental mouse wheel correction

The Python diagnostic previews a 10 ms reversal window by default. It
marks rejected events and keeps the original counts for comparison.
Run `sudo python3 tools/wheel_test.py --mouse mosart --live` to apply
the filter to desktop input until Ctrl-C. Use `--mouse hp` for the HP mouse.
Add `--reversal-ms 15` to extend the window or use 0 to disable filtering.
Options apply to the current process only. No service starts automatically.

Live mode requires libevdev.so.2 and /dev/uinput. Keep the mouse idle
during startup. It temporarily grabs the selected physical mouse and
forwards its events through a virtual mouse. Desktop per-device settings
may differ. Use the keyboard to stop if the pointer becomes unavailable.
There is no automatic reconnect. This mode does not target the XP-Pen dial.

Each vertical wheel stream rejects a sign change strictly within the
window after its last accepted event. Same-direction events pass immediately.
Longer windows may discard intentional quick reversals. In two MOSART
replays the default retained 301 expected standard events and rejected six
opposites. High-resolution events agreed. The recordings contain no deliberate
rapid direction changes within a phase.
