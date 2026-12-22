# Afsun operator guide

Afsun is an experimental Linux user process. No desktop, network service,
Python interpreter or service manager is needed to run the Rust binary.
The x86-64 GNU/Linux build uses the system loader, libc and libgcc_s.

## Build and install

From source, run `make check`, then `make install` as your regular user.
This installs the binary in `~/.local/bin` and documentation and an example
under `~/.local/share`. Override PREFIX or use DESTDIR to stage the files.
Use `make package` for a compressed archive in target/. An extracted archive
can run in place with `./afsun`. No command here installs a boot service,
sets up automatic start, or changes access to hardware.

Add the binary directory to PATH or use the full path in the commands below.

## Exercise the daemon without devices

Run these commands as the same user. The first command creates a new file
and refuses to overwrite an existing one. Skip it on subsequent runs.

```sh
afsun init
afsun validate
afsun daemon --simulate
```

In a second terminal try the following commands. The simulator prints
proposed output events. It opens no physical input or output devices.

```sh
afsun status
afsun tap K1
afsun report 06 01 1d 00 00 00 00 00
afsun report 06 00 00 00 00 00 00 00
afsun tap DIAL_PRESS
afsun tap +
afsun tui
afsun stop
```

The daemon serves clients over a Unix socket in a private
afsun directory under XDG_RUNTIME_DIR, falling back to ~/.cache.
Only one instance can own the socket. Use `afsun start --simulate` for a
detached simulator, or `afsun start` for a detached live daemon. Closing
the terminal leaves the detached daemon running. Stop it with `afsun stop`.
This does not configure automatic startup or guarantee survival at logout. The line-oriented terminal UI accepts commands
and p, g, d, s, q shortcuts followed by Enter. Quitting the UI leaves the
daemon running. Synthetic press, release, tap, disconnect and hex report commands are
available only in simulation.

## Configure

The default path is `$XDG_CONFIG_HOME/afsun/config.toml`, falling back to
`~/.config/afsun/config.toml`. AFSUN_CONFIG overrides the entire filename.
The sample config shipped with the binary defines ordered arrays of
profiles, button groups and dial modes. The active profile chooses a
group and a mode independently. Use unique names containing ASCII letters,
digits, underscores or hyphens. The words next and previous are reserved.

```sh
afsun profile create work
afsun profile activate work
afsun group next
afsun dial activate scroll
afsun bind DIAL_PRESS Enter
afsun bind K1 F13
afsun bind K2 dial.next_mode
afsun bind + Mouse.ScrollUp
afsun bind - Mouse.ScrollDown
afsun save
```

Use profile, group or dial with list, next, previous, activate NAME,
create NAME, rename OLD NEW or delete NAME. Creation copies the current
item. Select another item before deleting. Changes to selections are
in memory until save or a configuration edit. Binding edits and create,
rename, delete and filter settings save the full current configuration
by atomic replacement. Rewriting TOML loses comments. Reload hand edits
with `afsun reload` before using persistence commands. Invalid reloads
leave the active configuration intact. `afsun show` prints current TOML.

K1 through K10 map to A through J in the observed remote row order.
Missing bindings are disabled. The center action defaults to dial.next_mode,
cycles once per press and wraps. Binding Enter replaces cycling. The physical
center signal is unresolved. Use a button bound to dial.next_mode or a client
command to switch modes on real hardware. Plus and minus refer to observed
keypad signs. Swap their actions if orientation is reversed.

Actions include Ctrl, Shift, Alt, Super, Escape, common Linux key names
without KEY_ (codes 1–255), chords such as Ctrl+KPPlus, Mouse.LeftClick,
Mouse.MiddleClick, Mouse.RightClick, Mouse.ScrollUp, Mouse.ScrollDown,
Mouse.ScrollLeft, Mouse.ScrollRight, disabled, profile.next, profile.previous,
group.next, group.previous, dial.next_mode and dial.previous_mode.
A bounded macro such as `macro:F13,Tab,F14` taps up to 32 simple
actions in sequence without delays. Named Bash actions are separate from macros.

## Run a named Bash command from a button

The following example appends a timestamp when K1 is pressed in the active
group. Run the setup as your regular user. Check `afsun doctor` first for
live access. If a daemon is already running, stop it before changing startup
options. Once started, the daemon works with the terminal closed.

```sh
afsun command set stamp 'date -Is >> "$HOME/afsun-presses.txt"'
afsun start --allow-bash
afsun bind K1 bash:stamp
afsun status
```

This replaces the K1 binding. Use `afsun bind K1 F13` to restore the
shipped drawing binding. Any K1–K10 button, +, - or DIAL_PRESS accepts a
named action. The physical center still lacks a distinct verified signal.
Rotation can launch many commands. At most eight direct Bash children may
run at once. A held key triggers once until released.

`afsun command run stamp` explicitly executes the saved command once without
a device and waits for completion. Bash runs with HOME as its working
directory, without a terminal, with standard streams discarded. Redirect
output to a file if needed. A graphical application needs the appropriate
session environment when the daemon starts. Scripts run with your account's
permissions. Do not put secrets in command-line arguments.

The local script store is `$XDG_CONFIG_HOME/afsun/commands/` (default
`~/.config/afsun/commands/`) even with AFSUN_CONFIG set. The set command
creates or replaces a private script. Only its name appears in the TOML.
Review scripts and bindings before enabling Bash. The opt-in authorizes
all local named scripts for that session. Normal startup blocks them,
simulation never executes them and privileged Bash execution is refused.
Use `afsun daemon --allow-bash` for foreground diagnostics. No live hardware
permissions are necessary to create a command or test it with command run.

## Recent button history

```sh
afsun --log          # newest 33 actions by default, even after shutdown
afsun --log 5        # one-time count
afsun log-limit 50   # save a new default through the running daemon
```

Set top-level `log_limit = 33` in config.toml and reload to configure it
manually. Values range from 0 to 1000. Zero stops recording and hides the
default view. It does not erase existing entries. An explicit count still
reads existing history. The daemon records each accepted remote press and
dial action once. Releases, filtered turns, unrelated input, diagnostics and
direct command runs are excluded. Rows contain UTC time, profile/group/mode,
control, binding and status. Simulated actions are marked simulated. Bash
rows show the name and launched, blocked or failed. Launched indicates a
successful process start, without waiting for a script's exit status.

History lives in `$XDG_STATE_HOME/afsun/history/` (default
`~/.local/state/afsun/history/`). The private file rotates at 2 MiB with
one previous file retained. History includes shortcut names but omits
script bodies and program output.

## Preview configured controls

Use `afsun check` to try physical remote buttons and dial movements with
the saved configuration. Stop the live daemon first. It uses the same
verified keyboard grab, raw decoder, bindings and direction filters as
the live daemon. It needs read access to that event node and its hidraw
sibling. It does not open uinput, execute commands, append history or save
changes. A button bound to switch a profile, group or mode changes only
the current preview. Unsaved daemon selections are not loaded.

Wait for READY, press buttons and turn the dial in any order, then press
Enter on your regular keyboard to finish. A dial row shows the raw sign,
time since the previous raw turn report, decision and proposed action.
The simple filter compares to the last **accepted** turn. At 10 ms,
a reversal 8 ms later is discarded. A reversal exactly 10 ms later passes.
Button presses and same-direction turns are immediate. Neutral reports
do not establish that the center button was pressed.

Optional `afsun check mosart` and `afsun check hp` display the selected
mouse's standard vertical wheel stream using wheel_reversal_ms. The
desktop still receives the original mouse events. These previews work
without grabbing the mouse or forwarding input. Stop any running wheel
proxy before checking. Avoid sensitive applications.

If access requires elevation, use a trusted installation and run only
the preview, for example `sudo "$HOME/.local/bin/afsun" check`. Under
sudo the preview looks up the invoking local user's default config.
For another path use `sudo AFSUN_CONFIG="$HOME/path/to/config.toml" "$HOME/.local/bin/afsun" check`.
Check the printed path and active settings before testing. If startup reports
a held key, release all buttons. Reconnect the remote if the report persists.

For an offline preview use `afsun check --replay /tmp/afsun-dial-fast.log`
with a saved trace from `tools/capture-controls.py --dial-test`. The replay
uses raw report timestamps, starts each direction phase from the saved
configuration and ignores duplicate evdev records. No sudo is needed.

## Test the physical buttons and dial

Use `afsun test` in a terminal with read access to all three evdev and
three hidraw nodes of the supported USB remote. Stop any live remapper
first. This test needs no configuration file, running daemon or uinput
access. If your account lacks access, run only the test with elevation
using a trusted binary. For example, from the checkout after a release build:

```sh
sudo ./target/release/afsun test | tee "$HOME/afsun-controls-test.log"
```

Wait for READY. The test temporarily grabs the remote's evdev nodes.
Its factory keyboard reports appear as hex data and control labels. The
test sends no keys, clicks, scrolls or commands. Other software reading
hidraw directly can still react. After exit, factory shortcuts resume.
This is different from the read-only monitor, which leaves shortcuts active.

1. Press and release K1 through K10 individually in any order.
2. Press and release only the dial center three times without rotating it.
3. Turn clockwise for five slow steps, then try a quick burst.
4. Repeat counterclockwise.

Release the remote, pause briefly and press Enter on your regular keyboard
between stages. Enter after stage four finishes. Type q then Enter to quit
early. There is no timer. Compare the signed report counts for the two
rotation stages. A neutral report cannot uniquely identify the center.
The center stage records all raw reports and non-sync evdev activity to
help distinguish an independent signal. No physical direction is assumed.

## Hardware access and live operation

Run `afsun doctor` to check required remote and uinput access without opening devices.
Run `afsun inspect` to identify the supported keyboard event node and its HID
parent without reading input. `afsun discover` lists all matching remote nodes.
The optional `afsun monitor 10` reads their events for ten seconds and leaves
shortcuts active. Avoid sensitive applications during testing.

An administrator must separately authorize read access to the verified
remote keyboard event node and the hidraw child under the same HID parent,
plus read and write access to /dev/uinput. Mouse mode requires its selected mouse
event node instead of remote nodes. Uinput access permits system-wide
input injection. Limit access to trusted accounts. Avoid broad input-group
membership, blanket device permissions or running the daemon as root.
Device numbers can change after reconnect. Inspect again before granting
access. No installer changes device permissions.

With access provisioned, start `afsun daemon` to enable physical remapping.
Keep an independent keyboard available. Check `afsun status` in another
terminal. The daemon waits for a unique matching USB 28bd:0202 keyboard
with the recorded descriptor. It grabs that keyboard interface, reads its
hidraw sibling and emits virtual keyboard and pointer events. Other remote
interfaces stay untouched. On disconnect it releases synthetic keys and
retries discovery. Stop with Ctrl-C to end the grab. Identical firmware
shortcuts or overlapping physical combinations can be ambiguous.

### Example temporary permissions for a local administrator

Only use this example after checking the paths again with `afsun doctor` and
`afsun inspect`. These numbers came from one session. Granting access to a
stale path could expose another device. Inspect existing ACLs before editing.
The example assumes the account has no existing named entries. It grants the
current user input read access and the ability to inject system-wide input.
Changes last until revoked or until the nodes are recreated. No access is
granted by the installer.

```sh
getfacl /dev/input/event10 /dev/hidraw3 /dev/uinput
sudo setfacl -m "u:$(id -un):r" /dev/input/event10 /dev/hidraw3
sudo setfacl -m "u:$(id -un):rw" /dev/uinput
afsun doctor
```

Stop the daemon before revoking access. Revocation does not close open
file descriptors. Recheck paths and remove only grants created above.

```sh
sudo setfacl -x "u:$(id -un)" /dev/input/event10 /dev/hidraw3 /dev/uinput
```

## Direction correction

`afsun wheel mosart` or `afsun wheel hp` runs a separate foreground mouse
proxy. It temporarily grabs the selected mouse and forwards its buttons,
motion and scroll frames to a virtual pointer. Keep the mouse idle during
startup. Ctrl-C ends the grab. Restart after a disconnect. If the desktop
does not recognize the virtual device, stop using the keyboard. Per-device
desktop settings may differ.

The default wheel_reversal_ms is 10. Run `afsun wheel mosart 15` for a
one-run override or `afsun wheel-ms 15` through the daemon for the next
mouse launch. A zero window disables rejection. The standard and high
resolution streams each reject direction changes strictly inside the
window since their own last accepted event. Same-direction events pass.

Remote rotation has its own profile setting dial_reversal_ms, defaulting
to 10 ms for new configurations. Change the active mode profile with
`afsun dial-ms 15`, or disable the filter with `afsun dial-ms 0`. For experimental direction
locking try `afsun dial-ms 100` then `afsun dial-confirmations 5`. After
an idle gap of 100 ms the first report selects direction. Otherwise five
consecutive opposite reports are needed to reverse. Reset confirmations
to 0 before disabling the window. These filters can discard intentional
reversals or lock onto the wrong initial direction. Raw report counts do
not establish physical step counts.
