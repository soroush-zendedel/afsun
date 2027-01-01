# Afsun v0.4.0-beta.1 — One Turn, One Token

A programmable input remapper and automation engine for Linux.

Change what a keyboard key, mouse button, wheel direction, or shortcut-remote
button does. Give devices independent profiles, correct a dial that scrolls
backwards, repeat an action while a control is held, or run a short input
sequence from one press. Afsun is terminal-first and runs as an ordinary user
after explicit device permission setup.

[**Download Afsun v0.4.0-beta.1**](https://github.com/soroush-zendedel/afsun/releases/tag/v0.4.0-beta.1)

**One Turn, One Token.** Give humans control over the rhythm of generation.
This release adds negotiated manual inference steps for Ravi v0.5.0-alpha.1.
With the profile-scoped Manual Inference dial mode, one eligible clockwise
detent spends one fresh readiness ID and requests one token step. Readiness is
single-use, never queues or accumulates credit, and only Ravi's confirmed
committed-token count reports generated tokens. The independent
Inference Tolerance and typing-speed dial modes keep their own controls and do
not change one another or saved streaming pace. Existing authorization,
revocation, legacy-client compatibility, and native streaming behavior remain
in place.

The owner reports joint physical observations with Ravi: dial-controlled token
generation; generation interrupted when inference tolerance reached its
threshold; live tolerance adjustment; and, after hesitation was cleared, Ravi
waiting for a fresh manual generation request. These observations do not claim
physical validation of disconnect handling, rapid-spin discard behavior, or
extended manual idle intervals. The external input API remains experimental
and manually authorized.

**Physical presence. Programmable access.**

Optional experimental hardware-bound external keyboard access is available to
explicitly authorized local applications. Removing the selected device
revokes that access after disconnection detection.

## What it supports

- USB keyboards and mice through Linux evdev, with native passthrough for
  controls the user has not remapped.
- Verified keyboard and mouse functions from the tested MOSART 2.4 GHz USB
  receiver. Its keyboard and mouse functions are managed independently.
- XP-Pen/HANVON ACK05 shortcut remote over USB and native Bluetooth, using
  Standard HID by default. Vendor Mode is a separate, explicit per-device
  selection; Afsun never switches modes automatically.
- Shared profiles with per-device binding and filter overrides.
- Keyboard and mouse remapping, wheel and dial reversal filters, Hold-to-Repeat,
  Cyclic Bindings, Cycle Repeat, Sequential Macros, a binding wizard, and a
  terminal dashboard.
- Canonical internal actions shared by the CLI, TUI and binding wizard;
  dial switching uses `dial.next_mode` and `dial.previous_mode`.
- Private named shell, Bash, Python, and executable commands, with explicit
  daemon-session authorization and a TUI command manager.

Afsun does not claim universal Linux input compatibility. An input function
must be identifiable and safely isolated before Afsun can manage it. Tablet,
pen, touch, system-control, and unknown sibling interfaces are left alone.
Some ACK05 firmware combinations may omit held bits when several buttons are
held simultaneously.

## Make each control work your way

- **Bindings** map one physical control to one action. Unmapped controls keep
  their native behavior. Device-specific bindings can differ while devices
  share profiles.
- **Profiles** collect a workflow's bindings and settings. Each device can
  switch through its own ordered profile list, such as Terminal and Firefox.
- **Cycles** run the next action on each activation and wrap to the first.
  Cycle Repeat advances through the cycle while an eligible control is held.
- **Hold-to-Repeat** repeats one eligible action after a configurable delay
  and interval.
- **Sequential macros** run a bounded ordered sequence of input actions, text
  entry, and delays from one press. They generate input events; they do not
  run shell commands.
- **Named commands** asynchronously launch user-owned shell, Bash, Python, or
  executable definitions. Bindings require explicit `--allow-bash`
  authorization for that daemon session.

Use the terminal dashboard and Binding Wizard to configure devices, or use
the CLI for direct operations and scripts. Afsun has no mandatory graphical
desktop dependency. Portable Profile import/export is not implemented;
profiles remain local to the user's configuration.

The verified XP-Pen/HANVON ACK05 works through Standard HID or, after explicit
per-device selection, Vendor Mode. Standard HID exposes K1–K10 and dial
directions on the tested hardware. Vendor Mode exposes K1–K11, including the
physical dial-center `DIAL_PRESS`, and dial directions. Vendor Mode is not
activated automatically. Standard HID does not provide a reliable center
button event.

For example, one remote can use separate Terminal and Firefox profiles while
a global K9 binding remains `profile.next` across profiles. Profile setup and
editing are available in the TUI and Wizard; see the
[profile workflow](docs/usage.md#per-device-profile-workflows).
Wheel and dial reversal filters are independently configurable for applicable
devices. The default remains 10 ms; a device can use another saved value, for
example a 200 ms dial window on a particular Bluetooth remote.

For example, a named application launcher can be bound to a remote button
after the daemon is explicitly authorized for saved commands:

    afsun command set open-firefox 'firefox'
    afsun start --allow-bash
    afsun devices bind DEVICE_ID K1 bash:open-firefox

The macro editor can likewise build a key sequence such as `clear`, a short
delay, then Enter. Macro text produces keyboard input, while the named command
above launches a process; neither is run during binding preview or capture.

## Quick start

After installing a release:

    afsun setup
    afsun start
    afsun

The no-argument command opens the interactive terminal dashboard when run in
an interactive terminal. Explicit command-line operations remain available.

Setup displays the devices and permission plan. It asks before any system
permission change. It does not enroll devices, activate ACK05 Vendor Mode,
start the daemon, or replace existing user configuration without confirmation.
After setup, select and enable only the devices you want Afsun to manage, then
use the binding wizard.

Check the daemon and enrolled devices with `afsun status`. The default output
uses short names and readable state labels; `afsun status --verbose` includes
full device identities and configuration sources, while `afsun status --json`
prints a versioned JSON report for scripts. Examples and the JSON fields are
documented in [the operator guide](docs/usage.md#status-and-device-health).

## Install

Binary archives and Debian packages are published on the
[Afsun GitHub Releases page](https://github.com/soroush-zendedel/afsun/releases).
The v0.2.0-beta.2 release provides x86_64 and AArch64 Linux archives and
Debian packages, plus SHA-256 checksums. See the
[In Your Hands release notes](docs/releases/v0.2.0-beta.2.md).

For the user-local archive, download the matching x86_64 or AArch64 archive,
verify it against SHA256SUMS, extract it, then run install.sh as your regular
user. The archive installer only writes Afsun program files under ~/.local.
It does not change ~/.config/afsun, device permissions, groups, or daemon
state. Run uninstall.sh from the extracted archive to remove those program
files; user configuration and state stay in place.

On Debian or Ubuntu, install the matching .deb through apt. The package
contains the executable and documentation. Package installation does not
install udev rules, change group membership, enroll a device, start a daemon,
or activate Vendor Mode. Remove or upgrade it with the package manager.

No binary installation requires Rust, Cargo, Python, or development tools.
The distributed Linux binaries are built on Ubuntu 22.04 and require glibc
2.35 or newer and libgcc_s. Afsun uses Linux evdev and uinput kernel
interfaces. Bluetooth Vendor Mode uses the system's already-running BlueZ
D-Bus service. Permission setup is separate and explicit.

## Permission and safety model

Afsun is an ordinary user process. The daemon is not setuid and is not
started as root. The setup and permission commands generate narrow rules for
selected, verified device functions and show the proposed changes before
requesting administrative authorization. They never grant all event or
hidraw nodes, change permissions silently, or enroll hardware as a side effect.

Afsun does not manage Bluetooth pairing or radio state. USB Vendor Mode only
uses the verified ACK05 vendor interface. Existing devices use Standard HID
unless the user selects Vendor Mode explicitly. Original configuration,
profiles, and filters are preserved when selecting a mode.

To stop remapping and release grabs and synthetic controls, run:

    afsun stop

Keep an independent keyboard and mouse available during first hardware tests.
If a selected keyboard is grabbed, an independent recovery keyboard remains
usable.

## Validation and support status

Automated offline tests cover discovery fixtures, device identity, remapping,
cleanup, persistence, packaging content, and simulated daemon operation. They
do not establish compatibility with arbitrary hardware.

Owner-reported physical validation includes five concurrently managed devices:
a wired HP keyboard and mouse, independent keyboard and mouse functions from a
MOSART receiver, and an ACK05 Bluetooth remote. The owner also confirmed ACK05
Vendor Mode button and dial reports over USB and Bluetooth, including K11
center edges. The Bluetooth remote's preferred 200 ms dial filter is a
device-specific owner setting; the default remains 10 ms. USB remote filter
settings are independent. These reports do not establish behavior on all
hardware revisions or unrestricted simultaneous-button rollover.

For the dial correction on the beta branch, the owner confirmed that
profile-specific `+` and `-` binding configuration now works and that
direction reversal accuracy improved. Normal and rapid rotation are
satisfactory in daily use. Extremely rapid reversals may still occasionally
be missed; this beta does not claim that all reversal issues are eliminated.
Bluetooth Vendor Mode dial reports retain their monotonic notification receipt
timestamps through batching so the configured filter can evaluate observed
report spacing. Afsun does not infer a direction absent from hardware reports.

For Stage 16, the owner also reported physically validating one sequential
macro that typed `clear` character by character and then pressed Enter. That
owner observation is distinct from automated macro regression tests.

See docs/usage.md for full workflows and recovery steps. Hardware observations
and their evidence status are under docs/hardware and docs/observations.

An illustrative 80-column status view looks like this (device names and
settings depend on the enrolled hardware):

    Afsun status
    Service: Running
    Devices: 2 enrolled · 2 active

    DEVICE                  TRANSPORT     STATE    REVERSAL
    HP Business Slim Key…   USB           Active   —
    Shortcut Remote — Blu…  Bluetooth     Active   dial 200 ms

Use `afsun status --verbose` for identities and setting sources, or
`afsun status --json` for scriptable structured output.

## Per-device profiles

Managed devices can have an independent ordered profile sequence while sharing
profile definitions. Binding precedence is device-profile override, global
device override, shared profile/group binding, then native/default behavior.
Existing `devices.bindings` entries keep their global-device meaning. New
devices start with the currently active profile; adding another profile is an
explicit operation. See the “Per-device profile workflows” section in
[`docs/usage.md`](docs/usage.md) for a Terminal/Firefox shortcut-remote example.

## Commands and scripts

Named commands can be managed with `afsun command` or from the TUI's
**Commands & Scripts** screen. They run as the ordinary user, are never
executed by discovery, preview, capture, or simulation, and bindings remain
blocked unless the daemon was explicitly started with `afsun start
--allow-bash`. That option authorizes every saved named command for that
daemon session. See the [command and script guide](docs/usage.md#commands-and-scripts)
for shell, Python, executable, and binding examples.

## Optional notifications

When enabled, Afsun can send brief profile, group, dial-mode, connection,
macro-completion, and command-launch feedback to the user's existing
freedesktop notification service. Notifications are disabled by default and
do not install or start a desktop service. See the
[usage guide](docs/usage.md#optional-native-notifications).

## Hardware-bound External Input

Afsun can provide virtual keyboard access to explicitly authorized external
applications. A selected physical device must remain present. Detected
removal revokes authorization, releases session keys and destroys the dedicated
virtual keyboard. Ordinary input remains independent. Reconnection requires
fresh approval. External access defaults to disabled.

```text
External Application
         |
   Authorized API
         |
       Afsun <--- Physical device presence
         |
   Virtual Keyboard
         |
 Linux Applications
```

Select a verified device, enable its external keyboard permission, then start
a client. Compare the client's code in a second trusted CLI or the TUI.

```sh
afsun discover
afsun external enable DEVICE_ID
python3 examples/external_keyboard.py DEVICE_ID
# In a second terminal, compare CODE with the intended client first.
afsun external status DEVICE_ID
afsun external approve DEVICE_ID CODE
afsun external revoke DEVICE_ID
```

The standalone keyboard streaming client uses only the Python standard
library and required no changes to the Rust runtime. The core API requires
no Python. Focus an empty editor during the post-approval delay.

```sh
printf 'Hello from Afsun!' | python3 examples/keyboard_stream.py DEVICE_ID
python3 examples/demo_text_producer.py | python3 examples/keyboard_stream.py DEVICE_ID
python3 examples/llm_stream_producer.py --wait-for-start \
    --prompt 'Write one short ASCII sentence about a quiet garden.' | \
    python3 examples/keyboard_stream.py DEVICE_ID
```

For the model pipeline, approve the keyboard session first. Then send SIGUSR1
to the producer PID it prints and focus the editor during its ten-second
delay. See the [complete workflow](docs/usage.md#local-language-model-producer).
The owner verified a local Qwen 2.5 0.5B GGUF model with llama.cpp CPU
inference streaming text through an external Python adapter and Afsun into an
editor. The [evidence record](docs/releases/v0.1.0-alpha.3-validation.md)
preserves the observed output. Models remain optional content producers.
Afsun has no AI framework or model runtime dependency.

Only one pending or active external session and only keyboard output are
supported. The Python streaming example maps ASCII/US-QWERTY, with explicit
newline and tab options. General Unicode, external pointer/stylus and generic Bluetooth
keyboard authorization remain future work. Bluetooth presence depends on the
verified supported topology and Linux/BlueZ detection. Delivered text cannot
be undone. No automatic reauthorization is provided.

### Native text streaming

> Don't print the model's output. Type it.
>
> The machine should adapt to the rhythm of the human, not require the human to adapt to the machine.

An authorized local application can send bounded UTF-8 text chunks directly
over a Unix-domain socket. Afsun maps English US or Standard Persian to key
chords and owns timing, releases and cancellation. Native mode prioritizes
reliable throughput; Fixed mode uses a configured character rate; Natural mode
adds configurable timing variation and pauses for a human-readable,
collaborative communication rhythm. The user controls authorization, pace and
revocation. This is not a means of impersonation or bypassing security or
automation detection.

With the daemon running and a verified external keyboard permission as
above, try a short demo in an **empty editor**. Use the actual enrolled ID.

```sh
afsun external streaming DEVICE_ID default on
afsun stream --demo
# In another terminal, inspect and compare the code, then approve
afsun external status DEVICE_ID
afsun external approve DEVICE_ID CODE
# Focus the editor within eight seconds
```

The default is US with no artificial typing delays. Match the desktop layout
before starting. Try `afsun stream --layout fa --demo` for Persian, or
`printf 'Hello' | afsun stream` for stdin. Each invocation needs approval.
Under **Devices → External Access → Streaming** set a slower pace or opt in
to interruption by the selected device. Use `afsun external revoke DEVICE_ID`
to stop. See the [operator guide](docs/usage.md#native-text-streaming),
[wire protocol](docs/architecture/0022-native-text-streaming.md) and
[direct Rust example](examples/native_stream.rs).

Physical presence is not cryptographic device authentication. Same-user
processes are not inherently isolated. Global keys affect the focused app and
can indirectly enter shell commands. Use an empty editor, never a sensitive
application. Read the [beta.3 security limitations](docs/releases/v0.1.0-beta.3.md)
before opting in.

### Ravi integration

[Ravi](https://github.com/soroush-zendedel/ravi) is a separate, lightweight
CPU-only GGUF inference engine. Ravi and Afsun are independently installable;
neither downloads, installs, or starts the other. Ravi can send generated text
to Afsun with:

```sh
ravi -m model.gguf --output afsun
ravi -m model.gguf --output afsun --afsun-layout fa
```

The operator enrolls and authorizes the intended physical device, enables its
external access and selects it as the default streaming device, sets the
keyboard layout and pace, and launches Ravi. The operator then compares and
manually approves the external session, focuses the intended application, and
can change the typing speed or revoke access at any time. Ravi receives
backpressure from Afsun and can wait for output completion before continuing
generation. This cooperation does not make every independent producer stop
computing automatically. See the [Ravi integration workflow](docs/usage.md#ravi-integration).

The API supports one pending or active external session at a time, US English
and Standard Persian mappings, and no general Unicode input. Match the
desktop's active layout; Afsun does not change it. Keyboard events follow
application focus and may interleave with physical input. A completion ACK
does not guarantee application processing. Physical presence is not
cryptographic client authentication, disconnect detection depends on Linux
and BlueZ, and revocation cannot undo delivered input. Producers must
cooperate with cancellation. Global keyboard output can operate focused
applications, including terminals. Native throughput measurements use
simulation and are not physical desktop typing-speed guarantees.

## Earlier release notes

The [v0.1.0-beta.3 release notes](docs/releases/v0.1.0-beta.3.md) summarize
the current beta. The beta.1 and beta.2 tags were not published after their
release validation failures; their release notes remain available for those
historical records. Earlier releases remain available:

- [v0.1.0-alpha.3](docs/releases/v0.1.0-alpha.3.md)
- [v0.1.0-alpha.2](docs/releases/v0.1.0-alpha.2.md)
- [v0.1.0-alpha.1](docs/releases/v0.1.0-alpha.1.md)

The alpha.2 release notes and validation report preserve the compatibility
details and evidence status for that release.

## Build from source

Contributors need stable Rust and Cargo 1.89 or newer, rustfmt, Clippy, and
Python 3 for the offline test suite. From a checkout run:

    cargo fmt --check
    cargo check --locked
    cargo test --locked
    make check
    make check-lean
    cargo build --release --locked
    make package
    make deb

`make check` remains the standard full validation command. `make check-lean`
runs the same tests, formatting check, and strict Clippy check with Cargo
incremental compilation and debug information disabled for development and test
profiles. It can reduce `target/` disk usage on constrained development
systems; it does not change release build settings.

Owner-measured clean debug builds used 1.8 GiB with the default settings
(test compilation 26.15 s, Clippy 16.69 s) and 436 MiB with `make check-lean`
(test compilation 20.86 s, Clippy 10.76 s). These are clean-build
measurements, not incremental-build benchmarks, and can vary by machine.

The tests use synthetic sysfs, evdev, HID, and remapping input. They do not
open connected devices or require elevated privileges. Package creation does
not install the package or modify system permissions.

## License

Afsun is licensed under the GNU General Public License, version 3 or (at your
option) any later version. This is the meaning of the SPDX identifier
GPL-3.0-or-later in Cargo.toml. The complete license is in LICENSE.

The locked Rust dependencies retain their own licenses. The distribution
artifacts include THIRD_PARTY_NOTICES.md with dependency license expressions
and upstream license and copyright notice files. Review those notices when
redistributing a modified Afsun build.
