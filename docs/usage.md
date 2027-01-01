# Afsun operator guide

Afsun is an experimental Linux input remapper. Its user process does not
need a desktop environment, Python, or a service manager. Release artifacts
are being prepared for GNU/Linux x86_64 and AArch64. They are built on Ubuntu
22.04 and require glibc 2.35 or newer and libgcc_s.

## Per-device profile workflows

Each enrolled device has an independent ordered profile sequence. Shared
profiles remain reusable across devices; new profiles are not automatically
assigned to existing devices. A newly enrolled device starts with the
configuration's currently active profile. Older configurations with no
`profile_order` field retain legacy behavior, where every shared profile is
selectable.

Binding resolution is: device-profile override, global device override,
shared profile/group binding, then native passthrough or the established
application default. Existing `[devices.bindings]` entries remain global
device overrides. `disabled` is an explicit binding at its scope. Removing an
override with `inherit`/unbind reveals the next lower scope. Profile-specific
group, dial mode, and reversal settings follow device-profile > global-device
> shared-profile/default ordering. Driver mode, identity, enrollment, and
permissions remain device-level.

Profile switching affects only the device that generated the action. It
releases held synthetic controls and cancels repeat/cycle state before using
the new profile, preventing a changed binding from losing a physical release.
The selected profile is saved per device, including changes made by
`profile.next` or `profile.previous`, and restored after daemon restart or
reconnection.

### Terminal and Firefox on one shortcut remote

Use the Bluetooth identity shown by `afsun devices` in place of `ID`. The USB
and Bluetooth entries are separate enrollments and can share profile
definitions without sharing runtime selection or device overrides.

```sh
afsun profile create Firefox
afsun devices profiles ID add Firefox
afsun devices profiles ID move 2 1   # optional; Firefox becomes first
afsun devices profile ID personal

# Global device scope keeps navigation available in every profile.
afsun devices bind ID K9 profile.next
afsun devices bind ID K10 profile.previous

# Device-profile settings apply only to this remote while in Firefox.
afsun devices profile-bind ID Firefox K1 Ctrl+T
afsun devices profile-bind ID Firefox K2 Ctrl+Tab
afsun devices profile-bind ID Firefox K3 Ctrl+Shift+Tab
afsun devices profile-bind ID Firefox K4 Ctrl+W
afsun devices profile-bind ID Firefox K7 Ctrl+R
afsun devices profile-setting ID Firefox dial zoom

# Terminal mappings can be local to this remote as well.
afsun devices profile-bind ID personal K1 Ctrl+L
afsun devices profile-bind ID personal K2 Ctrl+Shift+V
afsun devices profile-bind ID personal K3 Ctrl+Shift+C
afsun devices profile-bind ID personal K4 Enter
afsun devices profile-bind ID personal K7 Ctrl+C
afsun devices profile-setting ID personal dial scroll
```

The TUI's device Profiles screen manages profile assignment, selection,
creation, duplication, rename and order. The binding browser labels both the
device and the profile being viewed, alongside the active runtime profile;
browsing another profile does not activate it. Every edit offers a
destination-scope selector and defaults to `This device / <viewed profile>`.
That destination is independent from the displayed effective binding source.
For example, editing a K1 that currently comes from the global device scope
while viewing Firefox creates a Firefox-only override by default. Choose
`This device / all profiles` or `Shared profile / <viewed profile>` only when
you intend the wider effect. Shared edits show affected assigned devices.

Use the separate **Manage global device bindings · all profiles** browser for
permanent controls such as K9=`profile.next` and K10=`profile.previous`.
Repeat, cycle, cycle-repeat, disable, and restore operations use the same
destination selector. Restore removes only the override at the selected
scope; lower-precedence behavior becomes effective again.

The TUI's Detect and add action captures from the selected active device but
passes the viewed profile to the Wizard for inspection and saving. It does
not activate an inactive viewed profile. An edit to the active profile
applies immediately; an edit to another profile takes effect when that
profile is selected.

Use `afsun devices profile-unbind ID PROFILE CONTROL` to remove
one device-profile override and expose the lower scope, or
`afsun devices profile-disable-binding ID PROFILE CONTROL` to explicitly
disable it. Existing `devices bind`, `unbind`, and `disable-binding` commands
keep their global-device scope.

Cycles and cycle policies use matching device-profile commands:

```sh
afsun devices profile-cycle ID Firefox K5 replace KEY_A KEY_B KEY_C
afsun devices profile-cycle-repeat ID Firefox K5 cycle 300 100
afsun devices profile-cycle ID Firefox K5 list
afsun devices profile-cycle ID Firefox K5 inherit
```

`afsun devices profile-setting ID PROFILE group|dial|reversal-ms VALUE` sets
profile-specific device settings; `inherit` removes that override. Removing a
profile from a device's selectable list does not delete the shared definition
or its saved overrides. Shared profile edits can affect every device assigned
to and inheriting that profile/group; device-profile overrides still win.
The Wizard warns before a profile-specific binding shadows a global
`profile.next` or `profile.previous` action on the same control.

## Sequential macros

A macro runs its complete ordered sequence after one physical activation.
That differs from a single binding (one action), Hold-to-Repeat (repeat one
action while held), a cycle (run the next action on each activation), and
Cycle Repeat (advance a cycle while held). Macros cannot be combined with a
cycle or Hold-to-Repeat on the same control. A second trigger while that
device/control's macro is still running is ignored; it is not queued.

The TUI binding editor and `afsun wizard` can create or edit a macro with
action, literal text, and explicit delay steps, set a default interval, and
review the complete sequence before saving. For example, a macro can emit
`clear`, wait 100 ms, then tap Enter. Editors do not execute actions during
review. Save applies the selected scope immediately and persists it atomically.
Changing a profile/group, editing the running macro, starting capture,
disconnecting, or stopping the daemon cancels its pending steps.

Text entry sends physical evdev key events for printable ASCII using a
US-QWERTY mapping. The host keyboard layout interprets those events, so text
can differ on another layout. Unicode text, clipboard integration, and shell
execution are not supported.

Example commands (replace `ID` with an enrolled device identity):

```sh
# Type clear, wait 100 ms, then press Enter on this device in all profiles.
afsun devices macro ID K1 replace 30 text:clear delay:100 action:Enter

# Firefox-only macro for the selected device.
afsun devices profile-macro ID Firefox K1 replace 30 action:Ctrl+L text:https%3A%2F%2Fexample.com action:Enter

afsun devices macro ID K1 list
afsun devices profile-macro ID Firefox K1 inherit

# Drawing profile: two shortcuts with a deliberate pause between them.
afsun devices profile-macro ID Drawing K1 replace 30 action:Ctrl+Shift+S delay:200 action:Ctrl+Shift+P
```

CLI macro steps are `action:ACTION`, `text:TEXT`, and `delay:MILLISECONDS`.
Percent-encode spaces and punctuation in text tokens (the TUI and Wizard do
this encoding automatically). The resolution order is device-profile macro,
global device macro, shared profile/group macro, then the lower-scope binding
or native behavior. Removing a macro at a scope restores lower-scope
inheritance. A device-profile edit defaults to the viewed profile and does not
activate an inactive profile. Shared macros can affect compatible devices
assigned to and inheriting that profile/group.

A definition allows at most 64 source steps, 256 printable ASCII characters
per text step, a 0–10,000 ms default interval, explicit delays up to 60,000 ms,
and a calculated duration up to 120,000 ms. Text expands to key taps; there is
no clipboard or shell execution. Physical text output depends on the active
keyboard layout.

Configuration version remains 1. Optional `profile_order` and
`profile_overrides` fields are additive. Existing files and `[devices.bindings]`
are not reinterpreted or rewritten. The saved active profile remains in the
existing `profile` field.

The saved shape is conceptually:

```toml
[[devices]]
id = "<transport-specific-device-id>"
profile = "personal"
profile_order = ["personal", "Firefox"]

[devices.bindings] # global device scope; applies in every profile
K9 = "profile.next"
K10 = "profile.previous"

[devices.profile_overrides.Firefox.bindings]
K1 = "Ctrl+T"
K2 = "Ctrl+Tab"

[devices.profile_overrides.personal]
dial = "scroll"
```

These are optional tables under each existing saved-device entry. They do not
change the top-level configuration version or make discovery/runtime node
numbers persistent.

## Build and install

From source, run `make check`, then `make install` as your regular user.
This installs the binary in `~/.local/bin` and documentation and an example
under `~/.local/share`. `make uninstall` removes only those user-local Afsun
files and leaves configuration, cache and state untouched. Override PREFIX or
use DESTDIR to stage files. `make package` creates a Linux tar archive and
`make deb` creates a Debian/Ubuntu package in `target/`; neither package is
published or changes device permissions. No install command starts a daemon.

### Binary releases

Release CI is configured for native GNU/Linux x86_64 and AArch64 builds on
Ubuntu 22.04. AArch64 is not release-validated until its first CI run passes.
The bundled binary needs glibc 2.35 or newer and libgcc_s;
Rust, Cargo and Python are build/test tools only. Bluetooth Vendor Mode uses
the system BlueZ D-Bus service. Normal evdev/uinput operation requires the
Linux evdev and uinput interfaces. Device access is set up separately and
explicitly.

Download the matching archive or Debian package from the
[GitHub Releases page](https://github.com/soroush-zendedel/afsun/releases).
Check the published SHA256SUMS before installation. For a user-local archive
install, extract it and run ./install.sh as your regular user. It installs
only the executable, example configuration and documentation under ~/.local;
it does not touch ~/.config/afsun, enroll hardware, change permissions, start
the daemon or activate Vendor Mode. Run ./uninstall.sh from the extracted
directory to remove those user-local installation files.

For Debian/Ubuntu, install the .deb with the package manager. Package
installation places the executable and documentation but does not add groups,
install udev rules, enroll devices, or start Afsun. Remove it with
sudo apt remove afsun; user configuration and state are retained.

A source checkout is not needed for binary installation. The first run remains
explicit: afsun setup, then afsun start, then afsun.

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
Stopping an already stopped daemon succeeds with an `already stopped`
message only when the lifecycle lock is free; a daemon that is unresponsive
while still holding its lock is reported as an error and is not treated as
stopped.
This does not configure automatic startup or guarantee survival at logout.
Run `afsun` or `afsun tui` in a terminal to open the interactive dashboard.
Quitting the TUI leaves the daemon running. Synthetic press, release, tap, disconnect and hex report commands are
available only in simulation.

## Status and device health

`afsun status` is a read-only summary of daemon availability, enrolled device
states, and effective settings. It uses concise display names; full saved
hardware identities remain available from `afsun devices inspect ID` and the
verbose status view. Active settings are read from the daemon session. Saved
settings for disabled or disconnected devices are labelled as saved rather
than presented as live runtime state.

```sh
afsun status
afsun status --verbose
afsun status --json
```

A terminal at 80 columns uses one compact device table. Names and counts below
are illustrative:

```text
Afsun status
Service: Running
Devices: 5 enrolled · 5 active
Paused: 0 · disconnected: 0 · disabled: 0

Devices
DEVICE                  TRANSPORT     STATE                     REVERSAL
HP Business Slim Key…   USB           Active                    —
HP USB Optical Mouse    USB           Active                    wheel 10 ms
MOSART keyboard         USB receiver  Active                    —
MOSART mouse            USB receiver  Active                    wheel 10 ms
Shortcut Remote — Blu…  Bluetooth     Active                    dial 200 ms

Shortcut remotes
• Shortcut Remote — Bluetooth · Vendor Mode
  Dial: scroll · Center: dial.next_mode
  Controls: K1–K11 (DIAL_PRESS) and dial turns
```

Terminals narrower than 70 columns use stacked device rows. Example:

```text
Afsun status
Service: Running
Devices: 2 enrolled · 1 active · 0 paused · 1 disconnected · 0 disabled

Devices
• Shortcut Remote — Bluetooth
  Transport: Bluetooth
  State: Active
• MOSART keyboard
  Transport: USB receiver
  State: Disconnected — no current inventory…
```

Verbose mode also prints source lines beneath applicable configuration rows
and retains technical identities. For example:

```text
Effective configuration
DEVICE                          PROFILE       GROUP         DIAL MODE   REVERSAL
Shortcut Remote — Bluetooth     personal      drawing       scroll      dial 200 ms
  Sources: profile active runtime; group active runtime; runtime active
  Dial source: active runtime
  Filter source: device override

Technical details
• Shortcut Remote — Bluetooth
  ID: 0005-example-identity
  Driver: bluetooth-28bd-0202
  Identity policy: bluetooth
  Permission: available
  State: Active
  Runtime capabilities: configured controls: K1–K11 (DIAL_PRESS) and dial turns
```

JSON mode is newline-terminated, has no terminal color codes, and is suitable
for redirected output. The top-level `schema_version` is currently `1`.
`daemon_running` and `managed_mode` describe the service; the counters
summarize the saved device entries. `active_devices` is `null` in legacy
single-remote mode, where managed-device counts are unavailable. Each item in
`devices` includes its stable saved `id`, friendly `display_name`, transport,
type, state and optional explanation. Its `settings.runtime` boolean tells
scripts whether settings came from an active session; `remote` is present only
for supported managed shortcut remotes. `global_settings` contains the active
global profile, group, dial mode, dial reversal window, and whether the daemon
is running when there are no saved device entries; otherwise it is `null`.
`command_execution` is either `null` when the daemon does not answer, or an
object containing `enabled_for_session`, `running_commands`, and `simulated`.
This reports authorization and direct children only, never command source or
output.

When a daemon is running, JSON also includes an optional `notifications`
string with the daemon's user preference and session-service availability.
It does not include notification payload history.

Representative JSON (the identifier is illustrative):

```json
{
  "schema_version": 1,
  "daemon_running": true,
  "managed_mode": true,
  "enrolled_devices": 1,
  "active_devices": 1,
  "paused_devices": 0,
  "disconnected_devices": 0,
  "disabled_devices": 0,
  "permission_required_devices": 0,
  "activation_failed_devices": 0,
  "warnings": [],
  "global_settings": null,
  "devices": [
    {
      "id": "0005-example-identity",
      "name": "Shortcut Remote Keyboard",
      "display_name": "Shortcut Remote — Bluetooth",
      "identity_policy": "bluetooth",
      "transport": "Bluetooth",
      "device_type": "Shortcut remote",
      "state": "active",
      "detail": null,
      "driver": "bluetooth-28bd-0202",
      "runtime_capabilities": "configured controls: K1–K11 (DIAL_PRESS) and dial turns",
      "permission_available": true,
      "settings": {
        "profile": "personal",
        "profile_source": "active runtime",
        "group": "drawing",
        "group_source": "active runtime",
        "dial_mode": "scroll",
        "dial_source": "active runtime",
        "reversal_control": "dial",
        "reversal_ms": 200,
        "reversal_source": "device override",
        "runtime": true
      },
      "remote": {
        "driver_mode": "vendor-mode",
        "configured_controls": "K1–K11 (DIAL_PRESS) and dial turns",
        "runtime_controls_available": true,
        "center_action": "dial.next_mode"
      }
    }
  ]
}
```

Color is used only when stdout is a terminal, `TERM` is not `dumb`, and
`NO_COLOR` is unset. Non-terminal output and JSON contain no ANSI escapes.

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
cycles once per press and wraps. Binding Enter replaces cycling. Standard HID
does not expose the verified center signal. Explicit Vendor Mode exposes it as
`DIAL_PRESS`, while preserving the same engine actions. Plus and minus refer
to observed keypad signs. Swap their actions if orientation is reversed.

Actions include Ctrl, Shift, Alt, Super, Escape, common Linux key names
without KEY_ (codes 1–255), chords such as Ctrl+KPPlus, Mouse.LeftClick,
Mouse.MiddleClick, Mouse.RightClick, Mouse.ScrollUp, Mouse.ScrollDown,
Mouse.ScrollLeft, Mouse.ScrollRight, disabled, profile.next, profile.previous,
group.next, group.previous, dial.next_mode and dial.previous_mode.
Afsun advertises the same canonical internal action names in `afsun --help`,
the binding wizard and the TUI. For dial mode switching, use
`dial.next_mode` or `dial.previous_mode`; `dial.next` is not an alias. An
invalid wizard action is reported and the prompt remains open without saving.
Legacy action strings such as `macro:F13,Tab,F14` remain accepted for saved
configuration compatibility. New sequential macros use the typed `macros`
binding described above, with delays, text steps, and per-device/profile
scope. Named Bash actions are separate from both forms.

## Commands and scripts

The **Commands & Scripts** screen in `afsun` and the `afsun command` CLI use
the same private command store. `afsun command create NAME KIND` opens the
terminal editor selected by `$VISUAL` or `$EDITOR` (default `vi`). Supported
kinds are `shell`, `bash`, `python`, and `program`. Python is optional and is
looked up as `python3` only when that named command is run. `program` uses a
small quoted-argument parser and invokes the executable directly; it does not
interpret shell operators, substitutions, or pipelines.

For example, save a shell command that opens Firefox and bind it to a button:

```sh
afsun command set open-firefox 'firefox'
afsun start --allow-bash
afsun bind K1 bash:open-firefox
afsun status
```

This replaces the K1 binding. A profile-scoped binding can use
`afsun devices profile-bind DEVICE_ID Firefox K1 bash:open-firefox`; the
usual resolution precedence and viewed-profile destination rules still
apply. The Wizard's **Execute a command or script** action category and the
TUI binding editor select or create named commands, then use the existing
binding-scope confirmation. Binding rows show `Run: NAME` and `Command`.

`afsun command create stamp bash` opens a multiline Bash script editor. For
Python, use `afsun command create report python` and enter Python source; no
Python interpreter is required to install or run Afsun itself. A direct
executable example is `afsun command create docker-up program`, with editor
contents `/usr/bin/docker compose up -d`. This runs Docker as the current
user and uses only that user's existing Docker permissions. A shell command
such as `date -Is >> "$HOME/afsun-presses.txt"` can also be saved with
`afsun command set stamp 'date -Is >> "$HOME/afsun-presses.txt"'`.

Useful management operations:

```sh
afsun command list
afsun command show stamp
afsun command edit stamp
afsun command duplicate stamp stamp-copy
afsun command references stamp
afsun command run stamp
afsun command status
```

`rename` and `delete` refuse commands that are referenced by shared, global
device, or device-profile bindings. Remove or change the bindings first.
Editing a command changes the private command body but does not execute it or
change its binding scope.

`afsun command run stamp` (or `test`) is an explicit one-shot execution as
the current user and waits for completion. Daemon-launched commands are
asynchronous and do not block other devices or IPC. At most eight direct
children are tracked, and one command name is rate limited to one launch per
200 ms to guard against rapid wheel/control events. Launch output is not
captured or displayed; direct scripts should redirect output to a file when
needed. A process that outlives its parent can continue after daemon shutdown;
Afsun does not kill unrelated applications or their descendants. A graphical
application needs the appropriate session environment when the daemon starts.
Scripts and programs run with your account's permissions. Do not put secrets
in command-line arguments.

The owner reported a successful physical Stage 16 macro test: a macro typed
`clear` character by character and then pressed Enter. This owner observation
is separate from offline automated regression evidence.

The local store is `$XDG_CONFIG_HOME/afsun/commands/` (default
`~/.config/afsun/commands/`) even with AFSUN_CONFIG set. Files are private
mode 0600 and must be owned by the current user. Create, edit, inspect,
discovery, preview, binding capture, and simulation never execute the saved
body. `command run` is the explicit CLI test operation. For button execution,
normal startup remains disabled and the daemon must be explicitly restarted:

```sh
afsun stop
afsun start --allow-bash
afsun command status
```

The TUI offers the same restart after confirmation. The option authorizes
every saved named command for the whole daemon session, not only commands
currently bound. Afsun refuses privileged/root command execution and never
requests sudo to run a command. No hardware permissions are needed to create
or inspect definitions.

## Optional native notifications

Afsun can ask the current user's existing org.freedesktop.Notifications
service to display a short state update. Afsun does not provide a popup
renderer or notification daemon. This feature is disabled by default,
including for newly initialized and older configuration files.

Enable it explicitly with **afsun notifications enable**. Inspect the current
state with **afsun notifications status**, or queue a test with
**afsun notifications test**. The TUI's **Settings / Notifications** screen
provides matching controls for profile, group, dial mode, connection,
command failure/success, and macro completion notices, plus duration,
service status, and a test action.

Defaults after enabling: profile, group, dial mode, and command failures on;
connection, macro completion, and command-launch success off. The requested
expiration defaults to 2000 ms. The external service may apply different
appearance, replacement, or expiration behavior.

The optional version 1 configuration table is:

\`\`\`toml
[notifications]
enabled = true
profile_changes = true
group_changes = true
dial_mode_changes = true
connection_changes = false
command_failures = true
macro_events = false
command_successes = false
duration_ms = 2000
\`\`\`

The status command distinguishes user-disabled notifications from an enabled
setting with an unavailable session bus/service. On a headless TTY or SSH
session, this is normal. Input remapping remains independent. Delivery is
best-effort, queued asynchronously with a bounded queue and bounded D-Bus
calls. Afsun sends only friendly device labels and fixed state text, never
IDs, typed text, macro/script contents, command output, secrets, or private
paths.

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
sudo the existing fallback looks under the invoking user's home at
`~/afsun/config.toml`. This differs from the regular-user default under
`~/.config`. Set AFSUN_CONFIG to an existing file to use the same settings.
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
For a center-only comparison on either transport, including the Bluetooth
remote's sibling report IDs and evdev events, follow the bounded procedures in
[hardware control discovery](hardware/control-discovery.md#dial-center-evidence-and-controlled-comparison).
The owner has confirmed a Bluetooth press/release pair of identical neutral
reports. An earlier Bluetooth trace also has consecutive neutral frames after
dial reports, so a neutral-pair toggle is unsafe in standard-HID mode. The
standard-HID decoder remains unverified until overlap and interruption cases
show a reliable discriminator; USB remains a separate investigation.

### ACK05 Standard HID and Vendor Mode

Existing and newly enrolled ACK05 devices use Standard HID unless the user
explicitly selects Vendor Mode. USB and Bluetooth entries are independent and
can share one profile while keeping separate reversal settings. No mode is
changed automatically after a failure.

```sh
afsun devices inspect <device-id>
afsun devices driver-mode <device-id> vendor
afsun permissions add                 # select the USB vendor interface rule if prompted
afsun status
```

Vendor Mode exposes the verified physical K11 center button as `DIAL_PRESS`.
It can use the existing center action, device/profile binding, wizard,
Hold-to-Repeat and cycle behavior where the existing validators allow the
chosen action. Dial steps continue through the existing per-session reversal
filter; the 10 ms default and any saved per-device value are preserved.
Bluetooth Vendor Mode uses the already-connected FFE0 BlueZ service and does
not need vendor hidraw permissions. It does not pair or connect devices.
`permissions add`/`repair` follow the saved mode and require explicit
administrative confirmation for system rules. A mode change itself never
installs permissions.

To return one remote to its existing path:

```sh
afsun stop
afsun devices driver-mode <device-id> standard-hid
afsun permissions repair
afsun start
```

If the remote does not return to Standard HID, reconnect only that remote
using the operating system's ordinary USB or Bluetooth controls. Do not
assume reconnect recovers every hardware revision. Keep an independent input
device available. Some firmware combinations may omit simultaneous held
button bits; Afsun does not claim unrestricted multi-button rollover.

#### Controlled Vendor Mode validation

Use the USB and Bluetooth entries separately. Keep the HP keyboard and mouse
available for recovery and do not run the vendor diagnostic at the same time
as the daemon.

**USB:** stop Afsun, inspect the USB ID, explicitly select Vendor Mode, then
add the mode-specific permission when the interactive permission selector
lists the remote. Start Afsun, check `status` and `devices inspect`, and use
`afsun wizard` to detect K1–K11 and both dial directions. Confirm K11 press,
hold/release, and dial rotation while K11 is held. When finished, stop Afsun,
select `standard-hid`, run `permissions repair`, and reconnect only the USB
remote if standard input does not return.

**Bluetooth:** verify the remote is already connected and the saved Bluetooth
ID is selected. Explicitly select Vendor Mode, start Afsun, then use
`afsun wizard` to detect the same controls, including holding K11 while
rotating. No vendor hidraw permission should be requested for this transport.
Return to Standard HID explicitly and verify `permissions repair` restores
the saved Standard HID permission plan. Do not unpair, reset the Bluetooth
adapter, or change radio settings as part of this test.

These are validation steps, not a claim that every revision's mode recovery
has been physically verified.

### Experimental ACK05 vendor-mode diagnostics

These commands are isolated protocol experiments. They do not use Afsun's
remapping engine, generate synthetic input, or change configuration. USB mode
preview is read-only. Bluetooth service discovery reads the already-connected
BlueZ object tree only; it does not pair, connect, or subscribe.

```sh
afsun vendor-test usb
afsun vendor-test bluetooth
```

Activation is opt-in, bounded to 120 seconds, and requires typing the displayed
transport-specific confirmation phrase. Stop Afsun or disable the selected
remote first; the command refuses activation while it finds an active remote
session. USB activation opens only the descriptor-verified vendor hidraw
interface and temporarily grabs only that remote's verified keyboard event
interface. It sends one documented mode request and prints raw reports and
interpreted button/dial transitions. The Bluetooth service scan must show a
connected ACK05, the private FFE0 service, command 0001, and notifying-capable
0002/0003 characteristics before activation is offered.

```sh
afsun stop
afsun vendor-test usb --activate --seconds 60
```

At the prompt, type exactly `ACTIVATE USB VENDOR MODE`. Press and release each
of K1–K10 and the dial center, hold a few buttons, and turn the dial both ways.
The diagnostic sends no key, click, scroll, command, firmware, LED, or group
output. On exit it drops the raw interface and keyboard grab. Standard-HID
restoration after a mode change has not been guaranteed: if the remote does
not return to normal input, disconnect and reconnect its USB cable. Do not
change its firmware or permissions.

Bluetooth activation is a separate experiment. It waits for a heartbeat after
subscribing to both FFE0 notification characteristics, then sends one mode
request using the selected GATT write behavior. The default is
write-without-response (`command`) and the readiness policy is `heartbeat`; no
retry or fallback is sent. Some published implementations describe different
heartbeat ordering or GATT write properties. If evidence for the specific
revision shows that it needs a write immediately after subscriptions, the
explicit `--ready immediate` mode is available; it bypasses only the heartbeat
gate. Choose one readiness policy and one write type per confirmed command,
never as an automatic fallback. For a separately deliberate write-with-response
test, use `--write-type request` after reviewing the first capture and
recovering the normal mode:

```sh
afsun stop
afsun vendor-test bluetooth activate --seconds 60 --write-type command --ready heartbeat
# At the prompt, type exactly: ACTIVATE BLUETOOTH VENDOR MODE
```

Press and release the controls as above. If you separately test a confirmed
write-with-response variant, substitute `--write-type request`; Afsun will not
try both. If the stream ends or standard HID is not restored, use the
operating system's normal Bluetooth disconnect/reconnect flow. Afsun does not
alter pairing, trust, or radio settings, and reconnection has not been proven
to restore standard mode on every revision. Keep an independent keyboard and
mouse available. The diagnostics remain a separate bounded tool; production
mode selection is described above. The owner has confirmed both USB and
Bluetooth activation and controls physically. That evidence does not replace
testing production mode transitions on each hardware revision.

## Discover and manage devices

Run these commands as the same user as the daemon. Discovery only reads
metadata. It groups evdev and hidraw nodes by verified sysfs ancestry,
identifies the live grab target and raw reports where known, and prints
Unknown for unverified roles. The raw option preserves the previous sorted
USB remote paths for scripts.

```sh
afsun discover
afsun discover --raw
afsun devices
```

For an explicitly saved ACK05, `afsun devices driver-mode ID vendor` opts that
entry into Vendor Mode; `standard-hid` restores the compatibility path. The
TUI offers the same switch with confirmation. A changed mode releases and
reopens only that device session. No fallback is attempted. Review and apply
the corresponding permission plan with `afsun permissions add` or
`afsun permissions repair`; see [ACK05 mode selection](#ack05-standard-hid-and-vendor-mode).

The list combines connected hardware with saved entries, including
disconnected devices. It shows driver support, transport, reported controls,
access, selection and profile. A running daemon adds active or paused
details. Enabled means requested, even when the device is disconnected or
permission is unavailable. Access checks cannot predict an existing grab.

For saved devices, profile, group and dial show saved selection and whether a
group/dial selection is a device override or inherited from the profile.
Reversal values are shown only for mice and remotes, with override source.
`devices inspect ID` adds actual active Fleet values when a live session
exists; otherwise it explicitly says runtime state is unavailable. `show`
prints the saved TOML, including only per-device overrides that are present.

Managed drivers include the verified 28bd:0202 remote over USB and
[native Bluetooth](#bluetooth-live-remapping), isolated USB HID boot
keyboards and mice, and the two verified MOSART receiver functions.
For serial enrollment use a serial-based ID copied from the list. This illustrative ID encodes the
fictional serial ABC. Substitute your actual ID.

```sh
id=0003-28bd-0202-s414243
afsun devices inspect "$id"
afsun devices enable "$id"
afsun devices
```

### Explicit location enrollment

A unique usable serial takes priority and follows the device across ports.
For a missing or placeholder serial, inspect the normalized physical path
shown by `afsun devices`. A location association covers a verified model at
that connection. Moving ports or changing hubs may break the association.
An identical replacement at the same port may be indistinguishable and
receive the same mappings. Only if you accept those limitations, use the
displayed location ID in place of the illustrative usb-1 ID below.

```sh
id=0003-28bd-0202-p7573622d31
afsun devices inspect "$id"
afsun devices enable "$id" --allow-location-identity
```

Plain enable refuses location IDs. Repeat the flag when re-enabling a
disabled location. Restart and reconnect reuse saved consent. Ambiguous
matches and insufficient evidence prevent enrollment. A serial enrollment
never switches to a port when its serial disappears.

Enable requires one connected, verified match for the requested policy.
A running live daemon can begin grabbing its keyboard interface on the next
scan. Otherwise the choice applies at the next live start. A simulator never
opens hardware. These commands do not grant permissions or authorize Bash.

```sh
afsun devices disable "$id"
afsun devices forget "$id"
```

Disable retains settings. Forget removes the saved entry and leaves shared
profiles intact. Both work while disconnected. Neither changes other saved
selections. Use `afsun status` to see live state. Allow about one second
for a new or reconnected device to appear. Run `afsun reload` after editing
the file by hand. Keep the same runtime directory, account and configuration
for the service and its clients.

### Version 1 compatibility

New `afsun init` files contain a top-level `devices = []` and manage nothing.
Existing files without this field retain legacy single-USB-remote discovery.
The first successful enable switches to explicit management. Forgetting the
last device leaves the empty array. To opt in without selecting a device,
add `devices = []` before the first TOML table and reload. Never define both
an empty array and device tables. For a populated managed configuration,
append a table like this for each selected device instead.

```toml
[[devices]]
id = "0003-28bd-0202-s414243"
identity_policy = "serial"
driver = "usb-28bd-0202"
name = "Studio remote"
enabled = true
profile = "personal"
reversal_ms = 15
```

Enable initially uses the current shared profile. Edit the saved profile
name or optional reversal window in TOML and reload to customize it.
Omitting reversal_ms inherits profile dial settings for the remote or the
independent top-level wheel_reversal_ms for a managed mouse. Keyboard entries
do not have a reversal setting. Managed device selections and bindings can be
overridden without copying their full shared profile:

```sh
afsun devices profile "$id" personal
afsun devices group "$id" navigation
afsun devices dial "$id" scroll
afsun devices reversal-ms "$id" 200
afsun devices reversal-ms "$id" inherit
afsun devices bind "$id" KEY_A KEY_B
afsun devices disable-binding "$id" KEY_A
afsun devices unbind "$id" KEY_A
afsun devices repeat "$id" BTN_LEFT 300 100
afsun devices repeat "$id" BTN_LEFT disable
afsun devices repeat "$id" BTN_LEFT inherit
afsun devices cycle "$id" KEY_A list
afsun devices cycle "$id" KEY_A add KEY_B
afsun devices cycle "$id" KEY_A move 2 1
afsun devices cycle "$id" KEY_A inherit
```

For bindings, `bind` creates or replaces one device override, `disable-binding`
stores an explicit disabled action, and `unbind` removes the override so the
shared profile applies again. An unmapped keyboard key or mouse button keeps
native passthrough. Device overrides affect only the saved device and take
effect immediately for an active session; disconnected devices retain them
for the next verified session. Device-targeted `group` and `dial` values are
saved overrides; the value `inherit` clears either selection override. A
shared profile binding edit still affects devices that inherit it, while a
device binding override masks that control for the selected device.

### Hold-to-repeat

Hold-to-repeat is opt-in per physical control. A configured control performs
its action once on press, waits for the delay, then performs it at each interval
until release. Existing bindings remain press-once/hold-until-release where
they already work that way. Repeatable actions are keys, shortcuts, mouse
buttons, scrolling, and simple action sequences. Bash and profile/group/dial
switch actions cannot be repeated. Wheel directions and remote dial turns are
not held controls and cannot have a repeat policy.

For a shared profile, add a repeat policy to a group in TOML:

```toml
[[profiles.groups]]
name = "drawing"
buttons = { BTN_LEFT = "Mouse.ScrollUp" }

[profiles.groups.repeat.BTN_LEFT]
repeat_enabled = true
repeat_delay_ms = 300
repeat_interval_ms = 100
```

For one saved device, use the device-targeted commands shown above. Supplying
delay and interval enables a device override; `enable` uses 300 ms and 100 ms.
`disable` explicitly masks an inherited profile repeat policy. `inherit`
removes the device override and restores the profile setting. The delay may
be 0–60000 ms and the interval must be 1–60000 ms. No repeat policy is enabled
by default.

Key and button actions are emitted as discrete taps on each repeat. A key
repeat uses the normal Linux repeat event when that output key is already held
by another control on the same managed device. A mouse button repeat is skipped while another control
holds that same synthetic button, so repeating cannot release another control's
hold. Delayed daemon polls do not cause catch-up bursts; at most one action per
held source is emitted per poll, and the next interval starts from that poll.
Release, disconnection, profile/group changes, and daemon shutdown cancel the
schedule and use the existing synthetic-output cleanup path.

### Cyclic bindings

A cycle is an ordered list of 2–32 actions. Each accepted activation runs one
action and wraps back to the first. Existing bindings remain unchanged unless
a cycle is explicitly configured. Cycles support keyboard keys, mouse
buttons, wheel directions, remote buttons K1–K10, and remote dial directions
`+`/`-`. Dial cycles are shared by the profile group across dial modes. The
unverified dial center is not supported.

For a shared profile, edit a control cycle explicitly:

```sh
afsun cycle personal drawing K1 add Ctrl+Z
afsun cycle personal drawing K1 add Ctrl+Shift+Z
afsun cycle personal drawing K1 list
afsun cycle personal drawing K1 set 2 Ctrl+Y
afsun cycle personal drawing K1 move 2 1
afsun cycle personal drawing K1 remove 2
afsun cycle personal drawing K1 clear
```

The first `add` seeds the cycle with the current profile action when one
exists. Clearing a shared cycle reveals that stored single binding. A
device-specific cycle is an independent override:

```sh
afsun devices cycle "$id" K1 add Ctrl+Z
afsun devices cycle "$id" K1 add Ctrl+Shift+Z
afsun devices cycle "$id" K1 list
afsun devices cycle "$id" K1 replace Ctrl+Z Ctrl+Shift+Z
afsun devices cycle "$id" K1 inherit
afsun devices cycle "$id" K1 disable
afsun devices cycle-repeat "$id" K1 native
afsun devices cycle-repeat "$id" K1 none
afsun devices cycle-repeat "$id" K1 cycle 300 100
afsun devices cycle-repeat "$id" K1 inherit
```

Device `inherit` removes that cycle override and restores the profile cycle
or single binding. A device single-binding override masks an inherited
profile cycle. The wizard's cycle editor shows ordered actions and supports
adding, editing, reordering, removing, replacing, and inheriting actions. It
does not execute actions during editing.

`disable` explicitly suppresses the inherited profile cycle for only that
device. Its ordinary binding (or native passthrough when there is no binding)
then becomes effective. This differs from `inherit`, which removes the device
override and resumes profile inheritance. A cycle must contain 2–32 actions;
removing an action that would leave one is rejected by the CLI. In the wizard,
removing the final action offers whole-cycle removal or cancellation. When no
cycle is saved, the editor may seed its draft with the current ordinary
binding; it labels this as an unsaved draft, not a one-action cycle. “Review
and save cycle” validates the full list. Confirmed changes save atomically and
apply to that device; cancellation leaves both configuration and runtime
unchanged.

Cycle activation defaults to **Native Repeat**, preserving the previous
behavior. **No Repeat** performs the selected action once and ignores native
key-repeat notifications. **Cycle Repeat** performs the first action
immediately, then advances once at each deadline while a supported key or
button remains held. Defaults are a 300 ms initial delay and a 100 ms
interval. Each physical release preserves the next cycle position for the
next press; disconnect, daemon restart, profile/group changes, or an
activation-mode/cycle edit stop timers and reset cycle state.

Wheel directions and dial turns remain discrete and cannot use Cycle Repeat.
Unsafe actions such as command execution or profile/group switching are
rejected for Cycle Repeat through the shared repeat validator. Existing
configuration files inherit Native Repeat automatically. A device can use
`inherit` to follow its shared profile's cycle mode, while another device
overrides that mode independently. Shared profile settings are edited with:

```sh
afsun cycle-repeat personal drawing KEY_A cycle 300 100
afsun cycle-repeat personal drawing KEY_A native
afsun cycle-repeat personal drawing KEY_A inherit
```

In the wizard, choose **Create or edit a cycle**, then select Native Repeat,
No Repeat, Cycle Repeat, or profile inheritance. Timing is requested only for
Cycle Repeat. The cycle and selected mode are confirmed and saved together;
canceling leaves both unchanged.

Physical validation checklist: use a harmless `KEY_A` cycle such as `KEY_B`,
`KEY_C`, `KEY_D` on one enrolled keyboard. Confirm Native Repeat keeps
repeating the currently selected output, No Repeat emits one action per key
press, and Cycle Repeat emits B immediately then C/D/B at the configured
deadlines while held. Release before a deadline and verify the timer stops;
press again and verify the cycle continues at its next position. Repeat on a
second device to confirm independent state. Check that changing to a wheel or
dial control refuses Cycle Repeat, and keep an independent keyboard available
for recovery.

Cycle positions are runtime-only and independent per managed device/control.
They reset to action one on restart, reconnect, profile/group/dial selection
changes, capture cleanup, or edits to the effective cycle. Releases, native
key repeats, filtered dial reports, and duplicate conventional/high-resolution
wheel reports do not advance. Each accepted normalized wheel step advances
once. Cycles and Hold-to-Repeat are rejected together on one control. Cycle
actions use existing output ownership and action authorization.

The legacy top-level binding and definition-edit commands continue to edit
shared profile configuration. In a live managed daemon, global profile/group/
dial activation is rejected because it cannot identify one device; use the
device-targeted commands instead. Configuration version 1 remains compatible: older
managed entries omit optional `group`, `dial`, `bindings`, and `repeat`, which
means inheritance or no repeat. No migration or device enabling occurs while
loading them.

Older entries without identity_policy default to `serial`. Location entries
require `identity_policy = "location"` and a matching `-p` ID. Use the CLI
to record consent. Policy and ID mismatches fail validation. Legacy mode
continues to accept any single matching USB remote. For a **new** legacy file, use
`afsun init --legacy`. Both init commands refuse to overwrite existing files.
A managed daemon rejects a reload that removes the device array. To return
to legacy mode intentionally, stop the daemon, remove all device tables and
the devices field, then restart it.

See the [management design](architecture/0004-managed-devices.md) and
[remote driver validation](architecture/0003-remote-driver.md).

## Interactive binding wizard

The focused Stage 8 workflow is launched with:

```sh
afsun wizard
```

Keep the daemon running and use the same account/configuration as that daemon.
The wizard lists saved devices by readable name, transport, state, profile,
and control summary. Use ↑/↓ and Enter; Escape or Ctrl+C cancels. Disabled,
disconnected, paused, or ambiguous devices are informational and cannot be
captured. The wizard never enrolls or enables a device. A valid selected
device must already be enabled and active in Fleet.

Before waiting for a control, the daemon clears synthetic holds owned by that
device. It then observes only that device's normalized input before the
remapper. Press a key/button or rotate a wheel/dial direction within 45
seconds. The source control appears immediately. Releases and key repeats do
not create another candidate. For mice, X/Y movement continues unchanged;
buttons and wheel actions are suppressed while learning. High-resolution
wheel reports are preferred to avoid learning a conventional/high-resolution
pair twice. The original source identity is shown even if it currently maps
to a different output. Dial center is not learnable.

Choose a keyboard key/shortcut (for example `Ctrl+Shift+S`), mouse button,
wheel action, supported internal action, explicit disable, inherited profile
behavior, cycle editing, or cancel. For eligible keyboard keys, mouse buttons, and K1–K10
remote buttons, the wizard then offers repeat choices: keep the current
setting, inherit the profile policy, explicitly disable custom repeat, or
repeat while held. Delay defaults to 300 ms and interval to 100 ms; the wizard
prepopulates existing values and explains each timing. Delay accepts 0–60000
ms; interval accepts 1–60000 ms. Invalid numeric input can be retried.
Wheel directions, dial turns, pointer movement, unverified center controls,
commands, and state-switching actions are not repeatable. If an existing
repeat setting conflicts with a newly selected action, the wizard requires an
explicit resolution instead of dropping the policy silently.

The final review includes action, repeat state/timings, source, and
device-only scope. No event preview or action execution occurs. A single
validated device-binding update saves the action and repeat policy together;
cancellation or validation/save failure leaves the prior pair unchanged.
The update is applied to the selected active session without reopening its
hardware and preserves unrelated sessions. Capture entry clears held synthetic
outputs, and a confirmed policy change cannot start a schedule from stale
captured input. Existing CLI operations remain available; the combined form
`afsun devices bind ID CONTROL ACTION repeat keep|inherit|disable` or
`afsun devices bind ID CONTROL ACTION repeat enable DELAY_MS INTERVAL_MS`
provides the same atomic semantics.

Capture is private to the daemon session, permits only one wizard at once,
and ends on the first detected control. The daemon suppresses that selected
device's configurable controls, but preserves mouse movement. Other managed
devices continue normally. Escape/Ctrl+C cancels capture, and a 45-second
timeout, client loss, device disconnect, or daemon exit cleans up the capture
state. The terminal mode is restored on exit. Keep an independent keyboard
available; if input access needs recovery, run `afsun devices disable ID`
from that keyboard to release the selected session. After an external
SIGKILL, if the shell remains in raw mode, restore it with `stty sane`.

The Stage 7 owner report is available at
[`docs/Afsun-Stage-7-Validation-Report.md`](Afsun-Stage-7-Validation-Report.md).
Its 103 Rust and 24 Python passing tests are automated evidence; the report's
five-device results are owner-reported physical evidence. The owner separately
reports that Stage 8 wizard operation, wheel-to-click remapping, and
Hold-to-Repeat configuration worked correctly on the HP mouse. That report is
physical evidence for this device only; automated tests and other devices are
separate validation.

### Additional wizard validation

Keep one independent keyboard and mouse available, use harmless temporary
actions, and run the wizard as the daemon's regular account.

The HP mouse observations are recorded in the
[mouse layout observation](observations/mouse-button-scrolling-profile.md).
The following checks extend beyond that reported hardware validation.

1. Launch `afsun wizard`; select the HP USB keyboard by name without typing
   its device ID. Learn a key, assign a harmless replacement, confirm, and
   verify only that keyboard changes.
2. Repeat a key mapping with the MOSART keyboard. Check independent typing on
   the other keyboard.
3. Learn a button on the HP mouse and a vertical wheel direction; assign
   harmless actions and verify pointer X/Y movement and dragging remain
   usable. Test the MOSART mouse independently and preserve separate wheel
   values.
4. Learn and configure a Bluetooth remote button. Keep its device-specific
   200 ms dial reversal override. If validating the separate USB remote
   enrollment, switch the remote to USB mode and test it separately (the two
   transports cannot be active together). Confirm both entries can reference
   the same profile while Bluetooth retains 200 ms and USB retains 10 ms.
5. Cancel one proposed binding and inspect that no setting changed. Test
   explicit disable and inherited binding restoration on one device.
6. During capture, test Escape and the 45-second timeout. Disconnect a
   selected device during capture and confirm the wizard reports loss and
   other devices continue working.
7. Restart the daemon and verify confirmed mappings persist. Check that the
   configuration owner and restrictive permissions remain unchanged.
8. For the wizard repeat flow, select the HP mouse, detect `BTN_LEFT`, choose
   `Mouse.ScrollUp`, enable repeat with the displayed defaults, review, and
   confirm. Hold/release in a scrollable window; verify scrolling stops on
   release. Repeat for `BTN_RIGHT` with `Mouse.ScrollDown`. Test keep, inherit,
   explicit disable, cancellation, and invalid timing entry; verify another
   managed device and existing filters are unaffected.

The owner has already reported successful Stage 8 testing of the wizard,
wheel-to-click remapping, and Hold-to-Repeat configuration on the HP mouse.
The checklist above adds broader device coverage; it is not evidence that
those additional checks have been completed. The owner has additionally confirmed successful physical validation of Stage 9
Cyclic Bindings and Stage 9.1 Cycle Repeat; those reports are separate from
the automated test results below.

## Hardware access and live operation

Use `afsun doctor` for read-only permission and daemon diagnostics. It checks
configuration ownership and mode, private runtime and lock paths, daemon
connectivity, uinput availability, and read access to verified input
candidates. The command never opens or grabs devices, updates configuration,
changes permissions, or installs a rule.

Live operation requires read access only to the explicitly selected, verified
input interface, plus read access to a remote hidraw interface when its driver
requires one. Synthetic output requires read/write access to `/dev/uinput`.
Raw input access can expose typed keys; uinput can inject system-wide input.
Use an administrator-reviewed, dedicated `afsun-input` group and exact udev
selectors. Do not run Afsun with sudo as a workaround. Setup and removal steps,
including the uninstalled rule template, are in [Rootless permission
setup](#rootless-permission-setup).

After setup, verify with `afsun doctor`, review `afsun devices preview ID`,
then explicitly enable only the intended verified identity. Keep an independent
keyboard and mouse available during initial physical tests. `afsun stop` waits
for daemon shutdown, output release, session drop, socket cleanup and lock
release; if it reports a timeout, use `afsun status` and `afsun doctor` before
starting another daemon.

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

## Stage 3 physical validation and configuration paths

The owner confirmed location enrollment, persistent selection and existing
profiles and bindings, live managed buttons and dial, modifier release on
unplug, same-port reconnect, refusal on another port, recovery on returning
and daemon restart persistence for the HANVON UGEE Shortcut Remote. This
owner report is separate from automated tests and covers the remote only.

Regular execution showed managed mode and sudo initially showed legacy.
The sudo fallback uses the invoking account's home directly instead of its
.config directory. The owner reported this explicit existing path worked:

```sh
sudo AFSUN_CONFIG="$HOME/.config/afsun/config.toml" \
  ~/.local/bin/afsun daemon
```

This records the observed workaround. Prefer regular-user operation.

## Stage 4 USB keyboard preview and recovery

Use a spare wired USB HID boot keyboard. Keep an independent keyboard and
terminal available. Never start the live test with your only keyboard.
Run the following as the regular account. Copy the desired ID from devices.

```sh
afsun discover
afsun devices
afsun devices inspect "$id"
afsun devices preview "$id"
```

Preview simulates one press and release for each advertised key in the
starting profile and lists explicit mappings. It opens no event stream,
emits no input and runs no commands. Check the exact event node marked as
the live grab target. The regular account needs read access to that node
and read/write access to /dev/uinput. Keyboard management uses no hidraw.
An unverified receiver, ambiguous layout, unverified boot protocol, mixed
axes/buttons or unsupported key range prevents management.

Add mappings inside the desired existing group table. Preserve its other
entries. The following lines illustrate a single remap and a shortcut.

```toml
[profiles.groups.buttons]
KEY_A = "KEY_B"
KEY_F1 = "Ctrl+Shift+S"
```

Unlisted keys pass through. Use `afsun bind KEY_A KEY_B` in the daemon's
current editing profile or `afsun unbind KEY_A` to restore passthrough.
Explicit `disabled` suppresses a key. Existing K1–K10 bindings remain
remote controls. Use separate saved profile names for independent layouts.
The saved keyboard driver is `usb-keyboard`. Recheck preview after changes.
Bash still requires explicit unprivileged startup opt-in. Keyboard presses
are excluded from action history.

### Physical validation checklist (pending)

1. Stop live management, inspect the spare keyboard and verify the preview.
   Use harmless bindings and an ordinary text editor without sensitive data.
2. Enroll only the intended ID with `afsun devices enable "$id"`. For a
   location ID, accept the documented limitations before appending
   `--allow-location-identity`. First enrollment changes legacy operation
   to explicit management. Verify any intended remote is also enrolled.
3. Start `afsun daemon` in the foreground with all keys released. Confirm
   status from the independent terminal. Test ordinary typing, simultaneous
   keys, modifiers, shortcuts, lock keys, held repeats and a single remap.
   Verify the original mapped key does not appear.
4. Confirm other keyboards, mouse, tablet, pen and sibling controls remain
   usable. Check remote buttons, group and dial operation separately.
5. Unplug during a held modifier. Verify release and policy-correct reconnect.
   Check profile edits, daemon restart and shared modifiers across devices.
6. From the independent terminal run `afsun devices disable "$id"` to
   release the grab and retain settings. Confirm ordinary input returns.
   Test `afsun stop` or foreground Ctrl-C separately. Stopping alone keeps
   enrollment for next startup. If necessary terminate the daemon with
   SIGTERM from the independent session. Verify normal typing before reuse.

Physical LED feedback is not forwarded. Desktop layout, repeat and lock
behavior remain unverified. Stop the test if any input is lost or duplicated.

## Stage 4 owner report and suspended daemon recovery

The owner tested the Chicony HP Business Slim Keyboard (USB 03f0:334a,
usb-keyboard, location policy). Normal typing, repeat, simultaneous keys,
modifiers, KEY_A to KEY_B and restoration, Caps Lock and Num Lock, disconnect
with a held modifier, reconnect and disable/re-enable passed. The MOSART
Semi. 2.4G Keyboard Mouse remained independent. This physical report is
separate from automated tests.

Ctrl+C requests foreground shutdown. Ctrl+Z suspends the process and can
leave grabs and a listening socket in place. The owner observed Resource
temporarily unavailable (os error 11) while a daemon was suspended.
From an independent terminal path, use jobs -l in the original shell,
then fg %N for the verified job and Ctrl+C. From another shell, identify
the exact PID with ps, verify the stopped state T and owner, then use
`kill -CONT PID` followed by `kill -TERM PID` if needed. Confirm exit
before restarting. Never remove a live socket to work around a timeout.

## Stage 5 managed USB mouse

Use an independent keyboard for recovery. Stop any legacy wheel proxy for
this mouse. Inspect a spare wired mouse and confirm the exact event node.

```sh
afsun discover
afsun devices
afsun devices inspect "$id"
afsun devices preview "$id"
```

Set `id` to the listed mouse ID before inspection. Preview reads metadata
and the starting profile without grabbing or emitting input. It lists
native and remapped controls, the effective wheel window, and required
event read and uinput read/write access. Newly discovered mice are disabled.
Only isolated USB HID boot mice with representable capabilities qualify.
Unverified receivers and mixed interfaces are rejected. A full
keyboard on the same device identity retains driver priority.

Add just the wanted entries to an existing profile group's buttons table.
Keep other bindings. This example replaces three buttons and maps the
vertical wheel to zoom shortcuts.

```toml
[profiles.groups.buttons]
BTN_SIDE = "Ctrl+Z"
BTN_EXTRA = "Ctrl+Shift+Z"
BTN_MIDDLE = "Space"
WHEEL_UP = "Ctrl+KPPlus"
WHEEL_DOWN = "Ctrl+KPMinus"
```

Other names include BTN_LEFT, BTN_RIGHT, BTN_FORWARD, BTN_BACK, BTN_TASK,
WHEEL_LEFT and WHEEL_RIGHT. Use a button name as an action to send another
mouse button. Use `disabled` to suppress a control. Remove a mapping or
run `afsun unbind BTN_SIDE` to restore native behavior. Held button actions
release on physical release. Wheel actions tap per step. Scripts require
explicit unprivileged Bash authorization. A wheel can trigger many actions.

The saved driver is `usb-mouse`. Set `reversal_ms = 15` inside that mouse's
existing device table to override the global wheel_reversal_ms (default 10).
Use 0 for no reversal filtering. Both native and remapped wheel directions
are filtered independently by axis and resolution. A reversal exactly at
the configured window passes. Fine wheel mappings accumulate 120 units
per step and suppress conventional duplicates. No pointer acceleration,
smoothing or sensitivity control is applied. Desktop acceleration may differ.
See [0006](architecture/0006-usb-mouse.md) for the frame and wheel contract.

The standalone `afsun wheel hp` and `afsun wheel mosart` commands remain
available with their existing vertical filter and optional one-run window.
Only one process can grab a given interface. Disable managed operation
before using a legacy proxy. MOSART legacy operation does not establish
generic wireless support.

### Physical validation checklist (pending)

1. Verify preview, the selected interface and independent keyboard access.
   Avoid sensitive apps, destructive bindings and command actions.
2. Enroll the intended ID with `afsun devices enable "$id"`. Append
   `--allow-location-identity` only if you accept port-based replacement.
   A running live daemon can grab it immediately. Otherwise start
   `afsun daemon` in the foreground with buttons released and mouse still.
3. Check small and fast X/Y motion, diagonals, click-and-drag, simultaneous
   buttons, middle click and side buttons. Compare pointer feel with native.
4. Test conventional and fine vertical and horizontal scrolling as available.
   Check direction changes at 0 and 10 ms and one mapped action per step.
5. Verify button remaps suppress the original. Check independent keyboard,
   remote, pen, tablet, other mouse and sibling controls. Confirm the
   alternative wheel proxy cannot grab the same event node.
6. Disconnect during a drag and while holding a mapped modifier. Verify
   release, reconnect, saved profile and independent operation. Check
   `afsun devices disable "$id"`, re-enable and foreground Ctrl+C.
7. For immediate recovery use the independent keyboard to disable the
   mouse or run `afsun stop`. Ctrl+Z suspends the daemon and can retain
   grabs. Follow the suspended daemon recovery instructions above.

## Stage 5 owner evidence and configuration ownership

The owner validated the location-enrolled PixArt HP USB Optical Mouse
(03f0:094a, usb-mouse) for responsive movement, left, right and middle
buttons, dragging, vertical scrolling, rapid reversals, button and wheel
remaps and restoration, an independent mouse, unplug/reconnect, disabling,
re-enabling and daemon shutdown cleanup. Horizontal and high-resolution
scrolling still need physical validation. This is separate from replay tests.

In addition to the sudo path difference above, an elevated daemon saved
the user's config as root mode 0600. The old writer inherited ownership
from the daemon-created temporary file. The owner confirmed this recovery
after checking the affected file and stopping the elevated writer:

```sh
sudo chown "$(id -u):$(id -g)" "$HOME/.config/afsun/config.toml"
```

This changes ownership. Do not apply it to unrelated files or broaden
permissions. Prefer saving as the regular account. An explicit configuration
path fixes path selection only.

### Verify configuration ownership preservation

Stage 6B preserves the existing file UID and GID during replacement. The
writer keeps at most owner read/write access. It refuses symlinked paths,
multiply linked targets and mismatched owners. Sudo replacement requires
an existing configuration in a directory owned by the invoking user with
no group or other write access. Initialize configurations without sudo.
The fix does not repair previously affected files automatically. Stop
any old daemon and check `stat -c '%F %u:%g %a %n' "$HOME/.config/afsun/config.toml"`
before using the one-file recovery above. Only restore a confirmed regular
file that belongs to you. Do not follow a symlink.

This optional test uses an elevated **simulated** daemon with a disposable
configuration and a separate private runtime. Use a trusted build from
the repository root. No hardware session is opened. Stop on any error.

```sh
bin="$PWD/target/release/afsun"
work=$(mktemp -d) || exit 1
cfg="$work/config.toml"
AFSUN_CONFIG="$cfg" "$bin" init
stat -c '%u:%g %a %i' "$cfg"
runtime=$(sudo mktemp -d) || exit 1
sudo XDG_RUNTIME_DIR="$runtime" AFSUN_CONFIG="$cfg" "$bin" start --simulate
sudo XDG_RUNTIME_DIR="$runtime" "$bin" save
sudo XDG_RUNTIME_DIR="$runtime" "$bin" stop
stat -c '%u:%g %a %i' "$cfg"
AFSUN_CONFIG="$cfg" "$bin" validate
```

Expect the same user and group, mode 600, a changed inode and successful
regular-user validation. The two test directories are under the temporary
directory. No production config is involved.

## Stage 6 wireless validation

These checks require owner interaction. Automated tests use fixtures.
From the repository root, run `export PATH="$PWD/target/release:$PATH"`. Keep the
wired HP keyboard and mouse available throughout. Use one configuration
and account for management. Stop older daemons before trying the new binary.

### MOSART USB receiver checklist

The owner reports completing concurrent physical validation of this
receiver's keyboard and mouse functions, including independent management,
disconnect/reconnect and output cleanup. The repeatable steps below are not
evidence that every wireless receiver behaves the same way.

1. Run `afsun discover` and `afsun devices`. Look for MOSART 062a:4101
   and two supported functions. Copy their complete IDs into shell variables
   `kbd` and `mouse`. Each selection covers everyone using that receiver
   stream. The receiver does not expose a separate paired-unit ID. An
   identical receiver at the same authorized port can also match.
2. Run the following read-only checks. Confirm the keyboard and pointer have
   different grab targets and that the remaining siblings are unmanaged.
   Live use requires read access on the selected event node and read/write
   access on /dev/uinput. Leave the legacy wheel proxy stopped for live use.

   ```sh
   afsun devices inspect "$kbd"
   afsun devices preview "$kbd"
   afsun devices inspect "$mouse"
   afsun devices preview "$mouse"
   ```

3. Use the commands below **one at a time**. Use the daemon account in
   a second terminal, or stop the daemon and edit as the regular user
   before restarting it. These save selections and can start grabs.
   The observed receiver has no serial. Only use the location flag if you
   accept port-based matching. Test typing, modifiers and repeat after the
   first command. Check that the mouse still works independently.

   ```sh
   afsun devices enable "$kbd" --allow-location-identity
   afsun devices enable "$mouse" --allow-location-identity
   ```

4. Test movement, dragging, buttons, both wheel axes where available,
   rapid reversals, keyboard repeat and consumer keys. Verify independent
   mappings with harmless bindings in separate existing profiles. Each
   saved entry has its own `profile`. The mouse entry can set
   `reversal_ms = 15` or inherit the global default of 10 ms. Recheck
   passthrough after removing test bindings.
5. Disable just the keyboard with `afsun devices disable "$kbd"`. Check
   that the mouse stays managed. Re-enable, then repeat for the mouse.
   With both selected, unplug the receiver while holding a modifier and
   dragging in a disposable window. Verify cleanup and recovery on the same
   port, no activation at another port and persistence after daemon restart.
   Verify the wired controls still work. With the managed mouse active,
   `afsun wheel mosart` should report a busy grab. Stop any proxy before
   continuing. Use Ctrl+C in the daemon terminal for recovery. Ctrl+Z
   can retain grabs. Disable unwanted entries or use `devices forget ID`
   to remove just that saved entry.

### Bluetooth live remapping

Use the verified Shortcut Remote in native Bluetooth mode. The owner reports
successful live remapping alongside the wired keyboard and mouse. First stop
any diagnostic. With no daemon running, preview and select as the regular
account. Copy the full Bluetooth ID from the current list.

```sh
afsun devices
bt='REPLACE_WITH_THE_LISTED_0005-28bd-0202-b_ID'
afsun devices inspect "$bt"
afsun devices preview "$bt"
afsun devices enable "$bt"
```

Plain enable records `identity_policy = "bluetooth"` and
`driver = "bluetooth-28bd-0202"`. The address must match on reconnect.
A changed address requires a new explicit selection. Never use a location
flag or a hidraw number. USB selection remains independent. To share
mappings, use the same existing `profile` in both saved entries.
No settings are copied between them. The 10 ms dial default, configured
window and confirmations apply on either transport. Batched reports can
arrive close together even when physical actions were farther apart.

The owner's preferred settings are USB remote 10 ms, Bluetooth remote 200 ms,
and mouse wheels 10 ms. These are per-device preferences, not defaults. When
both transports share a profile, configure only the Bluetooth override with
`afsun devices reversal-ms "$bt" 200`; the USB enrollment continues to inherit
its 10 ms profile setting. The owner also reports live dial-mode changes,
independent reversal settings, daemon restart persistence and active
inspection. One disconnect while a Ctrl-mapped remote button was held released
synthetic Ctrl and left other keyboards working; reconnect did not complete
normally until the host controller was toggled. The cause is unresolved.
Afsun does not reset Bluetooth adapters or modify pairing.

1. Check all enabled entries before starting the daemon. Live operation
   grabs the listed keyboard and requires read access on it and the shared
   raw node plus read/write access to /dev/uinput. Prefer `afsun daemon`
   with existing access. If using the owner's temporary elevated setup,
   use the explicit path below from the repository root. Keep the wired HP
   controls available and use harmless bindings.

   ```sh
   sudo AFSUN_CONFIG="$HOME/.config/afsun/config.toml" "$PWD/target/release/afsun" daemon
   ```

2. Check `devices inspect ID` with the daemon account. Verify K1–K10 press,
   hold and release, overlapping controls, single replacement actions,
   suppression of factory keyboard shortcuts, groups, profiles, dial modes,
   both directions and rapid reversals. Verify normal independent keyboard,
   mouse and stylus behavior. A simultaneous diagnostic must refuse access.
3. Disconnect the remote while holding a mapped modifier. Verify release
   and continued wired input. Reconnect normally. Check the same saved ID,
   fresh state and a single action per press. Repeat after daemon restart.
4. Use Ctrl+C to stop the daemon. With it stopped, test
   `afsun devices disable "$bt"`, restart and confirm the remote remains
   unmanaged. Stop before re-enabling as the regular account. Use
   `afsun devices forget "$bt"` only to remove this saved entry. Verify
   USB still requires its own selection. No pairing changes are needed.

### Bluetooth Shortcut Remote checklist

Keep the remote on native Bluetooth with its USB cable disconnected.
Keep the wired HP keyboard and mouse available. Run
`target/release/afsun devices` and `target/release/afsun devices preview ID`
with the listed Bluetooth ID. Confirm the verified descriptor and shared
HID node. Keep the ID private as it may encode the Bluetooth address.

`afsun bluetooth-test` remains passive for 30 seconds. Factory shortcuts
can interrupt the desktop in this mode. Both modes accept `--seconds N`
from 1 through 120. Explicit `--grab` temporarily suppresses only the
verified remote keyboard. The command prints the selected event node
before acquisition. Leave the remote idle until START. Use a disposable
workspace since mouse, stylus and applications reading raw HID can still
react. No input is emitted and no bindings or commands are run.

Run from the repository root with a trusted build. The observed hidraw
node required elevated read access. Omit sudo if both nodes are readable.
The regular shell creates a private log outside the repository. Use
`tee -i` to see reports live and keep the log open while Afsun finishes
after Ctrl+C. Run these commands from the repository root in Bash.

```sh
log=$(mktemp "$HOME/afsun-bt.XXXXXX") || exit 1
sudo "$PWD/target/release/afsun" bluetooth-test --grab --seconds 60 | tee -i "$log"
printf 'Trace saved in %s\n' "$log"
```

Starting at START, follow this sequence. Keep all other remote controls
released between steps.

| Seconds | Physical action |
|---|---|
| 0–5 | Idle |
| 5–25 | K1 through K10 in order, press and release one every two seconds |
| 25–30 | Hold K1 for three seconds, release |
| 30–35 | Hold K1, press and release K2, release K1 |
| 35–42 | Three slow clockwise steps |
| 42–49 | Three slow counterclockwise steps |
| 49–55 | Several rapid alternating steps, starting clockwise |
| 55–60 | Idle until END |

Each report is flushed immediately with its read timestamp, report ID,
raw bytes and tentative interpretation. START and END go to the terminal
separately. A slow destination may delay display and completion of the log.
The grab ends independently of the writer. If the queue fills, capture
stops early and reports an error after draining the captured lines.
Check for errors before relying on a trace. Ctrl+C from the wired keyboard
ends the test early. Avoid Ctrl+Z, which suspends the process with its grab.
If suspended, resume with `fg` in the same shell and press Ctrl+C.
Use `cat "$log"` to review report IDs, raw bytes, elapsed read times and
tentative USB transitions. Record deviations from the sequence or remaining
desktop effects. Share only the trace and notes. Re-enable managed operation only after the diagnostic exits.

#### Separate disconnect check

```sh
disconnect_log=$(mktemp "$HOME/afsun-bt-disconnect.XXXXXX") || exit 1
sudo "$PWD/target/release/afsun" bluetooth-test --grab --seconds 20 | tee -i "$disconnect_log"
printf 'Disconnect trace saved in %s\n' "$disconnect_log"
```

After START, press and release K1 once, then power off the remote.
Note the exit message and whether it exits before the timeout. Check that
the HP keyboard and mouse work. Restore the normal Bluetooth connection
with existing pairing. Compare the ID and descriptor message locally and
report whether they stayed the same. No configuration edits are needed.

## Stage 7 per-device configuration validation

These are physical checks for the HP keyboard, HP mouse, MOSART receiver
keyboard and mouse functions, and USB/Bluetooth remote enrollments. Use the
IDs shown by `afsun devices`; never substitute event or hidraw numbers. Keep
the wired HP keyboard and mouse available as recovery inputs. Use noncritical
test actions and record current overrides before changing them.

1. Assign the HP and MOSART keyboard entries to the same profile. Bind
   `KEY_A` to `KEY_B` on the HP entry only. Confirm the HP produces B while
   the MOSART keyboard still types A. Then run `devices unbind` on the HP
   entry and confirm A passes through again.
2. Bind one additional button on the HP mouse, then confirm the other mouse
   buttons and the MOSART mouse are unchanged. Set a wheel override on one
   mouse and verify the other mouse keeps its own inherited or saved value.
   Clear the first override with `reversal-ms ID inherit` and confirm it
   returns to the profile's wheel value.
3. Keep the USB and Bluetooth remote entries on the same profile. Set USB to
   inherit the profile's 10 ms dial value and set only Bluetooth to 200 ms.
   Verify `devices inspect` reports each active value and source, then change
   Bluetooth dial mode with `devices dial ID scroll` and confirm output
   changes immediately without restarting the daemon.
4. Restart the daemon and reconnect each device in turn. Confirm saved
   selections and overrides return only for matching verified identities.
   Disconnect a device while a mapped modifier/button is held and verify
   cleanup and continued operation of the other four devices.
5. To check file ownership, use the existing temporary configuration
   procedure in [the ownership check](#verify-configuration-ownership-preservation). It
   verifies owner/group and mode on an isolated file; do not broaden
   permissions on the production configuration.

Example target commands (replace variables with listed IDs):

```sh
afsun devices bind "$hp_keyboard" KEY_A KEY_B
afsun devices unbind "$hp_keyboard" KEY_A
afsun devices bind "$hp_mouse" BTN_SIDE 'Ctrl+Z'
afsun devices reversal-ms "$hp_mouse" 10
afsun devices reversal-ms "$usb_remote" inherit
afsun devices reversal-ms "$bluetooth_remote" 200
afsun devices inspect "$bluetooth_remote"
afsun devices dial "$bluetooth_remote" scroll
```


## Rootless permission setup

Afsun builds and runs as an ordinary user. Physical live management needs read
access to the selected evdev interface, read access to a verified remote
hidraw interface when its driver uses one, and read/write access to
`/dev/uinput`. `afsun doctor` reports these requirements without opening a
device or changing permissions. It also checks configuration ownership and
privacy, runtime directory and daemon connectivity. The command does not fix
problems automatically.

Raw input access can expose typed keys; hidraw exposes device reports; uinput
access can inject system-wide input. Only trusted users should join the
dedicated `afsun-input` group. Do not use world-writable nodes, setuid, broad
`input` group membership, or rules granting all `event*`/`hidraw*` devices.
`packaging/udev/70-afsun-input.rules.example` grants only uinput access and
explains how to add exact selectors. It is a template, not an installed rule.

### Explicit administrator setup

Review the example and inspect each exact interface before authorizing it. For
each intended node, use `udevadm info --attribute-walk --name=/dev/input/eventN`
(or the verified hidraw node) to construct a narrow rule using model, interface
role, and serial or physical location where available. Do not persist the node
number. The MOSART receiver needs separate keyboard and mouse rules; do not
grant its unmanaged consumer/system-control siblings. Add a hidraw rule only
for a verified remote interface. Then, as an explicit administrator operation,
create the group, add the current user, install the reviewed rules, and reload
udev:

```sh
sudo groupadd --system afsun-input
sudo usermod -aG afsun-input "$USER"
# After editing a private copy of the example with exact reviewed selectors:
sudo install -o root -g root -m 0644 ./70-afsun-input.rules \
  /etc/udev/rules.d/70-afsun-input.rules
sudo udevadm control --reload-rules
```

Unplug and reconnect only the selected devices so the new rules are applied,
then log out and back in to refresh group membership. The `uinput` kernel
interface must be enabled; on a modular kernel, load it explicitly with
`sudo modprobe uinput`. No service manager is required. These commands are
examples only; Afsun does not run them.

Verify as the regular user:

```sh
id
afsun doctor
```

Run `afsun doctor` (lowercase); it should show
read access only for intended interfaces and read/write access to `/dev/uinput`.
Then use `afsun devices preview ID` before explicitly enabling a device. The
current-hardware rule draft and its Ubuntu installation, verification and
rollback commands are in [the Stage 10 udev proposal](hardware/stage10-rootless-udev-proposal.md).
Never run a live daemon with sudo to work around missing rules; that can create
a separate root configuration/runtime or root-owned configuration writes.

To remove the setup, stop Afsun, remove only
`/etc/udev/rules.d/70-afsun-input.rules`, reload udev rules, disconnect and
reconnect the affected devices, and remove the user from `afsun-input` with
`sudo gpasswd -d "$USER" afsun-input`. Log out and back in. Remove the group
only if no other administrator-managed rule or user relies on it. Do not
recursively change permissions on `/dev`, the repository, or the home
directory.

### Stage 9 physical validation record

The owner reports that Stage 9 Cyclic Bindings and Stage 9.1 Cycle Repeat were
physically validated: Cycle Repeat worked correctly, devices remained
independent, and settings persisted after rebuilding and reinstalling Afsun.
This owner-reported physical evidence is distinct from automated regression
tests; no device-specific timing or additional hardware claims are inferred.
See [the rootless architecture record](architecture/0012-rootless-permissions.md).

## Stage 10 rootless validation record

The owner reports that rootless access was physically confirmed: the
`afsun-input` group is active, `/dev/uinput` is readable/writable, five
intended evdev interfaces are readable, configuration permissions and
ownership are correct, and the corrected USB remote hidraw permission works.
The USB remote uses a 10 ms dial reversal setting and the Bluetooth remote a
200 ms device override while sharing a profile. These are owner-reported
physical results and separate from automated evidence; 200 ms is not a global
default. One Bluetooth disconnect released its synthetic Ctrl key, but that
remote needed the host Bluetooth controller toggled to reconnect. Its cause
remains unresolved.

## Stage 11 physical validation record

The owner reports successful interactive first-time setup, automatic
permission-rule generation for the tested USB and Bluetooth devices, rootless
daemon operation, and preservation of existing device settings. This is
owner-reported physical evidence, separate from automated tests. The owner's
USB and Bluetooth Shortcut Remote entries remain distinct and retain their
independent 10 ms and 200 ms reversal settings while sharing a profile. The
200 ms setting is device-specific, not a default.

The owner later confirmed selective removal and repeated remove/add/remove
operations. Effective HP mouse access was revoked after physical reconnection.
The managed rule file preserves unrelated sections and does not claim that
file removal alone revokes access. The owner also confirmed rootless operation
for the USB keyboard and mouse, MOSART receiver functions, and Bluetooth
remote; existing settings and independent configurations remained intact. The
MOSART keyboard recovered automatically from the protective “release all keys
before input grab” state. All five connected device functions were reported
active. USB remote permission re-enrollment in the current managed rule set
remains unverified. These are owner-reported physical results, separate from
automated tests.

## Guided first-time setup and permission management

Start as the regular user:

```sh
afsun setup
afsun doctor
afsun devices
afsun devices preview DEVICE_ID
afsun devices enable DEVICE_ID
afsun start
afsun wizard
```

`setup` scans fresh inventory and lists recognizable, supported device
functions with transport, control, current access, and enrollment summaries.
Select only functions Afsun should be allowed to read. Already enrolled
devices retain their existing enabled/disabled state and do not prompt for
enrollment again. If selected rules and access are already correct, setup
skips unnecessary privileged changes. Before asking for confirmation, it previews the
exact Afsun-specific rule file and explains that keyboard reports may expose
typed input and `/dev/uinput` can synthesize input. Confirmation requests only
the dedicated `afsun-input` group, narrowly matched evdev/hidraw rules for
selected verified functions, and a uinput rule. Permission confirmation does
not enroll a device. Setup then offers one bulk opt-in for newly selected
devices; each new location-based identity also requires its explicit warning.
Declining keeps those functions unmanaged. If the group or
membership is new, log out and back in before starting the daemon. If a node
is still inaccessible after targeted refresh, reconnect only the selected
device and run `afsun doctor` again.

```sh
afsun permissions status
afsun permissions add
afsun permissions repair
afsun permissions remove DEVICE_ID
afsun permissions remove --all
```

`add` rescans and merges new device rules into the Afsun-marked file without
changing existing sections, including disconnected USB and Bluetooth entries.
`repair` validates and reloads that file, then refreshes only currently
verified sysfs paths without rewriting disconnected sections. `remove` with
no ID opens a list from saved rule sections; IDs may also be passed directly,
including for disconnected devices. It preserves unselected device sections
and the shared uinput rule. `remove --all` is the distinct explicit operation
that removes the complete managed rule file. Neither operation removes the
group, group membership, configuration, or separately installed administrator
rules.

Before removing permission sections, Afsun requires the daemon to be stopped
so active sessions release their device handles. After udev reload and a
targeted refresh, it checks whether this login can still read selected current
nodes and use `/dev/uinput`. If access remains, the command says so; removing
a file alone is not reported as revocation. Another administrator rule, the
preserved Stage 10 `70` file, group membership, ACLs, or permissions already
applied to current nodes can keep access available. A disconnected or
no-longer-verified device is marked unverified until it can be checked again.
Do not chmod device nodes to force a result; inspect the remaining permission
source and reconnect only affected hardware when appropriate.

The manager refuses ambiguous identities, unknown interfaces, unsafe rule
text, symlink or unmarked managed targets, and systems without usable udev.
It uses stable model plus verified serial/identity evidence or an explicitly
accepted physical-location identity. It never persists `eventN`/`hidrawN` as
identity and never runs `udevadm test`; that diagnostic changed real node
permissions on the owner's host. It does not broaden permissions when a
transport cannot be verified. The `event*`/`hidraw*` kernel-name patterns in
rules select node classes only; each grant is also constrained by verified
model, role, and stable identity evidence. They are not broad node grants.
Minimal systems without udev can keep devices unmanaged and use the advanced
manual procedure above.
See [first-run and installation architecture](architecture/0013-first-run-installation.md)
for the rule and privilege boundaries.

## Unified terminal management interface

**Owner-reported TUI check:** the owner confirms the interface showed device
identification, active state, and existing device-specific bindings. This
confirms those observed screens only; the Stage 12.2 browser and editor still
need physical validation.

Run `afsun tui` as the regular user, or run `afsun` with no arguments in an
interactive terminal. No-argument execution opens the same dashboard only
when both stdin and stdout are terminals; in a non-interactive context it
prints the existing CLI help. Explicit `--help` and all CLI commands retain
their behavior. The dashboard provides Devices, Profiles & Groups, Bindings,
Permissions, Service Management, Diagnostics and Settings. Up/Down or Tab moves, Enter selects, Escape goes
back, and Ctrl+C exits. `q` also backs out. The menu clips content for small
terminals and uses a plain selection marker when color is unavailable. The
terminal mode is restored when a screen returns or errors.

The dashboard reads service/session state from the daemon and saved settings
from the normal configuration. It remains usable when the daemon is stopped;
operations that need live sessions explain the connection error. The device
list uses recognizable names and hides long identities until inspection.
Selecting a device opens a dashboard with its connection and runtime state,
profile, group, effective filter, override count, and context-appropriate
actions. The menu shows one of Enable or Disable. Profile and group definitions
are shared; device selections and bindings remain scoped to the selected
device. A disconnected device can still have saved bindings edited, while
physical capture is offered only for an active session.

Manage bindings opens a structured table of configured effective controls,
actions, activation type, and source. Profile-derived entries are labeled
Profile; device-specific entries are labeled Device override. Search matches
control, action, or source. “Show supported unconfigured controls” is optional
and draws only from that device's verified interface; the default list does
not enumerate native passthrough keys. Selecting a row lets users edit its
action without capture, change Hold-to-Repeat timing, edit cycle actions and
ordering, choose Native Repeat/No Repeat/Cycle Repeat, restore inherited
behavior, or explicitly disable the control. “Detect and remap a control” and
“Detect and add a binding” delegate capture to the existing daemon-owned
wizard; no second hardware session is opened. Changes are previewed and
confirmed before the existing validated device operation persists and applies
them. Cancelling leaves the saved binding unchanged.

Hardware information is organized into identity, transport, driver, required
and sibling interfaces, permission status, manageable controls, effective
configuration, and runtime state. Raw CLI diagnostics are available only in
the advanced detail view. Advertised Linux capability totals are not presented
as counts of physically manageable controls.

Permission screens delegate to `setup`, `permissions status/add/repair`,
selective `remove`, and explicit `remove --all`. They retain the existing
preview and confirmation flow. The TUI itself refuses root; only an approved
permission operation may request administrator access. The service screen uses
the foreground/detached daemon controls and does not require systemd. The
original CLI remains available for scripts.

A concise Stage 12.2 physical validation procedure is: keep an independent
recovery keyboard and mouse available; open `afsun` or `afsun tui`; inspect
the device dashboard and verify one action (Enable or Disable) is shown as
appropriate; browse bindings for each HP keyboard, HP mouse, MOSART function,
and Bluetooth remote; search for one control and inspect its source; edit a
harmless existing action without capture, then cancel another proposed edit
and verify it did not persist; test repeat timing and a cycle edit on a safe
control; use the capture wizard only on the chosen active device; confirm
unrelated devices still work; inspect structured hardware details and open
raw output only if needed; exit and verify terminal recovery. This is a
procedure, not evidence that these new Stage 12.2 screens have been physically
validated.

See [architecture decision 0014](architecture/0014-unified-tui.md) for the UI
boundary and test limits.

### Install, upgrade, and uninstall

User-local source install and removal:

```sh
make install
make uninstall
```

The tar archive can be unpacked and installed into the user prefix without
root:

```sh
tar -xzf afsun-*-linux.tar.gz
cd afsun-*-linux
install -Dm755 afsun "$HOME/.local/bin/afsun"
install -Dm644 config.toml "$HOME/.local/share/afsun/config.toml"
install -Dm644 usage.md "$HOME/.local/share/doc/afsun/usage.md"
```

Upgrade by replacing the executable and shipped documentation/example. Never
copy the example over `~/.config/afsun/config.toml`. Remove an archive install:

```sh
rm -f "$HOME/.local/bin/afsun"
rm -f "$HOME/.local/share/afsun/config.toml" \
  "$HOME/.local/share/doc/afsun/usage.md" \
  "$HOME/.local/share/doc/afsun/architecture/0012-rootless-permissions.md" \
  "$HOME/.local/share/doc/afsun/architecture/0013-first-run-installation.md"
rmdir "$HOME/.local/share/doc/afsun/architecture" \
  "$HOME/.local/share/doc/afsun" "$HOME/.local/share/afsun" 2>/dev/null || true
```

For Ubuntu/Debian, build locally with `make deb`, then install or upgrade with
`sudo apt install ./target/afsun_VERSION_ARCH.deb`. Remove it with
`sudo apt remove afsun`; the user's configuration and permission rules remain.
The package installs only the executable and documentation. It does not add
group members, install udev rules, enable a service, or run Afsun as root.
There is no mandatory systemd integration.

### First-time physical validation checklist

Use a spare or recovery keyboard and mouse throughout. Do not select all
devices unless each listed interface is intended for Afsun.

1. Run `afsun setup` as the regular user and inspect the detected name,
   transport, supported controls, serial/Bluetooth/physical-location evidence,
   current input access and uinput access.
2. Cancel once. Confirm that no rule file, group membership, config, or
   enrollment changed.
3. Run setup again, select one intended function, and review the exact
   rule-file preview. For location-based rules, confirm the same-port
   replacement limitation. Decline if a sibling interface appears.
4. Confirm permission setup only if the presented group and Afsun-specific
   rule are acceptable. If setup offers managed enrollment, treat that as a
   second decision; accept location enrollment only after its separate
   warning. Otherwise enroll later with `afsun devices enable ID`.
5. If membership was added, log out and back in. Run `afsun doctor` and
   `afsun permissions status`; check only the intended interface is readable,
   the managed file is marked and safe, and `/dev/uinput` is available.
6. Use `afsun devices preview ID`, then explicitly enable one device. Start
   Afsun and use the wizard with a harmless key/button action. Confirm
   passthrough for unmapped controls and normal operation of unrelated
   keyboard, mouse, receiver siblings, and Bluetooth stylus/mouse interfaces.
7. Test USB remote hidraw access independently. Test MOSART keyboard and mouse
   functions separately before enabling both. Confirm the remote's USB and
   Bluetooth enrollments and their separate 10 ms/200 ms overrides remain
   unchanged. Those filter values are the owner's preferences, not defaults.
8. Use `permissions add` for a newly connected supported device. Verify fresh
   rule preview, then preview and explicitly enroll the device separately.
9. Test selective removal on a disposable device: verify only its section is
   removed, disconnected saved sections remain available for selection, and
   the daemon must be stopped first. Test `permissions remove --all`
   separately. After either operation inspect the reported effective access;
   the preserved manual 70 rule may continue granting it. Do not use
   `udevadm test` on a live host; the owner's host applied its permission
   changes to real nodes.
10. Upgrade the archive or `.deb` and confirm configuration and permission
    files remain untouched. Uninstall the package and verify it removes only
    the executable and package documentation, not user data or permissions.

## External Access

This experimental feature is available in alpha.3. It defaults
to disabled. Only use it with a client you trust to operate the entire
desktop. Virtual keyboard input reaches whichever application has focus
and can type shell commands. Denying command execution in the API cannot
prevent that. There is no application targeting.

Use a normal user account and a managed configuration. Choose a verified
device from `afsun discover`. Replace ID throughout with its exact
identity. Treat IDs as private. External enrollment saves new devices
with remapping off. Existing remapping stays as configured. First enrollment
in a legacy file switches to managed mode and ends legacy automatic
selection. Keep a separate copy of the old configuration for alpha.2.

```sh
afsun discover
afsun external enable ID
afsun external status ID
afsun start
python3 examples/external_keyboard.py ID
```

Skip start if the live daemon is already running. A location-only USB
device requires `afsun external enable ID --allow-location-identity`.
That choice accepts the risk that a same-model replacement on that port
can be indistinguishable. A USB receiver represents the receiver itself.
Bluetooth requires the verified remote topology and a connected matching
BlueZ device. Missing or ambiguous evidence prevents approval.

In a second terminal inspect the request. Compare the code to the one
printed by the intended client **before** approving. Use the actual code
for CODE. A pending request expires after 60 seconds.

```sh
afsun external status ID
afsun external approve ID CODE
```

Immediately focus an empty text editor. The example waits eight seconds,
then sends A, B and Shift+C, releases all keys and closes. On a US layout
with Caps Lock off, expect `abC`. No Enter is sent. The optional
`--wait-for-revocation` variant waits after releasing the keys. Disconnect
the device to see the terminal error `authorization_revoked`.
The example uses only the Python standard library. Python is optional.
Archive users can find the example at `docs/examples/external_keyboard.py`
and installed users under `share/doc/afsun/examples/`.

```sh
afsun external status
afsun status --verbose
afsun status --json
afsun doctor
afsun external revoke ID
afsun external disable ID
```

Revoke ends the pending or active request. Disable also removes saved
permission. Neither changes ordinary remapping. Conversely, disabling
ordinary remapping leaves external permission in place. Forgetting the
device removes both. A configuration file edit takes effect on successful
reload. Use revoke or disable for immediate administrative action.

In the TUI open **Devices → device → External Access**. Enable the
keyboard and use **Refresh state** to inspect presence, the virtual
keyboard, pending code, client PID and session count. Select **Authorize
client** only after comparing codes. **Revoke access** and **Disable
external access** have the same behavior as their CLI equivalents.
The dedicated device name is `Afsun external keyboard`. It exists only
during an approved session. Native notifications, when enabled, can report
authorization and session end.

For request examples, same-user isolation limits and timing definitions,
see [decision 0021](architecture/0021-hardware-bound-external-input.md).

### Physical validation checklist

Perform these checks separately from automated tests in a disposable
desktop session, with a second trusted input device for recovery. Use an
empty editor, no sensitive windows, and only harmless key choices. Keep
measurement records outside the repository. No permission or pairing
changes are needed for this procedure on an already configured machine.

1. With external access disabled, confirm normal input and remapping work.
   Check the external keyboard is absent. Enable only the external role
   on a verified USB keyboard and verify its physical keys still work
   normally before, during and after a client request.
2. Start the example. Inspect pending state, try an incorrect code and
   verify that no keyboard appears. Compare the correct code and approve.
   Verify one session, one dedicated keyboard and the expected editor
   events. After close, verify zero sessions and removal of that keyboard.
3. Repeat with the revocation option. Record the physical disconnect time,
   the daemon detection time, authorization invalidation and cleanup
   separately using the monotonic fields described in decision 0021.
   Check the error and absence of the keyboard. Repeat while a test client
   holds Shift and while a tap is in flight. Confirm subsequent typing
   has no stuck modifier. A completed key operation cannot be undone.
4. Reconnect quickly and after a delay. Confirm no replay or automatic
   approval. Test a new request with the old code and confirm rejection.
   Test a changed port for location identity and a missing or ambiguous
   identity where safe. Confirm no transfer to a different device.
5. Repeat with the verified Bluetooth remote, including power-off and
   ordinary reconnect. Record detection latency independently from USB.
   Radio and battery loss may be reported late. Check for fresh approval
   after reconnect and fail-closed behavior on changed evidence.
6. With an unrelated remapped device active, test manual revocation,
   client exit, cancellation, disable and daemon stop while holding Shift.
   Confirm cleanup every time, normal remapping through external-only
   failures, and safe restart after stop. Confirm notifications reveal
   neither keys nor identifiers. Restore the original external permissions.

### Development measurements

On the development x86_64 host, comparing commit `d22f668` to Stage 18,
stripped locked release size was 7,390,528 versus 7,700,288 bytes.
A fresh isolated managed configuration with no devices and
`daemon --simulate` used 5,192 versus 5,552 KiB VmRSS. Both recorded
zero user plus system ticks over ten idle seconds at 100 Hz. This is a
single sample below the CPU measurement resolution. No dependency changed.
For 500 local simulated `tap K4` control socket round trips after ten
warmups, median/p95 were 45.0/71.1 versus 45.5/63.4 microseconds.
These samples do not establish an improvement. The new external socket
had no baseline. A release test with one synthetic USB device, real Unix
socket, inventory revalidation and mock output measured 167.7/183.3
microseconds median/p95 over 30 taps. It excludes actual uinput, BlueZ
and desktop delivery. Live idle cost and physical timings remain unmeasured.

## Streaming keyboard client (Stage 19)

The standalone standard-library adapter converts text into authorized Afsun
keyboard actions. Afsun owns input execution and physical lifecycle. A text
producer owns content generation. Each component remains independently
replaceable. No model integration or runtime is included.

Select a verified ID with `afsun discover`, enable external permission through
the established workflow, and run in a disposable desktop with an empty editor.
Approve the printed code in a separate trusted CLI or the TUI. Diagnostics are
on stderr. The client never enables permissions or accesses administrative IPC.

```sh
printf 'Hello from Afsun!' | python3 examples/keyboard_stream.py DEVICE_ID
python3 examples/demo_text_producer.py | python3 examples/keyboard_stream.py DEVICE_ID
python3 examples/keyboard_stream.py DEVICE_ID --chars-per-second 5 --start-delay 10 < message.txt
printf 'Hello\n' | python3 examples/keyboard_stream.py DEVICE_ID --allow-newline
printf 'Ctrl+C' | python3 examples/keyboard_stream.py DEVICE_ID --dry-run
```

The default speed is 10 characters/s and focus delay is eight seconds after
approval. Maximum configurable speed is 20 characters/s. Each character uses
one tap or Shift shortcut operation. Protocol operations are separately paced
at no more than 20/s, below the daemon's 32/s bound. Every request waits for its
reply. Monotonic pacing applies backpressure with no catch-up burst.

All printable ASCII maps explicitly to US-QWERTY. Letters, digits, spaces and
punctuation are supported, including shifted symbols. Newline (LF) and tab are
rejected unless `--allow-newline` or `--allow-tab` is selected. No Enter is added
at EOF. Other control characters, invalid UTF-8 and Unicode fail with an error.
Persian and other Unicode input remain future work. Literal `Ctrl+C` is text.
Actual output depends on focus, layout, Caps Lock and physical modifiers.
Do not use terminals, authentication prompts or sensitive applications.

Input reads are capped at 256 bytes with incremental UTF-8 decoding. One
bounded chunk is converted in order, without reading ahead during pacing.
Unsent input is discarded on any error. The socket is monitored while waiting
for stdin, focus or pacing. Revocation exits nonzero, closes stdin and the
session, and never reconnects or replays text. SIGINT and SIGTERM attempt
release_all and close. Afsun remains responsible for authoritative cleanup.
Closing the pipe may notify a producer of its stopped consumer. It does not
terminate an independent model's inference. Dry-run prints action JSON to
stdout without connecting, delay or output events. Live mode logs no text.

For physical validation, first run the uneven demo into an empty editor and
confirm output begins while the producer still runs and chunk boundaries do
not affect ordering. Next use a long producer, disconnect the authorization
device during streaming and during the focus delay, and confirm a nonzero
exit, no further input, no stuck keys and zero sessions. Reconnect and verify
nothing resumes. Start a new operation and manually authorize it. Test Ctrl+C,
SIGTERM, empty input, rejected newline and normal EOF separately. Owner-reported Stage 19 results are recorded in the alpha.3 validation record.

Development measurements on the x86_64 host used simulated endpoints only.
The streaming script is 7,941 bytes with no added dependencies. An idle
Python dry-run process used 13,876 KiB RSS and zero CPU ticks over two seconds
at 100 Hz. Its first action after a pipe write took 1.49 ms; processing a
10,000-character burst to a discarded dry-run output measured 112,613
characters/s. These dry-run values exclude API authorization and pacing.
With a fake Unix endpoint, zero focus delay and speed 20, first character
latency including Python startup and simulated grant was 135 ms. Thirty
characters from a 256-byte burst sustained 19.77 characters/s. Revocation
after the thirtieth action caused nonzero exit in 18.6 ms with exactly thirty
emitted actions and no reconnect. This single sample includes process-wait
measurement overhead and does not measure physical disconnect detection.
Input buffering is bounded by the 256-byte read and decoder state described
in decision 0021. Live hardware throughput remains unmeasured.


## Local language model producer

Python remains optional. `examples/llm_stream_producer.py` uses standard-library
HTTP and SSE to request text from a separately installed local OpenAI-compatible
server. It downloads no models, runs no inference and accesses no Afsun socket.
Afsun executes authorized input, keyboard_stream.py maps text to actions, and
the external model generates content. Each can be replaced independently.
The [owner's experiment](releases/v0.1.0-alpha.3-validation.md) used Qwen 2.5
0.5B GGUF with llama.cpp llama-server on CPU and these server options

```sh
llama-server -m /path/to/your/model.gguf --host 127.0.0.1 --port 8089 -t 6 -c 1024 -ngl 0
```

The command assumes an existing authorized local model and llama.cpp install.
Choose a verified DEVICE_ID using `afsun discover`. Enable external access
explicitly and start the live daemon using the existing workflow. In terminal A

```sh
python3 examples/llm_stream_producer.py \
    --endpoint http://127.0.0.1:8089/v1/chat/completions \
    --model local --timeout 30 --wait-for-start --start-delay 10 \
    --prompt 'Write one short ASCII sentence about a quiet garden. No newline.' | \
    python3 examples/keyboard_stream.py DEVICE_ID
```

The producer waits without making an HTTP request and prints its PID to stderr.
The keyboard client independently requests authorization. In terminal B compare
the actual client code with the pending request, approve it and inspect state

```sh
afsun external status DEVICE_ID
afsun external approve DEVICE_ID CODE
afsun external status DEVICE_ID
```

After authorization is active, send `kill -USR1 PRODUCER_PID` using the exact
PID printed by your producer. Focus an empty text editor within ten seconds.
Generation starts only after this manual signal and delay. Do not send the
signal before approval. Pending keyboard requests expire in 60 seconds.
Use `--allow-newline` on keyboard_stream.py only if generated newlines should
be Enter events. Model output may include unsupported Unicode regardless of
the prompt, which stops the keyboard client. Dry-run can inspect output first.
No example automatically selects a focus target or types into a terminal.

HTTP destination defaults to 127.0.0.1:8089 and accepts only HTTP loopback
addresses or localhost. Set --model to an alias accepted by your own server.
Network inactivity timeout is finite and configurable up to 300 seconds.
SSE lines/events are capped at 64 KiB, prompts at 64 KiB and generation requests
at 256 tokens. EOF is accepted without inventing a completion marker. Timeouts,
invalid responses, cancellation and closed downstream pipes exit with a generic
stderr diagnostic. Prompts/content are not logged by the producer, although
command-line prompts are visible to local process inspection and shell history.
The separate server has its own logging policy. BrokenPipe cleanup does not
promise to stop server inference. Revocation controls Afsun keyboard output
and cannot recall text already delivered. Cancel the upstream job separately
if required.

## Alpha.3 upgrade and downgrade

Existing alpha.2 version 1 configurations remain valid, with external access
disabled by default. Installation never grants a session. Before opting in,
make a mode-0600 backup of your actual configuration (respect AFSUN_CONFIG).
Stop Afsun before changing executable versions. For downgrade preserve a copy
of the alpha.3 file, then restore your backup or remove only the root
external_keyboard field from a reviewed copy. Alpha.2 may reject that field.
Do not overwrite your only copy or delete device/profile settings. Running
`afsun external disable ID` for each permission saves without the field when
empty. Neither permission edits nor package installation automatically approve
clients. Historical physical and performance observations are preserved in
the [alpha.3 validation record](releases/v0.1.0-alpha.3-validation.md).

## Native text streaming

This experimental external input API requires a matching daemon and client.
Use a regular account. Back up your configuration before editing.
Older configurations have no streaming default and require no migration.
Beta.3 may reject the optional `streaming` table. For rollback, stop the
development daemon and start beta.3 with a separate pre-change config copy
via `AFSUN_CONFIG`. Keep the edited configuration.

### Select the device and pace

Use `afsun discover` and choose one verified device. Enable external keyboard
access using the procedure above. Inspect any location-identity warning
before proceeding. Start the regular daemon if needed. Replace ID with the
actual device ID. These operator commands persist per-device settings.

```sh
afsun external enable ID
afsun external streaming ID default on
afsun external streaming ID layout us
afsun external streaming ID native
afsun external status ID
```

In the TUI choose **Devices → selected device → External Access**. Enable
external access, then open **Streaming**. Set the default, layout and pace.
**Refresh** shows the request, PID, session state and number of remaining
characters without the text. Return to **External Access** to refresh and
approve a matching pending code. **Revoke access** ends the request or
session. `afsun status --json` exposes the same data in `external_access`.

* `default off` removes this default. Selecting a different default affects
  future requests. No other device takes over on loss. Disabling external
  permission clears this device's streaming settings.
* `layout us` (default) supports printable ASCII. `layout fa` requires
  Standard Persian XKB ir(pes) with Right Alt as the level selector. The
  [layout reference](architecture/0022-native-text-streaming.md) details
  digits, punctuation, Arabic variants and joiners. No OS layout is changed.
* `native` has no artificial typing delays. Try the following alternatives
  one at a time. Fixed and Natural accept 1–1000 characters/s. The Natural
  example varies the interval by up to 20% and adds 80 ms after a word
  separator and 300 ms after sentence punctuation. Change speed live without
  affecting physical key repeat. Rates are targets and actual throughput
  depends on scheduling and the desktop.

```sh
afsun external streaming ID fixed 12
afsun external streaming ID natural 12 20 80 300
afsun external streaming ID stop-on-press on
afsun external streaming ID newline off
afsun external streaming ID tab off
```

Stop on press, LF and Tab all default to off. Switch each independently
with `on` or `off`. Enabling LF allows Enter and Tab can change focus.
Editing those permissions, press policy or saved layout ends any current
text grant on this device. Stop on press consents to observing physical
presses during that stream. Use an already managed keyboard/remote or a
verified readable keyboard interface. There is no new grab or automatic
permission change. Missing access prevents protected operation. Check the
intended key physically before relying on it. A mouse, a key hidden by an
exclusive grab or a remote that produces no press on that interface cannot
provide this protection. An unrelated keyboard or mouse never serves as
the stop button. Disconnection always revokes after detection.

### Run a producer

**Use an empty editor.** Each invocation needs separate approval. Choose one.

```sh
afsun stream --demo
afsun stream ID --layout fa --start-delay 12 --demo
printf 'A short line.' | afsun stream
cargo run --locked --example native_stream
cargo run --locked --example native_stream -- fa
```

The Cargo examples run from a source checkout and call the Unix socket
directly. The installed demo also needs no stdin. For stdin, use UTF-8.
The client adds no newline and rejects invalid encoding. It waits for each
chunk to complete before reading more. An unsupported character rejects its
whole chunk. Previously dispatched input remains. Send SIGINT or SIGTERM
to the client to cancel. EOF closes after completion.

In another terminal or the TUI compare the pending code, device, text
capability and layout. Approve only your intended client, then focus the
editor during the delay (default eight seconds). Do not use terminals,
authentication prompts or sensitive windows as destinations.

```sh
afsun external status ID
afsun external approve ID CODE
```

For manual cancellation use `afsun external revoke ID`. The client also
observes revocation when idle. A separate producer may continue computing
until it cooperates. Physical input and external keys can interleave,
modifiers can alter the result, and focus changes can redirect text. There
is no system lock or application isolation. Global keys can operate a shell
indirectly even with no command API.

### Owner validation checklist

1. Save current settings and start with a verified device. Check that the
   default fails when unset or disconnected, even with a second permitted
   device available. Confirm that selection alone creates no virtual keyboard.
2. Select US in Afsun and the desktop. Run the default demo, compare and
   approve, then focus the empty editor. Expect exactly
   `A little light moves across the page.` with no Enter. Check session
   count zero and keyboard destruction after EOF.
3. Switch the desktop to Standard Persian. Run the explicit Persian demo.
   Expect `سلام، این یک آزمایش است.`. Check Persian digits and a ZWNJ
   separately. Compare the actual code points. Restore the original layout.
4. Use Fixed at 2 characters/s with a long harmless line. Observe one
   in-flight chunk (at most 64 characters). Try Natural, then Native. Check
   order, Shift release and unchanged ordinary remapping. Check a denied
   newline and unsupported symbol on separate runs.
5. Enable stop on press and reapprove. Move an unrelated mouse, type on an
   unrelated keyboard and disconnect an unrelated test device. The stream
   should continue. Press a harmless designated key. Expect `physical_input`,
   no further stream output, no stuck keys and no remaining session.
6. On separate approved runs revoke manually, interrupt the client, stop the
   daemon, and disconnect the designated device during a pause and mid-chunk.
   Verify terminal error or EOF, cleanup and normal personal input. On
   reconnect check no replay, no virtual keyboard and fresh approval. Record
   detection, revocation and cleanup separately as in decision 0021.
7. Restore the original settings. Disable any test-only permission with
   `afsun external disable ID`. Record the transport, layout, missing or
   altered characters and any delivery limits separately from simulation.

### Stage 21 development measurements

On Linux x86_64 with Rust 1.100.1, the stripped release executable measured
7,990,080 bytes. An isolated `daemon --simulate` with a fresh configuration
and no external session used 5,704 KiB RSS and accumulated zero CPU ticks
over ten seconds at 100 ticks/s. This sample is below timer resolution.
There are no new Cargo dependencies.

Reproduce the following Unix-socket sample with
`AFSUN_MEASURE_STREAM=1 cargo test --release --locked --bin afsun native_mock_measurements -- --nocapture`.
It uses a synthetic USB inventory, real protocol and poll loop in the
harness, and recorded key events in place of uinput. The producer and
server share a test thread. CPU is thread CPU time divided by wall time.
Each chunk has 64 alternating lowercase and uppercase letters, averaging
three key transitions per character, excluding synchronization events.

| Mode | Characters/s | Key events/s | CPU | Acceptance µs | First key µs | Cancel µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Native | 16,397.8 | 49,193.3 | 35.95% | 171 | 325 | 13 |
| Fixed 20 | 20.2 | 60.5 | 0.57% | 181 | 337 | 15 |
| Fixed 100 | 97.7 | 293.0 | 2.70% | 184 | 345 | 16 |

Native sent 769 chunks over approximately three seconds, including the first
chunk of a fourth window. Budget is 256 × 64 characters per full window.
Each paced run sent one chunk with no trailing wait. Acceptance and first
key are median times from request start. Cancellation is a single request
to closed reply with an accepted chunk pending. These figures exclude
physical hardware, Bluetooth loss detection, application processing and
model inference. These are simulated protocol measurements, not physical
desktop typing speeds. See the release validation record for confirmed owner
physical observations.

## Ravi integration

[Ravi](https://github.com/soroush-zendedel/ravi) is a separate, lightweight
CPU-only GGUF inference engine. See its
[v0.1.0-alpha.1 release](https://github.com/soroush-zendedel/ravi/releases/tag/v0.1.0-alpha.1).
Ravi and Afsun can be installed and operated independently. Neither project
automatically downloads, installs, or starts the other.

First choose the intended enrolled physical device with `afsun discover`.
Enable external keyboard access and choose it as the default streaming device.
Set a supported layout and typing pace using the existing interfaces:

```sh
afsun external enable DEVICE_ID
afsun external streaming DEVICE_ID default on
afsun external streaming DEVICE_ID layout us
afsun external streaming DEVICE_ID natural 12 20 80 300
```

For Standard Persian, select `layout fa` instead. These settings are also
available under **Devices → selected device → External Access → Streaming**.
Use the exact pace you want; for example `native` prioritizes throughput,
`fixed 12` configures 12 characters per second, and Natural accepts a target
rate, variation percentage, word pause, and sentence pause.

### Live rhythm controls

The saved pace above is the starting pace for a session. These internal
actions adjust only the active text session; they do not write device
settings. Use `stream.speed_up`, `stream.speed_down`, `stream.native_speed`,
and `stream.cancel` on any enabled controller, including a controller other
than the device authorizing the text session. Dial modes belong to profiles.
`afsun dial list` lists modes in the CLI's active profile; **Select dial mode**
reloads configuration and lists modes in the selected device's resolved
profile. This is profile-scoped enumeration, not stale TUI state, so the lists
can differ when the profiles differ.

For a managed device, create the mode in its intended assigned profile and
select it for that device/profile:

```sh
afsun devices profile-dial-create DEVICE_ID PROFILE
afsun devices profile-setting DEVICE_ID PROFILE dial typing-speed
```

Creation adds `typing-speed` with clockwise `stream.speed_up` and
counterclockwise `stream.speed_down`. It is safe to repeat. If that mode name
already has customized actions, creation reports the conflict and preserves
the mode. The TUI path is **Devices → selected device → Settings → Create
Typing Speed dial mode for profile**; choose the intended profile, then
confirm selecting the new mode. This flow refreshes the device screen after
the settings apply.

The TUI reports device-wide or profile-specific `+`/`-` overrides that shadow
the mode actions and asks before removing them. Removing such an override
changes that device's behavior in every dial mode in its scope. Leave it in
place to preserve the existing behavior, or explicitly remove only the
conflicting direction with `afsun devices unbind DEVICE_ID +` or
`afsun devices profile-unbind DEVICE_ID PROFILE +` (and likewise for `-`).
For a programmable button, edit its row in **Bindings** and choose a stream
action. Existing bindings are not replaced automatically.

Each dial turn changes Fixed or Natural by one character per second, clamped
to 1–1000. Natural keeps its configured variation and word/sentence pauses.
In Native mode, speed up does nothing; speed down enters Fixed at 10
characters per second. Use `stream.native_speed` to return explicitly to
Native. A change takes effect at the next character boundary. `stream.cancel`
ends the authorized session through the normal cleanup path. An authorization
device press still cancels first when stop-on-press is enabled; rhythm actions
do not exempt it. Actions do nothing when there is no active text session.
The session status distinguishes
the effective active pace from the saved pace and labels a changed pace as
temporary. Notification settings apply, with pace updates coalesced into one
replaceable notification.

Indefinite pause/resume is not offered: the current Afsun client waits for a
completion ACK with a finite per-chunk timeout, and Ravi uses this
completion-based flow. Holding an ACK during an indefinite pause would make
the client time out. A coordinated protocol/client change is needed before
adding pause controls.

Launch Ravi with Afsun output:

```sh
ravi -m model.gguf --output afsun
ravi -m model.gguf --output afsun --afsun-layout fa
```

Compare Ravi's pending session in `afsun external status DEVICE_ID` and
manually approve its code with `afsun external approve DEVICE_ID CODE`. Then
focus the intended application. Use the configured dial or button to adjust
the temporary session pace, or revoke the session with `afsun external revoke
DEVICE_ID`. Ravi receives producer-level backpressure from Afsun and can wait
for output completion before continuing generation. An unrelated producer
must cooperate with cancellation; Afsun does not automatically stop every
producer's computation.

For confirmed inference feedback, Ravi may negotiate the optional
`producer_status` feature and report its actual active tolerance, pending
uncertainty, generation number, and state on the same authorized session
socket. Afsun reports tolerance and uncertainty as parameter percentages; it
does not estimate them from dial turns or present them as factual correctness.
See the [producer status wire contract](architecture/0022-native-text-streaming.md#producer-status-feedback).

For Ravi's experimental manual inference protocol, configure a shared
profile-scoped dial mode and select it for the device profile:

```sh
afsun devices profile-manual-dial-create DEVICE_ID PROFILE
afsun devices profile-setting DEVICE_ID PROFILE dial manual-inference
```

The mode maps clockwise to `stream.token_step` and counterclockwise to
`disabled`. The device TUI offers the same **Create Manual Inference dial mode
for profile** setup and selection flow, including its existing conflict
review. Center-button actions and other dial modes stay independent. Manual
inference requires Ravi to negotiate `pause_resume`, `producer_controls`,
`producer_status`, and `manual_step_v1` together. See the [manual inference
wire contract](architecture/0022-native-text-streaming.md#manual-inference-steps-stage-27b-a)
for readiness IDs, step events, confirmation semantics, and rate limits.

**Owner physical check:** with the installed Ravi release and a spare device,
configure a Fixed starting pace, launch `ravi -m model.gguf --output afsun`,
approve the displayed request, and focus an empty editor. Generate a short
line, turn the configured dial or press the configured button during the
chunk, and check that output order is intact and the reported active pace
changes. Exercise Native and `stream.cancel`; confirm cancellation ends the
session in `afsun external status DEVICE_ID`. Repeat once with the rhythm
controller separate from the authorization device. This procedure checks
operator behavior only; it does not replace the focused automated regressions.

The API permits one pending or active external session at a time and supports
US English and Standard Persian text mappings. General Unicode input is not
supported. The desktop's active keyboard layout must match Afsun's mapping;
Afsun does not change the system layout. Keyboard events follow application
focus, so physical and external input may interleave. A completion ACK means
the requested output completed at the Afsun protocol boundary, not that the
focused application processed it. Physical presence is not cryptographic
client authentication. Linux and BlueZ determine hardware-disconnect detection
latency, and revocation cannot undo input already delivered. Producers must
cooperate with cancellation. Global keyboard output can operate focused
applications, including terminals. Native throughput measurements are
simulated and do not guarantee physical desktop typing speeds.

For downgrade to beta.3, stop Afsun first and use a backup or reviewed copy
with the newly introduced `streaming` settings removed. Beta.3 may reject the
streaming table. Preserve the version 1 configuration and all unrelated
device, profile, and permission settings; external access and new streaming
permissions keep their safe defaults.

### Pause native text delivery

For producers that negotiate `pause_resume`, assign `stream.toggle_pause`
to a programmable button using the TUI internal-action selector. Explicit
`stream.pause` and `stream.resume` are also available. Existing bindings are
not changed. Optional notifications announce “Afsun — Typing paused” and
“Afsun — Typing resumed”; external status shows paused/running state.
Speed controls work during pause. Cancel, physical disconnection, revocation
and configured stop-on-press remain authoritative. With stop-on-press enabled,
a physical press can revoke the session instead of pausing it.

Legacy producers, including clients that do not negotiate the feature, retain
their existing behavior and receive operator feedback if pause is attempted.
The Ravi integration cooperates by pausing inference at a safe producer
boundary while keeping the session available for resume and revocation. Afsun
does not suspend arbitrary external processes. See the
[pause/resume protocol](architecture/0022-native-text-streaming.md#stage-23a-negotiated-pauseresume-stage-23b-contract).
