# Afsun

Afsun is a native Linux input remapper for people who want to make each
keyboard, mouse, shortcut remote, and verified receiver function behave the
way they work. It runs as a normal user after a one-time, explicit device
permission setup. It does not need a desktop environment or systemd.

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
The v0.1.0-alpha.1 assets include x86_64 and AArch64 Linux archives and Debian
packages, plus SHA-256 checksums.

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

For Stage 16, the owner also reported physically validating one sequential
macro that typed `clear` character by character and then pressed Enter. That
owner observation is distinct from automated macro regression tests.

See docs/usage.md for full workflows and recovery steps. Hardware observations
and their evidence status are under docs/hardware and docs/observations.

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

## Draft alpha release notes

The current release candidate notes are in
[`docs/releases/v0.1.0-alpha.1.md`](docs/releases/v0.1.0-alpha.1.md). The
alpha is not published yet. The
[`validation report`](docs/releases/v0.1.0-alpha.1-validation.md) separates
owner-confirmed hardware results from checks that remain pending.

## Build from source

Contributors need stable Rust and Cargo 1.89 or newer, rustfmt, Clippy, and
Python 3 for the offline test suite. From a checkout run:

    cargo fmt --check
    cargo check --locked
    cargo test --locked
    make check
    cargo build --release --locked
    make package
    make deb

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
