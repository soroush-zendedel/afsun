# AFSUN
## Native Linux Input Remapping Engine

**Project:** Afsun  
**Executable:** `afsun`  
**Repository:** `soroush-zendedel/afsun`  
**Platform:** Linux  
**Language:** Rust (edition 2024)<br>
**Architecture:** Native Linux Userspace  
**Distribution:** Standalone Executable  
**Initial Hardware:** XP-Pen Wireless Shortcut Remote  
**Document Version:** 1.1<br>
**Target Initial Release:** v0.1.0

---

## Current status and setup

Afsun now has an experimental native Rust remapper. It supports the recorded
USB remote format, virtual keyboard and mouse output, configurable wheel
filtering, TOML profiles, a Unix socket daemon, CLI and line-oriented TUI.
The numbered sections below are the wider specification. See the
[operator guide](docs/usage.md) for implemented commands, device access and
known limits. The physical dial center remains unresolved.

Use [`afsun check`](docs/usage.md#preview-configured-controls) for a physical preview with saved bindings and filters.
For raw reports, see [the guided input-only test](docs/usage.md#test-the-physical-buttons-and-dial).
It isolates the USB remote and prints reports without executing shortcuts.

Try the software without devices from the repository root. Run `init` only
once. The simulator uses the same profile file as the live daemon.

```sh
cargo build --locked
./target/debug/afsun init
./target/debug/afsun daemon --simulate
```

In another terminal, try `./target/debug/afsun tui` and enter `tap K1`,
`tap DIAL_PRESS`, `tap +`, then `stop`. The simulation never emits input.
For a release build, use `make check`, `make package` or `make install`.

- [Current TOML defaults](packaging/config.toml)
- [Rust decision and build checks](docs/architecture/0001-rust.md)
- [USB identity, interfaces and descriptors](docs/hardware/initial-investigation.md)
- [Button map, dial experiments and mouse wheel tests](docs/hardware/control-discovery.md)

### Install Rust on Linux

Run the [official rustup installer](https://rust-lang.org/tools/install/) as
your regular development user, without sudo. The [minimal profile](https://rust-lang.github.io/rustup/concepts/profiles.html)
plus rustfmt and Clippy skips the local documentation download. The installer
sets up a per-user toolchain and may update shell startup files.

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable --component rustfmt --component clippy
. "$HOME/.cargo/env"
rustc --version
cargo --version
```

From the repository root, run the following without hardware access.
The initial Cargo build needs registry access unless dependencies are cached.

```sh
python3 -B -m unittest discover -s tests
cargo build --locked
cargo test --locked
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo build --release --locked
```

Use the same account for Cargo and Codex. Load `$HOME/.cargo/env` in
pre-existing shells if Cargo is missing from PATH. Only individual hardware
diagnostics may require elevated access.

# 1. Project Vision

Afsun is an independent, lightweight, open-source Linux input remapping engine designed to provide comprehensive control over programmable shortcut remotes and similar physical input devices.

Its initial hardware target is the wireless shortcut remote supplied with my XP-Pen Deco Pro LW Gen 2 graphics tablet.

The remote is expected to be an XP-Pen ACK05, but its exact hardware identity, protocol, and supported capabilities must be verified directly against the connected device.

Linux exposes the USB remote through keyboard, mouse and digitizer interfaces. Observed button and dial actions use keyboard reports.

The objective is to transform this physical remote into a fully programmable virtual keyboard and mouse using the native Linux input subsystem, without requiring the proprietary XP-Pen software.

Afsun should allow the user to assign arbitrary keyboard shortcuts, mouse actions, multimedia controls, shortcut groups, and independent rotary dial modes to the physical controls.

Afsun must operate independently of graphical desktop environments.

It must work on a minimal Linux system, including systems that have no graphical stack installed.

The long-term objective is to establish a reusable foundation for supporting additional programmable input devices from different manufacturers.

**Afsun — Your hardware. Your rules.**

---

# 2. Fundamental Architectural Principles

The following principles are permanent architectural requirements.

## 2.1 Native Linux Userspace

Afsun must operate in Linux userspace and communicate with the kernel through standard Linux interfaces.

Prefer:

- evdev.
- hidraw.
- uinput.
- sysfs.
- ioctl.
- epoll.
- netlink.
- Unix domain sockets.
- Standard POSIX interfaces.

Afsun must not require a custom kernel module unless a demonstrated hardware limitation makes every reasonable userspace solution insufficient.

The objective is native kernel input integration, not the implementation of application logic inside the kernel.

## 2.2 Permanent Display-Server Independence

Afsun must never depend on:

- X11.
- Wayland.
- GNOME.
- KDE.
- Niri.
- GTK.
- Qt.
- Electron.
- A graphical desktop session.
- A particular window manager.
- A particular compositor.
- Graphical input injection APIs.
- Desktop-specific shortcut management APIs.

The core service must not need to inspect or depend on the following environment variables:

- DISPLAY.
- WAYLAND_DISPLAY.
- XDG_SESSION_TYPE.
- XDG_CURRENT_DESKTOP.

Afsun must not bind its hardware controls directly to graphical applications.

It generates standard Linux input events. The operating system and receiving applications determine how those events are interpreted.

No graphical desktop configuration application is planned.

## 2.3 Headless by Design

The remapping engine must operate without a terminal window or management interface being open.

It must support:

- Minimal Linux installations.
- Linux virtual consoles.
- Headless systems.
- Embedded Linux.
- Buildroot-based systems.
- Ordinary desktop Linux distributions.
- Systems without systemd.

The terminal interface is an optional management layer, not a requirement for input processing.

## 2.4 Local and Offline Operation

Afsun must operate entirely locally.

Do not introduce:

- Cloud services.
- Telemetry.
- Analytics.
- User accounts.
- Online authentication.
- Remote configuration servers.
- Mandatory network communication.
- Proprietary runtime dependencies.

Network access may be used during development to retrieve documentation and dependencies, but normal application operation must not require internet access.

## 2.5 Hardware Independence

The initial implementation should support the XP-Pen ACK05, if confirmed.

However, Afsun must not be designed as an XP-Pen-only application.

Device-specific protocols must be isolated from the general remapping engine.

Adding another supported device should not require rewriting:

- The remapping engine.
- The virtual input backend.
- The configuration system.
- The profile manager.
- The group manager.
- The CLI.
- The TUI.

---

# 3. Development Scope

## 3.1 Required Capabilities

The initial project should eventually provide:

- Automatic hardware discovery.
- Physical remote identification.
- Hardware diagnostics.
- Interactive hardware calibration.
- Native hardware event processing.
- Virtual keyboard creation.
- Virtual mouse creation.
- Programmable physical buttons.
- Programmable rotary dial.
- Independent dial modes.
- Multiple shortcut groups.
- Multiple profiles.
- Persistent configuration.
- Live configuration updates.
- Background remapping service.
- Scriptable command-line interface.
- A polished interactive terminal interface.
- Device disconnection and reconnection handling.
- Automated tests.
- Physical hardware validation.
- Linux packaging and installation documentation.

## 3.2 Explicitly Out of Scope

Do not implement:

- Drawing tablet configuration.
- Stylus configuration.
- Pen pressure processing.
- Absolute tablet coordinate mapping.
- Display calibration.
- Screen orientation mapping.
- Window management.
- Graphical desktop applications.
- Browser-based configuration interfaces.
- Desktop-specific automatic application bindings.
- Screen capture.
- Global keyboard monitoring.
- Firmware flashing.
- Bootloader modification.

The physical tablet and stylus must remain unaffected by Afsun.

---

# 4. Implementation Language

The previous requirement to implement Afsun in Go has been removed.

Language selection must be based on technical suitability for a native Linux hardware service.

## 4.1 Selected Language: Rust

The project selected stable Rust in [ADR 0001](docs/architecture/0001-rust.md).

Reasons include:

- Native Linux system call access.
- No garbage collector.
- Memory safety in safe Rust.
- Predictable resource management.
- Ownership-based file descriptor management.
- Strong error handling.
- Suitability for long-running services.
- Low-level hardware communication capabilities.
- Good support for native input interfaces.
- Cross-compilation capabilities.
- Potential for standalone executable distribution.

Use the current stable Rust toolchain available to the project.

Use Cargo for dependency management, building, and testing.

## 4.2 Alternative Language: Modern C++

C++20 or a newer suitable standard is acceptable if hardware investigation establishes a meaningful technical advantage.

Possible reasons include:

- Required native hardware libraries.
- Better integration with existing Linux libraries.
- Cross-compilation constraints.
- Packaging requirements.
- Demonstrably simpler hardware communication.
- Significant measured performance or resource advantages.

If C++ is selected, prefer:

- RAII.
- Modern resource management.
- CMake.
- libevdev.
- HIDAPI or native hidraw.
- libusb where necessary.
- CLI11.
- FTXUI for the future TUI.

Do not select C++ merely because it is perceived as closer to the kernel.

Rust, C++, and other userspace languages can access the same Linux kernel interfaces.

## 4.3 Language Decision Process

Begin by inspecting:

- The available development toolchain.
- The actual hardware.
- Required hardware interfaces.
- Existing implementations.
- Necessary native libraries.
- Buildroot compatibility.
- Static linking feasibility.

Prefer Rust unless concrete technical evidence supports a different decision.

Document the final language selection and its justification in an architecture decision record.

Do not implement parallel production versions in multiple languages.

Temporary diagnostic scripts written in Python, Shell, or another suitable language are acceptable during investigation.

The production application must not require Python.

---

# 5. Preferred Rust Technology Stack

Evaluate the following libraries according to actual project requirements.

| Component | Candidate |
|---|---|
| Build system | Cargo |
| Linux input | evdev |
| Virtual input | evdev uinput support |
| Linux system interfaces | rustix or nix |
| Raw HID | Native hidraw or hidapi |
| Direct USB | rusb, only if required |
| Serialization | serde |
| Configuration | toml |
| CLI | clap |
| TUI | ratatui |
| Terminal backend | crossterm |
| Error handling | thiserror or equivalent |
| Logging | tracing or a lightweight alternative |
| IPC | Unix domain sockets |

These libraries are candidates, not mandatory dependencies.

Prefer the smallest practical dependency set.

Do not introduce a large asynchronous runtime unless the architecture genuinely requires one.

Avoid unnecessary background threads.

Keep the application event-driven.

Pin compatible dependency versions and commit the Cargo.lock file.

Document all native library dependencies and their licensing requirements.

---

# 6. Initial Hardware Target

The drawing tablet owned by the project owner is:

- Manufacturer: XP-Pen.
- Model: Deco Pro LW Gen 2.
- Included accessory: Wireless Shortcut Remote.

Expected remote characteristics:

- Remote model: ACK05.
- Ten programmable physical buttons.
- One rotary dial.
- A possible independently accessible center button.
- Wired and wireless connection capabilities.
- Possible hardware-managed operating modes.

The connected USB remote reported the following identifier:

    Vendor ID:  28bd
    Product ID: 0202

The ID alone does not establish full ACK05 compatibility or wireless behavior.

The supplied screenshot of the official XP-Pen application is a functional reference for understanding:

- Physical button arrangement.
- Button assignment.
- Rotary dial configuration.
- Group management.
- Available customization concepts.

Do not assume that every feature visible in the screenshot is exposed directly by the hardware.

Do not reproduce proprietary visual assets.

---

# 7. Phase Zero: Hardware Investigation

Before implementing production device-specific code, investigate the actual Linux computer and connected remote.

## 7.1 System Inspection

Inspect and document:

- Linux distribution.
- Kernel version.
- CPU architecture.
- Installed development tools.
- Rust toolchain.
- Available kernel input interfaces.
- Available HID interfaces.
- uinput availability.
- Device permissions.
- Existing repository structure.
- Existing project documentation.

Determine whether the following kernel capabilities are present:

- CONFIG_INPUT.
- CONFIG_INPUT_EVDEV.
- CONFIG_INPUT_UINPUT.
- CONFIG_HID.
- CONFIG_HIDRAW.
- Relevant USB HID support.
- Relevant Bluetooth HID support.

Do not assume every configuration option is directly readable on the running system.

Record whether each requirement is enabled, unavailable, or unresolved.

## 7.2 Device Discovery

Identify the physical remote and every logical interface associated with it.

Inspect:

- USB vendor ID.
- USB product ID.
- Manufacturer string.
- Product string.
- Device revision.
- USB interface descriptors.
- HID report descriptors.
- HID usage pages.
- HID report IDs.
- Kernel driver bindings.
- Kernel modules.
- Input event nodes.
- Raw HID nodes.
- Relevant sysfs paths.
- udev properties.
- Connection transport.

Use appropriate tools where available:

    lsusb
    lsusb -t
    udevadm
    evtest
    hid-recorder
    hid-decode
    usbhid-dump
    bluetoothctl
    btmon
    dmesg

Inspect relevant filesystem interfaces:

    /proc/bus/input/devices
    /sys/class/input
    /sys/class/hidraw
    /sys/bus/hid/devices
    /sys/bus/usb/devices
    /dev/input
    /dev/hidraw*
    /dev/uinput

Determine whether the remote presents itself as:

- A keyboard.
- A mouse.
- A consumer-control device.
- A tablet pad.
- A vendor-specific HID device.
- A composite device exposing multiple logical interfaces.

Do not assume that a single event node represents the entire physical remote.

Correlate related interfaces using reliable device relationships.

Avoid collecting data from unrelated input devices.

## 7.3 Connection Transports

Investigate each available connection method independently:

- Wired USB.
- Wireless USB receiver.
- Bluetooth.

Determine whether different connection transports expose different:

- Device identifiers.
- HID descriptors.
- Input reports.
- Physical controls.
- Hardware modes.
- Initialization requirements.
- Battery information.
- Reconnection behavior.

Do not assume USB vendor-mode commands are valid over Bluetooth.

Do not assume that support for one transport establishes support for every transport.

Bluetooth pairing may be managed by the host operating system. Afsun does not need to implement its own Bluetooth pairing manager.

---

# 8. Existing Open-Source Research

Before attempting independent protocol reverse engineering, investigate existing open-source implementations and official documentation.

Research targets include:

- Linux kernel input subsystem documentation.
- Linux evdev documentation.
- Linux hidraw documentation.
- Linux uinput documentation.
- XP-Pen ACK05 official product documentation.
- XP-Pen ACK05 official user manual.
- libevdev.
- libwacom.
- hid-tools.
- OpenTabletDriver.
- The Rust evdev library.
- Existing XP-Pen ACK05 userspace implementations.

Investigate the following specific repository:

    RomainGehrig/XPPen-ACK05-driver

Also search for:

    MarSik/kymars-xppen-ack05

Verify repository availability, relevance, supported hardware, and licensing before relying on its implementation.

Investigate whether existing implementations provide information about:

- Vendor-specific device modes.
- Initialization reports.
- Physical button bitmasks.
- Rotary dial reports.
- Center-button identification.
- Input event suppression.
- Direct USB communication.
- Bluetooth communication.
- Device restoration.
- Battery reporting.
- Reconnection.

The existing Python ACK05 implementation reports that vendor mode can expose physical button identities independently of the keyboard shortcuts programmed into the remote.

Treat this as a promising research lead.

Verify it on the actual device.

Do not blindly reproduce third-party architecture.

In particular, do not introduce display-server dependencies merely because an existing implementation uses them.

Respect all licenses and attribution requirements.

Document independently verified observations separately from external research.

---

# 9. Hardware Access Strategy

Evaluate hardware access approaches in the following order.

## 9.1 Standard evdev Backend

First determine whether standard Linux evdev exposes enough information to identify every physical control.

If it does, prefer evdev.

Investigate:

- Input event capabilities.
- Physical key identifiers.
- Press and release events.
- Repeat events.
- Relative movement.
- Wheel events.
- Consumer-control events.
- EVIOCGRAB behavior.

Use exclusive input access only on verified interfaces belonging to the shortcut remote.

Do not grab unrelated keyboards, mice, or tablet interfaces.

## 9.2 Native hidraw Backend

If evdev does not provide sufficient physical control information, investigate hidraw.

Determine whether raw HID reports expose:

- Unique physical button identities.
- Simultaneous button states.
- Dial rotation.
- Center-button events.
- Hardware mode changes.
- Device status.

Implement raw report decoding only after collecting sufficient evidence.

Opening a hidraw device does not automatically suppress kernel-generated input events.

If both hidraw decoding and original event suppression are required, design and test an appropriate mechanism.

## 9.3 Vendor-Specific Userspace Backend

If the device's ordinary HID mode does not expose all physical controls, investigate documented vendor-specific operating modes.

A verified vendor-mode initialization sequence may provide additional hardware capabilities.

Before sending an initialization report:

1. Identify its source.
2. Document its expected effect.
3. Establish hardware compatibility.
4. Determine whether the change is volatile or persistent.
5. Establish a restoration procedure.
6. Obtain approval for the initial active hardware experiment.

Do not send arbitrary or guessed HID reports.

Do not modify firmware or persistent device memory.

If necessary, evaluate native USB communication through libusb or an appropriate Rust library.

## 9.4 Hybrid Backend

If required, combine:

- evdev for ordinary input handling or event suppression.
- hidraw for physical report decoding.
- Direct USB communication for verified initialization.

Ensure that the same physical action is never processed twice.

## 9.5 Custom Kernel Driver

A custom kernel driver is not part of the planned architecture.

Consider one only if every reasonable userspace approach is demonstrably insufficient.

Do not unload shared HID drivers or perform operations that could disable the computer's primary keyboard, mouse, or drawing tablet.

---

# 10. Physical Control Discovery and Calibration

The expected logical controls are:

    K1
    K2
    K3
    K4
    K5
    K6
    K7
    K8
    K9
    K10
    DIAL_PRESS
    DIAL_CW
    DIAL_CCW

The center button may optionally be presented to users as K11 if that naming is appropriate for the verified hardware.

Do not expose unsupported logical controls as functional.

Create an interactive calibration and diagnostic utility.

The utility should guide the project owner through:

1. Pressing and releasing every physical button.
2. Holding every physical button.
3. Repeated button presses.
4. Simultaneous button presses.
5. Rotating the dial clockwise by one step.
6. Rotating the dial counterclockwise by one step.
7. Slow dial rotation.
8. Rapid dial rotation.
9. Pressing the center button.
10. Holding the center button.
11. Pressing buttons while rotating the dial.
12. Testing hardware mode changes.
13. Disconnecting and reconnecting the device.
14. Testing sleep and wake behavior.
15. Repeating the investigation for available connection transports.

Record relevant decoded Linux input events and raw HID reports.

Determine:

- Physical control identity.
- Event type.
- Event code.
- Event value.
- Raw report structure.
- Press behavior.
- Release behavior.
- Hold behavior.
- Repeat behavior.
- Simultaneous control behavior.
- Connection-specific differences.
- Possible duplicate reports.
- Possible hardware-managed mode changes.

Create a hardware capability matrix.

Use the following evidence classifications:

- CONFIRMED.
- PARTIALLY CONFIRMED.
- HYPOTHESIS.
- UNSUPPORTED.
- UNRESOLVED.

Never fabricate hardware observations.

If physical interaction is required, provide a precise test command and tell the project owner which controls to operate.

---

# 11. Native Virtual Input Architecture

The fundamental purpose of Afsun is to convert physical remote events into standard Linux input events.

The intended architecture is:

    Physical Shortcut Remote
                |
                v
       Linux HID Subsystem
                |
          evdev / hidraw
                |
                v
        Hardware Decoder
                |
                v
         Remapping Engine
                |
         Linux uinput API
                |
          +-----+------+
          |            |
    Virtual Keyboard  Virtual Mouse
          |            |
          +-----+------+
                |
       Linux Input Subsystem
                |
      Operating System Consumers

Create virtual input devices using Linux uinput.

Suggested device names:

    Afsun Virtual Keyboard
    Afsun Virtual Mouse

These devices must be independently identifiable.

They must not be rediscovered by Afsun as physical shortcut remotes.

Prevent feedback loops.

Do not implement a virtual USB gadget merely to simulate a local input device. Standard Linux uinput is the intended output mechanism.

---

# 12. Virtual Keyboard

The virtual keyboard is the highest-priority output backend.

It must support:

- Letters.
- Numbers.
- Function keys.
- Navigation keys.
- Modifier keys.
- Single-key actions.
- Keyboard combinations.
- Key press.
- Key release.
- Key holding.
- Repeated key actions.
- Multimedia keys where appropriate.

Example mappings:

    Ctrl+C
    Ctrl+Shift+S
    Alt+Tab
    Super+Enter
    Escape
    Enter
    Tab
    Home
    End
    PageUp
    PageDown
    Up
    Down
    Left
    Right

Use standard Linux input key codes.

Correctly generate event synchronization boundaries.

Track synthetic key state.

Distinguish:

- Physical Linux key codes.
- Layout-dependent characters.
- Terminal escape sequences.
- Application-specific shortcut interpretation.

Afsun must not assume that a keyboard shortcut has identical semantics in every application.

For example, Ctrl+C may interrupt a terminal process rather than copy selected text.

Afsun's responsibility is to generate the configured keyboard events correctly.

---

# 13. Virtual Mouse

The virtual mouse backend must support:

- Left click.
- Right click.
- Middle click.
- Additional mouse buttons.
- Button press.
- Button release.
- Button hold.
- Double click.
- Vertical scrolling.
- Horizontal scrolling.

Mouse dragging and relative pointer movement may be supported as configurable actions when useful.

However, the physical remote does not need to provide pointer coordinates.

Afsun must not implement:

- Absolute pointer positioning.
- Display mapping.
- Tablet coordinate transformation.
- Pointer acceleration tied to a graphical desktop.
- Cursor position queries.

The virtual mouse backend should remain a standard relative Linux input device.

Do not make pointer movement a requirement for ordinary remote operation.

---

# 14. Terminal and SSH Compatibility

Afsun must behave like an ordinary programmable keyboard attached to the Linux computer.

The native keyboard output must work, subject to normal operating system input routing, with:

- Linux virtual consoles.
- Terminal emulators.
- Bash.
- Zsh.
- Fish.
- Vim.
- Neovim.
- Nano.
- Tmux.
- Terminal-based development tools.
- Interactive OpenSSH client sessions.

## 14.1 SSH Behavior

When the physical remote is attached to the local SSH client computer:

    Physical Remote
           |
         Afsun
           |
    Virtual Keyboard
           |
     Local Terminal
           |
       SSH Client
           |
      Remote PTY
           |
    Remote Application

Afsun must not require installation on the remote SSH server for ordinary keyboard actions.

Do not implement an SSH-specific input forwarding protocol.

Standard terminal input propagation is the intended mechanism.

Document the distinction between local hardware events and terminal data transported over SSH.

Not all keyboard combinations can be represented by every terminal protocol.

Mouse events are only available to remote terminal applications when the relevant terminal and application support mouse reporting.

Global shortcuts may be intercepted locally before reaching the terminal.

If the physical remote is connected to a headless server rather than the SSH client computer, its virtual keyboard will not automatically inject input into an arbitrary existing SSH PTY.

Do not attempt to bypass normal input routing or inject arbitrary events into unrelated user sessions.

## 14.2 Keyboard-Based Dial Alternatives

Provide keyboard-based alternatives for environments where mouse scrolling is unavailable.

Examples:

- Up and Down.
- Left and Right.
- PageUp and PageDown.
- Home and End.
- Configurable keyboard combinations.

This allows the dial to remain useful even in a pure terminal environment.

---

# 15. Multi-Function Rotary Dial

The rotary dial is a first-class subsystem within Afsun.

It must not be treated merely as a mouse scroll wheel.

Support independently configurable actions for:

- Clockwise rotation.
- Counterclockwise rotation.
- Center-button press, if verified.
- Center-button release, if verified.
- Center-button hold, if reliably detectable.

## 15.1 Independent Dial Modes

Support an arbitrary number of software-defined dial modes.

Each mode defines independent clockwise and counterclockwise actions.

Example modes:

| Mode | Clockwise | Counterclockwise |
|---|---|---|
| Navigation | Down | Up |
| Cursor | Right | Left |
| Page Navigation | PageDown | PageUp |
| Mouse Scroll | Scroll Down | Scroll Up |
| Horizontal Scroll | Scroll Right | Scroll Left |
| Volume | Volume Up | Volume Down |
| Zoom | Ctrl+Plus | Ctrl+Minus |
| Tab Navigation | Ctrl+Tab | Ctrl+Shift+Tab |
| Custom | User-defined | User-defined |

These are examples, not mandatory default bindings.

The user must be able to:

- Create modes.
- Rename modes.
- Duplicate modes.
- Delete modes.
- Reorder modes.
- Select an active mode.
- Define mode-specific actions.
- Select a default mode.
- Persist the active mode.

## 15.2 Center-Button Behavior

When the hardware exposes an independent center press, its default binding is
`dial.next_mode`. Each physical press advances once through the configured
dial modes in order, wrapping from the last to the first. Holding the button
or releasing it must not advance again. With a single mode, rotation stays
in that mode. Cycling leaves the active button group and all ten keys unchanged.

The center binding belongs to the profile's dial settings and applies across
all dial modes and button groups. An explicit binding replaces the default.
For example, binding the center to `Enter` sends Enter while rotation keeps
its current scroll or zoom actions. Only an explicit switching action changes
the corresponding mode, group, or profile.

Example cycle:

    Navigation
        |
        v
    Mouse Scroll
        |
        v
    Cursor
        |
        v
    Volume
        |
        +------> Navigation

Do not hardcode the center button as a mode switch.

The user may instead assign it:

- A keyboard shortcut.
- A mouse action.
- A multimedia action.
- A group-switching action.
- A profile-switching action.
- A direct dial-mode selection.
- A disabled action.

## 15.3 Advanced Dial Processing

Where meaningful and experimentally supported, implement:

- Sensitivity adjustment.
- Direction inversion.
- Event scaling.
- Acceleration.
- Configurable step behavior.
- Rapid rotation handling.

Ensure that high-speed rotation does not silently lose events or produce unbounded output bursts.

Apply dial direction correction before dispatching the active mode's actions.
The USB remote currently emits zoom shortcuts. Its high-speed reversal
filter is experimental. Keep its tuning independent of ordinary mouse wheels.

For supported mouse wheels, the diagnostic defaults to a 10 ms reversal
window. The user can increase it or set it to zero. See the
[wheel correction procedure](docs/hardware/control-discovery.md#experimental-mouse-wheel-correction)
for the current command-line option and limitations.

---

# 16. Profiles, Groups, and Modes

Afsun must distinguish three separate configuration concepts.

## 16.1 Profile

A profile is a collection of user-defined settings.

It may contain:

- Multiple button groups.
- Multiple dial modes.
- Default group.
- Default dial mode.
- Hardware preferences.
- Action definitions.

Example profiles:

    Personal
    Programming
    Creative Work
    Multimedia

## 16.2 Button Group

A button group defines the actions assigned to the physical buttons.

Examples:

    General
    Development
    Terminal
    Drawing
    Music Production
    Video Editing

Each group must provide independent button mappings.

Do not impose the four-group limitation of the reference software.

Software-managed groups must be arbitrary in number, subject only to reasonable resource limits.

## 16.3 Dial Mode

A dial mode defines the behavior of the rotary dial.

Dial modes must be independently selectable from the active button group.

Changing the dial mode must not automatically change the button group.

Changing the button group must not automatically change the dial mode.

Changing profiles may restore that profile's saved or default group and dial mode.

Example:

    Active Profile: Personal
    Active Button Group: Programming
    Active Dial Mode: Navigation

The user can change the dial to Volume mode while leaving all programming shortcuts unchanged.

## 16.4 Internal Actions

Provide internal remapping actions such as:

    group.next
    group.previous
    group.activate
    profile.next
    profile.previous
    profile.activate
    dial.next_mode
    dial.previous_mode
    dial.activate_mode
    disabled

These actions modify Afsun's internal state rather than emitting external keyboard or mouse events.

---

# 17. Remapping Engine

Implement a reusable remapping engine independent of device-specific hardware protocols.

The engine receives normalized physical events.

A conceptual physical event may contain:

    Device ID
    Control ID
    Event Type
    Event Value
    Timestamp

The engine determines the appropriate configured action based on:

- Active profile.
- Active button group.
- Active dial mode.
- Physical control identity.
- Event type.
- Trigger conditions.
- Current synthetic input state.

## 17.1 Action Types

Support:

- Keyboard key.
- Keyboard shortcut.
- Mouse button.
- Mouse scroll.
- Mouse movement, if implemented.
- Multimedia key.
- Group switching.
- Profile switching.
- Dial mode switching.
- Disabled action.

## 17.2 Trigger Types

Support where appropriate:

- On press.
- On release.
- While held.
- Repeat while held.

Advanced trigger types may include:

- Long press.
- Double press.
- Temporary group activation.
- Temporary dial mode activation.

Do not introduce advanced triggers until basic press and release processing is reliable.

## 17.3 Macro Support

After the core is stable, macros may support:

- Multiple keyboard actions.
- Mouse actions.
- Sequential actions.
- Explicit delays.

The Rust daemon supports [named Bash commands](docs/usage.md#run-a-named-bash-command-from-a-button)
with explicit `--allow-bash` startup. Use `afsun start` for detached operation.
Use `afsun --log` for recent button actions. The top-level `log_limit` setting
defaults to 33.

It must be disabled by default.

Imported profiles must never automatically execute arbitrary commands.

Do not execute user-configured shell commands under elevated service privileges.

---

# 18. Input State Management and Reliability

Correct synthetic input state management is a critical requirement.

Track every synthetic key and mouse button currently held.

Handle:

- Modifier ordering.
- Key release ordering.
- Overlapping shortcuts.
- Simultaneous physical buttons.
- Shared synthetic modifiers.
- Device disconnection.
- Service shutdown.
- Profile switching.
- Group switching.
- Dial mode switching.
- Configuration replacement.
- Invalid input reports.
- Input synchronization loss.

Ensure that releasing one action does not incorrectly release a modifier still required by another active action.

Prevent stuck keys and mouse buttons.

For evdev synchronization loss, implement appropriate state resynchronization.

For raw HID reports, maintain reliable device state and detect transitions correctly.

Release synthetic inputs safely during disconnects and controlled shutdowns.

Investigate and test recovery behavior after unexpected termination.

Provide an emergency mechanism to disable remapping without requiring interaction with the physical remote.

Stopping Afsun should restore ordinary hardware behavior wherever technically possible.

Document any hardware mode that cannot be restored automatically.

---

# 19. Event-Driven Runtime

Afsun is intended to be a lightweight, continuously running local service.

Prefer event-driven processing.

Evaluate:

- epoll.
- Non-blocking file descriptors.
- poll where appropriate.
- netlink or another suitable hotplug mechanism.
- timerfd for scheduled input actions.
- signalfd or appropriate signal handling.
- Unix domain socket communication.

Do not introduce unnecessary polling.

Do not implement busy loops.

Avoid unnecessary asynchronous runtimes.

Avoid dedicating multiple threads to operations that can be handled reliably through a simple event loop.

Keep CPU consumption as low as reasonably possible while the remote is idle.

Correctness and reliability take priority over premature performance optimization.

---

# 20. Background Service

Implement an independent background service using the same Afsun executable.

The service must be responsible for:

- Hardware discovery.
- Hardware connection management.
- Device initialization.
- Physical event processing.
- Hardware report decoding.
- Remapping.
- Virtual device management.
- Profile state.
- Group state.
- Dial state.
- Configuration updates.
- Hotplug.
- Local client communication.

The service must not depend on a terminal window being open.

It must continue operating after the TUI exits.

Support foreground service execution.

Support external service managers without requiring a specific one.

A suggested command is:

    afsun daemon

Optional commands may include:

    afsun start
    afsun stop
    afsun restart
    afsun status
    afsun reload

Define command semantics consistently.

Do not silently enable startup services or install system-wide integrations.

Prevent multiple service instances from competing for exclusive device access.

## 20.1 System Independence

The service must not require:

- systemd.
- A desktop session.
- D-Bus for core remapping.
- NetworkManager.
- A graphical login.

Optional service-manager integration may be provided separately.

Support manual foreground execution on minimal systems.

---

# 21. Local IPC

Use a Unix domain socket for local communication between the service and its management interfaces.

Possible runtime location:

    $XDG_RUNTIME_DIR/afsun/control.sock

Provide a secure fallback for minimal Linux systems where XDG_RUNTIME_DIR is unavailable.

The fallback must not use a predictable, insecure, globally writable socket location.

The IPC interface should support:

- Service status.
- Device information.
- Current mappings.
- Profile management.
- Group management.
- Dial mode management.
- Configuration reload.
- Hardware diagnostic events.
- Live physical control state.
- Calibration requests.
- Controlled service shutdown.

Protect the socket with appropriate filesystem permissions.

Validate peer identity where applicable.

Validate every request.

Do not expose a TCP server.

Do not expose network-accessible input injection.

The protocol should be versioned.

Keep the IPC protocol independent of the TUI implementation.

---

# 22. Configuration System

Use a versioned, human-readable TOML configuration format.

Follow the XDG Base Directory Specification.

Suggested paths:

    $XDG_CONFIG_HOME/afsun/config.toml
    $XDG_DATA_HOME/afsun/
    $XDG_STATE_HOME/afsun/
    $XDG_RUNTIME_DIR/afsun/

Provide appropriate fallback behavior.

For example:

    ~/.config/afsun/config.toml

Configuration should support:

- Configuration schema version.
- Device selection.
- Profiles.
- Button groups.
- Dial modes.
- Action definitions.
- Active profile.
- Active group.
- Active dial mode.
- Repeat preferences.
- Dial sensitivity.
- Optional logging preferences.
- Future TUI theme preferences.

## 22.1 Example Configuration

The complete schema example is in [packaging/config.toml](packaging/config.toml).
The following minimal profile binds the center to Enter while retaining
scrolling. Omit `center` to restore the default `dial.next_mode` behavior.
The simulator accepts `DIAL_PRESS` while the hardware binding remains unverified.

```toml
version = 1
active_profile = "personal"
wheel_reversal_ms = 10

[[profiles]]
name = "personal"
group = "navigation"
mode = "scroll"
center = "Enter"

[[profiles.groups]]
name = "navigation"
[profiles.groups.buttons]
K1 = "Home"
K2 = "End"

[[profiles.modes]]
name = "scroll"
clockwise = "Mouse.ScrollDown"
counterclockwise = "Mouse.ScrollUp"
```

## 22.2 Configuration Reliability

Implement:

- Schema validation.
- Action validation.
- Meaningful error messages.
- Atomic writes.
- Backup and restoration.
- Import and export.
- Configuration migration.
- Default configuration generation.
- Live reload.

If an updated configuration is invalid, retain the last valid configuration.

Do not interrupt normal remapping because of a malformed configuration file.

Ordinary configuration changes must not require restarting the service.

Host-side configuration is the default.

Persistent onboard hardware configuration is a separate optional research topic.

---

# 23. Command-Line Interface

Use the executable name:

    afsun

The CLI must work independently of the interactive TUI.

Provide useful help messages, meaningful exit codes, shell completions, and machine-readable output where appropriate.

## 23.1 Hardware Commands

    afsun detect
    afsun devices
    afsun inspect
    afsun monitor
    afsun calibrate
    afsun capabilities
    afsun doctor

## 23.2 Service Commands

    afsun daemon
    afsun start
    afsun stop
    afsun restart
    afsun status
    afsun reload

## 23.3 Binding Commands

    afsun bind K1 "F13"
    afsun bind K2 "Escape"
    afsun bind K3 "Mouse.LeftClick"
    afsun bind DIAL_PRESS "dial.next_mode"
    afsun unbind K1

## 23.4 Profile Commands

    afsun profiles list
    afsun profiles create personal
    afsun profiles activate personal
    afsun profiles rename personal work
    afsun profiles delete work

## 23.5 Group Commands

    afsun groups list
    afsun groups create programming
    afsun groups activate programming
    afsun groups next
    afsun groups previous

## 23.6 Dial Commands

    afsun dial modes
    afsun dial create navigation
    afsun dial activate navigation
    afsun dial next
    afsun dial previous
    afsun dial bind navigation clockwise Down
    afsun dial bind navigation counterclockwise Up

## 23.7 Configuration Commands

    afsun config show
    afsun config validate
    afsun config reload
    afsun config export
    afsun config import
    afsun config reset

## 23.8 General Commands

    afsun --help
    afsun --version
    afsun status --json

These commands define the intended interface, not a mandatory final grammar.

Refine the command structure where necessary.

Document the final command interface.

Do not require the service to be running for offline configuration validation.

Hardware diagnostics must coordinate with an active remapping service rather than competing for exclusive hardware access.

---

# 24. Interactive Terminal User Interface

The interactive TUI must be implemented after the native input engine has been experimentally validated.

For the Rust TUI, prefer Ratatui and Crossterm.

If C++ is selected, evaluate FTXUI.

The TUI must remain an optional management layer.

It must not directly own the physical hardware while the background service is active.

It should communicate with the same service used by the CLI.

Running:

    afsun

in an interactive terminal should eventually open the TUI.

Running:

    afsun tui

should explicitly open it.

Before the TUI exists, running the application without arguments may display CLI help or status.

## 24.1 Design Requirements

The TUI should feel like a modern hardware configuration application implemented entirely inside a terminal.

Prioritize:

- Professional visual design.
- Clear information hierarchy.
- Consistent spacing.
- Meaningful color usage.
- Rounded borders where supported.
- Responsive layouts.
- Contextual keyboard hints.
- Clear error messages.
- Intuitive navigation.
- Low resource consumption.

Support:

- Full keyboard navigation.
- Terminal mouse interaction where available.
- Terminal resizing.
- True-color terminals.
- Reduced-color terminals.
- Monochrome fallback.
- Unicode fallback.
- Light and dark themes.
- Compact layouts.
- SSH terminal operation.
- Ordinary Linux virtual console operation where practical.

Do not require:

- Nerd Fonts.
- Sixel.
- Kitty graphics.
- Terminal image protocols.
- A graphical terminal emulator.

## 24.2 Dashboard

The main dashboard should display:

- Afsun name and version.
- Connected hardware model.
- Connection transport.
- Hardware status.
- Active profile.
- Active button group.
- Active dial mode.
- Physical button representation.
- Rotary dial representation.
- Current mappings.
- Configuration status.
- Contextual help.

Battery information should be displayed only if experimentally verified and available.

The physical remote representation should follow the actual physical layout shown in the supplied reference image.

## 24.3 Conceptual Dashboard

    ╭──────────────────────────────────────────────────────────╮
    │  A F S U N                                      v0.1.0  │
    │  Your hardware. Your rules.                             │
    │                                                          │
    │  Device: XP-Pen ACK05           Connected: Yes           │
    │  Profile: Personal             Transport: USB           │
    ├──────────────────────────────────────────────────────────┤
    │                                                          │
    │  Button Group                                            │
    │  [Terminal]   Programming   Drawing   Multimedia         │
    │                                                          │
    │  Dial Mode                                               │
    │  [Navigation]   Scroll   Cursor   Volume                  │
    │                                                          │
    │   ╭───────────╮     ╭──────╮ ╭──────╮ ╭──────╮           │
    │   │  CW Down  │     │  K1  │ │  K2  │ │  K3  │           │
    │   │           │     │Ctrl+C│ │ Esc  │ │Enter │           │
    │   │   Mode    │     ╰──────╯ ╰──────╯ ╰──────╯           │
    │   │   Next    │                                         │
    │   │           │     ╭──────╮ ╭──────╮ ╭──────╮           │
    │   │  CCW Up   │     │  K4  │ │  K5  │ │  K6  │           │
    │   ╰───────────╯     ╰──────╯ ╰──────╯ ╰──────╯           │
    │                                                          │
    │                    K7     K8     K9     K10              │
    │                                                          │
    ├──────────────────────────────────────────────────────────┤
    │  Navigate    Enter Edit    Tab Switch    ? Help          │
    ╰──────────────────────────────────────────────────────────╯

This is a conceptual interface, not the final physical layout.

## 24.4 Live Hardware Feedback

When a physical button is pressed, highlight its corresponding control.

When the dial is rotated, display its direction.

Display the active dial mode immediately after a mode change.

Allow users to select a control by pressing its physical button while an explicit control-selection mode is active.

During calibration or control selection, prevent unintended shortcut execution.

Restore ordinary remapping behavior when leaving that mode.

## 24.5 Shortcut Editor

Support categories including:

- Keyboard.
- Mouse.
- Scroll.
- Multimedia.
- Group.
- Profile.
- Dial mode.
- Disabled.

Allow users to manually specify keyboard shortcuts.

Optionally support recording shortcuts from terminal input.

Do not assume every terminal can report every key combination.

Always provide a manual editor as a fallback.

Never monitor unrelated keyboard input globally.

## 24.6 TUI Screens

Eventually implement:

- Dashboard.
- Shortcut Editor.
- Profiles.
- Button Groups.
- Dial Modes.
- Device Information.
- Diagnostics.
- Settings.
- Help.

Do not expose unfinished features as functional.

---

# 25. Hardware Hotplug and Reconnection

Automatically detect supported remote connections and disconnections.

Handle:

- USB connection.
- USB disconnection.
- Wireless receiver removal.
- Wireless receiver reconnection.
- Bluetooth disconnection.
- Bluetooth reconnection.
- Device sleep.
- Device wake.
- Device node changes.
- Device initialization failures.

Do not rely on fixed device paths such as:

    /dev/input/event7

Device node numbers can change after reconnection.

Identify devices through verified hardware properties and interface relationships.

Retain the active configuration across reconnections.

Release any outstanding synthetic input state when a device disconnects.

If hardware initialization fails, do not leave the remote permanently unusable.

Provide meaningful diagnostic output.

Where multiple supported devices are connected, do not arbitrarily select or grab the wrong device.

---

# 26. Permissions and Security

Implement a least-privilege permission model.

Investigate narrow, device-specific udev rules or equivalent mechanisms supported by the host system.

Do not:

- Apply globally permissive chmod 666 rules.
- Grant unrestricted access to every input device.
- Add broad input-group permissions without explaining their implications.
- Run the TUI as root.
- Silently install privileged services.
- Silently change hardware permissions.
- Capture unrelated keyboard input.
- Modify persistent hardware state without approval.

Access to /dev/uinput can permit synthetic system-wide input.

Document the security implications.

Restrict access to the narrowest practical service boundary.

If a privileged service or helper is required, ensure that:

- Its responsibilities are minimal.
- Its IPC is authenticated appropriately.
- Untrusted configuration cannot execute privileged commands.
- Ordinary management interfaces run without elevated privileges.

Do not modify shared kernel driver bindings without verifying the affected device interfaces.

The drawing tablet, stylus, primary mouse, and primary keyboard must remain unaffected.

---

# 27. Optional Hardware Capability Research

After reliable host-side remapping is complete, investigate optional hardware-specific capabilities.

Possible research targets:

- Battery level.
- Charging state.
- Firmware version.
- Hardware mode.
- LED indicators.
- Onboard shortcut assignments.
- Onboard group selection.
- Persistent device configuration.

These are not confirmed capabilities.

Follow a read-only-first approach.

Do not send undocumented configuration reports merely to observe what happens.

Do not flash firmware.

Do not modify persistent device memory without a verified protocol, recovery procedure, and separate explicit approval.

The core Afsun application must remain fully usable even if none of these optional capabilities can be implemented.

---

# 28. Repository Architecture

Prefer a simple, maintainable Rust repository structure.

Suggested initial layout:

    afsun/
    ├── Cargo.toml
    ├── Cargo.lock
    ├── README.md
    ├── AGENTS.md
    ├── LICENSE
    ├── Makefile
    │
    ├── src/
    │   ├── main.rs
    │   ├── lib.rs
    │   │
    │   ├── hardware/
    │   │   ├── discovery/
    │   │   ├── evdev/
    │   │   ├── hidraw/
    │   │   ├── usb/
    │   │   └── devices/
    │   │       └── ack05/
    │   │
    │   ├── input/
    │   ├── output/
    │   │   └── uinput/
    │   │
    │   ├── engine/
    │   ├── actions/
    │   ├── profiles/
    │   ├── groups/
    │   ├── dial/
    │   ├── config/
    │   ├── daemon/
    │   ├── ipc/
    │   ├── cli/
    │   └── tui/
    │
    ├── tests/
    │   ├── fixtures/
    │   ├── integration/
    │   └── hardware/
    │
    ├── tools/
    ├── scripts/
    ├── packaging/
    │   ├── udev/
    │   └── services/
    │
    └── docs/
        ├── hardware/
        ├── architecture/
        ├── development/
        ├── configuration/
        └── testing/

Adapt this structure to the implementation.

Do not create empty modules merely to match the proposed directory tree.

Avoid premature abstraction.

Begin with the smallest architecture that properly separates:

- Hardware transport.
- Device-specific decoding.
- Normalized input events.
- Remapping.
- Virtual output.
- Configuration.
- Service management.
- Presentation.

The remapping engine must be testable without physical hardware.

The hardware backend must not depend on TUI libraries.

---

# 29. Automated Testing

Implement comprehensive automated tests.

## 29.1 Hardware Decoder Tests

Test:

- Valid HID reports.
- Invalid HID reports.
- Truncated reports.
- Unknown report identifiers.
- Physical button identification.
- Button transitions.
- Simultaneous button states.
- Dial direction.
- Rapid dial movement.
- Duplicate reports.
- Connection-specific report formats.

Use recorded hardware reports as fixtures.

Do not invent hardware fixtures and present them as real captures.

Synthetic fixtures must be clearly identified.

## 29.2 Engine Tests

Test:

- Shortcut parsing.
- Modifier ordering.
- Press behavior.
- Release behavior.
- Hold behavior.
- Repeat behavior.
- Simultaneous mappings.
- Shared modifier state.
- Group switching.
- Profile switching.
- Dial mode switching.
- Disabled actions.
- Invalid actions.
- Configuration replacement.
- Synthetic key cleanup.

## 29.3 Configuration Tests

Test:

- TOML parsing.
- Schema validation.
- Action validation.
- Configuration migration.
- Import and export.
- Invalid configuration recovery.
- Atomic writes.
- Persistence of active state.

## 29.4 Runtime Tests

Test:

- Device reconnection.
- Device disappearance.
- Initialization failure.
- Duplicate event prevention.
- Virtual device feedback prevention.
- Service termination.
- Unexpected input failures.
- IPC request validation.
- Unauthorized IPC access.
- Multiple service instances.
- Event synchronization loss.

## 29.5 TUI Tests

After the TUI is implemented, test:

- Keyboard navigation.
- Group management.
- Dial mode management.
- Shortcut editing.
- Terminal resizing.
- Small terminal layouts.
- Theme rendering.
- Monochrome behavior.
- Invalid service state handling.

Use mock hardware and mock output backends.

Automated tests must be executable without the physical remote connected.

---

# 30. Physical Hardware Validation

Automated tests do not establish physical hardware compatibility.

Conduct hardware-in-the-loop tests using the actual connected remote.

Verify:

1. Every accessible physical button.
2. Clockwise dial rotation.
3. Counterclockwise dial rotation.
4. Center-button behavior.
5. Custom keyboard output.
6. Custom mouse output.
7. Independent dial mode switching.
8. Independent button group switching.
9. Profile switching.
10. Original event suppression.
11. Device reconnection.
12. Safe service shutdown.
13. Restoration of ordinary hardware behavior.
14. Operation without a graphical session.
15. Operation within a local terminal.
16. Operation within an interactive SSH session.
17. Supported connection transports.

Use non-destructive test bindings during early hardware validation.

Avoid accidentally sending destructive shortcuts to active applications.

Report automated test results and physical hardware results separately.

Do not claim compatibility with an environment that has not been tested.

Classify untested environments as unverified.

---

# 31. Performance Requirements

Afsun should be lightweight enough to operate continuously on minimal Linux systems.

Measure actual performance.

Collect:

- Executable size.
- Resident memory consumption.
- Idle CPU consumption.
- Active CPU consumption.
- Input-to-output latency.
- Dial event throughput.
- Reconnection behavior.
- Configuration reload behavior.
- Service startup behavior.
- TUI rendering responsiveness.

Where useful, report latency percentiles:

    p50
    p95
    p99

Document the measurement methodology.

Distinguish:

- Hardware transport latency.
- Userspace decoding latency.
- Remapping latency.
- Virtual input emission latency.
- Application-level observed latency.

Do not claim zero latency.

Do not assume that Rust or C++ automatically guarantees superior performance.

Measure first.

Avoid unnecessary optimization until actual bottlenecks are identified.

---

# 32. Build and Distribution

The primary distribution format should be a standalone Linux executable.

For Rust, support:

    cargo build
    cargo build --release
    cargo test
    cargo fmt
    cargo clippy

Provide convenient Makefile targets where useful.

Suggested targets:

    make build
    make release
    make test
    make lint
    make check
    make install
    make uninstall

Prefer a statically linked executable wherever technically practical.

If dynamic linking is necessary, document:

- Required shared libraries.
- Minimum runtime requirements.
- Linking rationale.
- Packaging implications.

Do not claim that a binary is standalone without inspecting its actual runtime dependencies.

Support reproducible, locked dependency builds where practical.

Prepare for:

- x86_64 Linux.
- aarch64 Linux.
- Future Buildroot integration.

Do not claim support for architectures that have not been built and tested.

Optional future packaging may include:

- Release archives.
- Debian packages.
- Buildroot packages.
- Other Linux package formats.

---

# 33. Continuous Integration

Prepare a GitHub Actions workflow after the core implementation is established.

For Rust, include appropriate checks such as:

- Formatting.
- Clippy.
- Unit tests.
- Integration tests.
- Release builds.
- Dependency security auditing where practical.
- License checks where practical.
- Cross-compilation checks.

Use mock hardware for hosted CI runners.

Physical hardware tests must be reported separately and must not be simulated as successful CI hardware validation.

Release artifacts should include:

- Executable.
- Configuration example.
- Installation instructions.
- License information.
- Checksums where appropriate.

Keep CI proportionate to the maturity of the project.

---

# 34. RaviOS Compatibility

Afsun is an independent open-source Linux project.

It must not depend on RaviOS.

However, Afsun should remain compatible with the architectural philosophy of RaviOS.

Requirements include:

- Native Linux userspace operation.
- Minimal external dependencies.
- No mandatory systemd.
- No mandatory graphical stack.
- No mandatory desktop environment.
- Offline operation.
- Standalone executable distribution.
- Buildroot compatibility.
- Cross-compilation capability.
- Local configuration.
- Independent background operation.

The hardware service and virtual input backend should run on the Linux host where the physical input device and kernel input interfaces are available.

Do not require a Docker container for Afsun.

Future integration with ravios-settings may use:

- The Afsun CLI.
- Machine-readable JSON output.
- The local Unix socket.
- The documented IPC protocol.

The RaviOS settings integration must not require rewriting:

- The hardware transport layer.
- Device-specific decoders.
- The remapping engine.
- The virtual input backend.

Treat RaviOS integration as an optional future management integration.

---

# 35. Documentation Requirements

Create and maintain documentation throughout development.

Suggested documents:

    README.md
    AGENTS.md
    docs/hardware-investigation.md
    docs/hardware-capabilities.md
    docs/hid-protocol.md
    docs/architecture.md
    docs/development/workflow.md
    docs/configuration.md
    docs/cli.md
    docs/tui-design.md
    docs/security.md
    docs/testing.md
    docs/installation.md
    docs/performance.md
    docs/buildroot.md
    docs/roadmap.md

Use architecture decision records for significant technical decisions.

Suggested records:

    docs/architecture/adr-0001-language-selection.md
    docs/architecture/adr-0002-hardware-backend.md
    docs/architecture/adr-0003-virtual-input.md
    docs/architecture/adr-0004-event-processing.md
    docs/architecture/adr-0005-service-permissions.md
    docs/architecture/adr-0006-ipc.md
    docs/architecture/adr-0007-configuration.md

The hardware investigation documentation must contain:

- Actual observations.
- Relevant command outputs.
- Verified identifiers.
- Device interface relationships.
- Hardware capability matrices.
- Connection-specific behavior.
- Protocol findings.
- Known limitations.

Clearly distinguish:

- Verified observations.
- Third-party documentation.
- Engineering assumptions.
- Hypotheses.
- Unresolved questions.

Do not publish unnecessary hardware serial numbers, Bluetooth addresses, or unrelated input data.

---

# 36. Development Workflow

Before modifying an existing repository, inspect:

- Git status.
- Existing branches.
- Existing files.
- Existing documentation.
- Existing development instructions.
- Existing uncommitted changes.

Do not overwrite unrelated user work.

Develop incrementally.

Keep changes focused and reviewable.

Avoid implementing unrelated features.

Do not prematurely optimize.

Do not silently introduce major architectural changes.

Create or update AGENTS.md to preserve the approved project architecture and development constraints.

Use meaningful commit messages.

Do not push changes, publish packages, or create public releases without explicit authorization.

---

# 37. Development Milestones

## Milestone 0 — Hardware Investigation

Deliver:

- Verified device identity.
- Kernel driver information.
- Associated device nodes.
- HID report descriptors.
- Connection transport information.
- Permission analysis.
- Existing implementation research.
- Initial capability matrix.

No production TUI is required.

## Milestone 1 — Diagnostic Utility

Deliver:

- Remote-specific event monitoring.
- Interactive calibration.
- Raw report capture where available.
- Physical control identification.
- Repeatable diagnostic procedures.

## Milestone 2 — Hardware Backend

Deliver:

- Verified hardware communication.
- Device-specific event decoding.
- Normalized physical events.
- Reliable physical control identification.
- Verified dial behavior.
- Verified center-button behavior where available.

## Milestone 3 — Virtual Keyboard Proof of Concept

Deliver:

- A working Linux uinput virtual keyboard.
- At least one customized physical button mapping.
- Correct press and release behavior.
- Verified original event suppression.
- Successful operation in a local terminal.
- Successful operation in a Linux virtual console.
- Successful ordinary keyboard propagation through an interactive SSH session.

This milestone is a critical architectural validation point.

## Milestone 4 — Virtual Mouse

Deliver:

- Virtual mouse output.
- Mouse button mappings.
- Vertical scrolling.
- Horizontal scrolling.
- Reliable synthetic mouse state.
- Feedback-loop prevention.

## Milestone 5 — Multi-Function Dial Engine

Deliver:

- Clockwise action mapping.
- Counterclockwise action mapping.
- Independent dial modes.
- Configurable center-button mode switching where supported.
- Keyboard-based navigation modes.
- Mouse scrolling modes.

## Milestone 6 — Core Remapping Engine

Deliver:

- Complete verified physical button mapping.
- Shortcut groups.
- Profiles.
- Independent dial modes.
- Persistent TOML configuration.
- Configuration validation.
- Reliable state management.

At this milestone, Afsun should already be useful without a TUI.

## Milestone 7 — Background Service and CLI

Deliver:

- Independent background operation.
- Device hotplug.
- Local IPC.
- Complete basic CLI.
- Live configuration reload.
- Secure permission model.
- Safe shutdown.

## Milestone 8 — Terminal User Interface

Deliver:

- Polished terminal dashboard.
- Physical remote representation.
- Shortcut editor.
- Group manager.
- Profile manager.
- Dial mode manager.
- Diagnostics.
- Live physical control visualization.

Use the selected native terminal framework.

## Milestone 9 — Stabilization

Deliver:

- Comprehensive automated tests.
- Physical hardware test reports.
- Performance measurements.
- Runtime dependency analysis.
- Packaging.
- Installation documentation.
- Known limitation documentation.

## Milestone 10 — Future Extensions

Potential work:

- Additional hardware backends.
- Additional connection transports.
- Optional battery information.
- Verified hardware-specific features.
- Buildroot package.
- RaviOS management integration.

These extensions must not delay the initial working release unnecessarily.

---

# 38. Definition of Done

Afsun v0.1.0 should be considered successful when:

1. The actual physical shortcut remote is correctly identified.
2. All accessible physical controls are identified.
3. Unsupported or unresolved controls are explicitly documented.
4. Physical buttons can generate customized keyboard events.
5. The rotary dial can generate customized keyboard and mouse events.
6. Independent software-managed dial modes are supported.
7. Center-button mode switching works if the hardware exposes the required control.
8. Multiple shortcut groups are supported.
9. Multiple profiles are supported.
10. Configuration persists across application restarts.
11. Configuration changes can be applied without restarting the service.
12. Original hardware events do not interfere with remapped events.
13. Synthetic keys and mouse buttons are released correctly.
14. The service handles device disconnection and reconnection.
15. The primary mouse, keyboard, tablet, and stylus remain unaffected.
16. Afsun operates without proprietary XP-Pen software.
17. Afsun operates without X11 or Wayland.
18. Afsun operates without a graphical desktop session.
19. Afsun operates without mandatory systemd.
20. The virtual keyboard works in a Linux virtual console.
21. Ordinary keyboard actions work in an interactive SSH session from the local computer.
22. The CLI provides complete basic management.
23. The TUI provides intuitive configuration without owning the physical hardware.
24. The production implementation is distributed as a standalone executable wherever technically practical.
25. Automated test results are documented.
26. Physical hardware test results are documented.
27. Runtime dependencies are documented.
28. Known security implications are documented.
29. Performance characteristics are measured.
30. All significant limitations are reported honestly.

Do not mark an acceptance criterion as completed unless supporting evidence exists.

---

# 39. Development Reporting Format

At the end of each milestone, produce a concise report containing:

## Summary

What was investigated or implemented.

## Confirmed Findings

Experimentally verified technical findings.

## Unresolved Questions

Remaining unknowns and unsupported assumptions.

## Architectural Decisions

Important decisions and their justifications.

## Files

Files created, modified, or removed.

## Tests

Commands executed and their results.

## Hardware Validation

Experiments conducted against the actual physical device.

## Performance

Measurements collected, if applicable.

## Known Limitations

Current technical limitations and security considerations.

## Next Action

The next concrete development step.

Use evidence classifications consistently.

Do not report hypothetical functionality as implemented.

Do not report a simulated test as a successful physical hardware test.

---

# 40. Immediate Instructions for Codex

Begin development now.

You are expected to investigate the actual hardware and implement the application, not merely produce a theoretical development plan.

Perform the following initial steps:

1. Inspect the existing repository and development environment.
2. Inspect the Linux system and kernel input capabilities.
3. Identify the physical XP-Pen shortcut remote supplied with the Deco Pro LW Gen 2.
4. Correlate all hardware input and HID interfaces.
5. Determine the current kernel driver and device permissions.
6. Inspect the HID report descriptors.
7. Investigate existing open-source ACK05 implementations.
8. Determine whether standard evdev exposes every required physical control.
9. Determine whether hidraw or a vendor-specific userspace backend is necessary.
10. Create the initial hardware investigation documentation.
11. Create a safe diagnostic utility.
12. Perform interactive physical control discovery with the project owner.
13. Establish a reliable physical control mapping.
14. Select and document the production implementation language, preferring Rust.
15. Implement the native virtual keyboard proof of concept.
16. Validate ordinary keyboard behavior in a local terminal, Linux virtual console, and interactive SSH session.
17. Proceed incrementally through the remaining development milestones.

Do not begin with decorative TUI development.

Do not begin with graphical desktop integration.

Do not introduce unnecessary infrastructure.

Do not assume that the manufacturer's proprietary driver is required.

Do not fabricate hardware observations.

Do not send arbitrary hardware commands.

Do not perform destructive or persistent hardware modifications.

Do not silently change system-wide permissions.

When privileged operations or physical interaction are necessary, explain the exact requirement and request the appropriate participation or approval.

When blocked, document the blocker, its supporting evidence, and the next actionable step.

The first major objective is to demonstrate that the physical XP-Pen shortcut remote can behave as a fully programmable native Linux virtual keyboard with a configurable multi-function rotary dial.

Once this foundation is reliable, build the complete Afsun application around it.

---

# Final Architectural Statement

Afsun is not a graphical application.

Afsun is not a proprietary driver replacement that depends on a desktop environment.

Afsun is not a terminal-specific keyboard emulator.

Afsun is a native Linux userspace input remapping engine that transforms physical hardware controls into standard Linux input events.

Its terminal interface is only a management layer.

Its functionality must remain independent of the graphical stack, the terminal application, the desktop environment, and the operating system distribution wherever the required native Linux interfaces are available.

The initial supported device is the XP-Pen shortcut remote.

The long-term architecture must remain open to additional programmable hardware.

**Afsun — Your hardware. Your rules.**
