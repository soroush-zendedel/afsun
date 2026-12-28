# Afsun — Stage 7 Physical Validation and Development Report

**Date:** 2026-12-24 (Asia/Tehran)
**Project owner and physical tester:** project owner
**Project:** Afsun — Universal Linux Input Remapper
**Milestone:** Stage 7 — Unified Per-Device Configuration
**Status:** PASS — owner-reported physical validation complete for the tested hardware and procedures
**Next milestone:** Interactive Binding Wizard

---

## 1. Executive summary

Afsun has progressed from a specialized XP-Pen shortcut remote remapper into a unified input-device management system capable of handling wired keyboards, wired mice, receiver-bound wireless keyboard and mouse functions, and a native Bluetooth shortcut remote.

Stage 7 establishes independent settings and bindings for each managed device while allowing all devices to share a single profile. The owner completed the physical validation procedure and reported that all tests worked correctly. In the supplied terminal transcript, five devices are simultaneously active under the `personal` profile, device-specific settings are applied immediately, and saved bindings survive a daemon restart.

The most significant outcome is that the owner can now choose how each input device behaves without accepting the manufacturer's fixed behavior or duplicating entire profiles. The owner described this milestone as the first time they felt their computer peripherals worked exactly as they wanted.

**Acceptance decision:** Stage 7 is accepted for the tested configuration. The project is ready to proceed to the Interactive Binding Wizard.

### Evidence classification

- **CLI evidence:** the original terminal transcript is reproduced in Appendix A.
- **Physical evidence:** the project owner's explicit confirmation that the entire Stage 7 test procedure succeeded.
- **Automated evidence:** the Codex implementation report supplied immediately before the Stage 7 physical tests.
- **Historical evidence:** earlier development and physical testing reports provided during Stages 1–6.

The physical outcomes of typing, scrolling, pointer movement and other desktop interactions are owner-reported; CLI acknowledgements alone do not prove that the desktop received the intended output. This report does not claim independent instrumentation, latency benchmarking or exhaustive compatibility with all Linux input devices.

## 2. Test environment

| Item | Environment |
|---|---|
| Host | Ubuntu Linux |
| Development checkout | `~/afsun` |
| Implementation | Rust |
| Installed executable | `~/.local/bin/afsun` |
| Configuration | `~/.config/afsun/config.toml` |
| Configuration schema | Version 1 |
| Active profile | `personal` |
| Runtime mode | Live managed daemon |
| Hardware access during tests | Existing temporary elevated workflow using explicit `AFSUN_CONFIG` |
| Command execution authorization | Bash actions disabled (`bash=false`) |
| Test backup | `~/.config/afsun/config.toml.stage7-backup` |

The commands `make install`, `a start` and `a status` were executed using the newly built release executable. The test backup was created before configuration edits.

### 2.1 Hardware under management

| Device | Transport | VID:PID | Identity policy | Driver | Stage 7 runtime |
|---|---|---|---|---|---|
| Chicony HP Business Slim Keyboard | Wired USB | `03f0:334a` | Location | `usb-keyboard` | Active |
| PixArt HP USB Optical Mouse | Wired USB | `03f0:094a` | Location | `usb-mouse` | Active |
| MOSART keyboard function | USB wireless receiver | `062a:4101` | Location + receiver function | `usb-keyboard` | Active |
| MOSART mouse function | USB wireless receiver | `062a:4101` | Location + receiver function | `usb-mouse` | Active |
| XP-Pen / HANVON UGEE Shortcut Remote | Native Bluetooth | `28bd:0202` | Bluetooth | `bluetooth-28bd-0202` | Active |
| Same model shortcut remote, USB enrollment | Wired USB | `28bd:0202` | Location | `usb-28bd-0202` | Saved, disconnected |

**Five active sessions and six saved enrollments.** The USB and Bluetooth entries for the shortcut remote are separate connection identities, not six simultaneously connected physical peripherals. The remote cannot use both transports at once in the owner's setup.

The MOSART receiver exposes independently manageable keyboard and mouse streams. Its identity does not uniquely identify individual paired wireless units. The over-the-air protocol of this 2.4 GHz receiver has not been established as Bluetooth.

### 2.2 Device identifiers used in the test

The following IDs are copied from the terminal transcript. They are specific to this machine and its enrolled connections, not universal hardware identifiers.

```bash
hp_kbd="<DEVICE_ID_1>"
hp_mouse="<DEVICE_ID_2>"
mosart_kbd="<MOSART_KEYBOARD_ID>"
mosart_mouse="<MOSART_MOUSE_ID>"
bt="<BLUETOOTH_DEVICE_ID>"
usb_remote="<USB_REMOTE_ID>"
```

## 3. Development history and milestone context

| Stage | Achievement | Evidence / status |
|---|---|---|
| 1 — Shared device architecture | Common inventory, normalized capabilities, stable identity candidates and driver/session interfaces | 53 automated tests passed |
| 2 — Remote migration | Existing USB remote integrated with shared architecture; differential replay of 590,592 reports with zero mismatches | 59 automated tests passed; owner-reported physical regression passed |
| 3 — Persistent device management | Enrollment, independent lifecycle, serial and explicitly authorized location matching | 70 automated tests passed after refinement; owner-reported physical validation passed |
| 4 — Generic USB keyboards | Native passthrough, key repeat, remapping and independent device operation | 78 automated tests passed; HP keyboard physically validated |
| 5 — Generic USB mice | Relative pointer passthrough, buttons, wheels and reversal filtering | 91 automated tests passed; HP mouse physically validated |
| 6 — Wireless and Bluetooth | Separate MOSART receiver functions, Bluetooth remote using the shared decoder, live configuration stabilization and ownership-preserving saves | 116 automated tests at the Bluetooth integration checkpoint; subsequent stabilization checks passed; five-device owner-reported physical validation completed with one reconnect observation |
| 7 — Unified per-device configuration | Shared profiles with independent selections, bindings and filter overrides | 127 automated tests reported; physical validation accepted in this report |

These counts are recorded milestone results, not a cumulative count of unique tests. Stage 7 is the latest automated baseline reported by Codex.

## 4. Stage 7 implementation and configuration semantics

Configuration remains at version 1. Optional per-device `group`, `dial` and `bindings` settings extend existing managed-device entries without an obligatory migration. Existing configuration files continue to inherit their profile settings and loading them does not implicitly enroll or enable new devices.

Resolution is per setting:

1. Device-specific override.
2. Shared profile or shared configuration value, as applicable.
3. Application default.

A device-specific binding must not alter another device that uses the same profile. An explicit `disabled` binding suppresses the control; `unbind` removes the override, allowing the inherited behavior to return. Native passthrough remains the behavior of controls with no explicit or inherited binding where supported by the driver.

The Stage 7 evaluator exercised existing live sessions rather than simply saving TOML. According to the implementation report, live changes update the relevant session without unnecessary recreation, preserve unrelated devices and held-output ownership, and reset the relevant filter state when the effective filter changes.

### Commands introduced or refined

```bash
afsun devices profile ID personal
afsun devices group ID navigation
afsun devices dial ID scroll
afsun devices reversal-ms ID 200
afsun devices reversal-ms ID inherit
afsun devices bind ID KEY_A KEY_B
afsun devices disable-binding ID KEY_A
afsun devices unbind ID KEY_A
```

Global profile/group/dial activation is guarded in a live managed daemon when it cannot identify which device is intended. Device-targeted operations are the explicit way to change one device without affecting others.

## 5. Physical test record (Stage 7)

All test groups below were reported successful by the owner. The supplied transcript records commands, saved settings, runtime states and the configuration snapshot. Desktop outcomes are based on the owner's physical confirmation.

| ID | Test | Expected and observed result | Verdict |
|---|---|---|---|
| T01 | Install and start | Release build installed; five active devices reported, disconnected USB enrollment retained | PASS |
| T02 | Independent keyboard bindings | HP A → B, MOSART A → Z, both using the same profile; unrelated keys remain functional | PASS |
| T03 | Disable one physical control | Explicitly disable HP A; MOSART unaffected; remove override to restore inherited behavior | PASS |
| T04 | Independent mouse button bindings | HP middle button → Space; MOSART middle button → X; normal pointer and other controls remain functional | PASS |
| T05 | Independent wheel bindings | HP WHEEL_UP → A; MOSART WHEEL_UP → B; remove both overrides to restore ordinary scrolling | PASS |
| T06 | Independent reversal windows | HP mouse 20 ms, MOSART mouse 50 ms, Bluetooth dial 200 ms; disconnected USB remote entry saved at 10 ms | PASS |
| T07 | Restore inherited wheel configuration | Both mouse overrides cleared; status reports 10 ms from shared configuration | PASS |
| T08 | Independent group and dial selection | Bluetooth remote moves to navigation while other active devices remain drawing; immediate zoom/scroll switching works | PASS |
| T09 | Restart persistence | HP A → B survives save, stop and start; inspect reports the override; all five connected devices return active | PASS |
| T10 | Restore binding inheritance | Temporary KEY_A, BTN_MIDDLE and WHEEL_UP overrides removed; final saved configuration contains no test-only binding overrides | PASS |
| T11 | Ownership and validation | Final file owner/group `user:group`, mode 0600; regular-user validation succeeds | PASS |

**Execution note:** One command used the mistyped shell variable `$moszrt_kbd` instead of `$mosart_kbd` and received `afsun: invalid device argument`. Correcting the variable name immediately restored the expected successful response. This is a command-entry error, not evidence of a remapping regression.

### 5.1 Keyboard independence

```bash
a devices bind "$hp_kbd" KEY_A KEY_B
a devices bind "$mosart_kbd" KEY_A KEY_Z
a devices disable-binding "$hp_kbd" KEY_A
a devices unbind "$hp_kbd" KEY_A
a devices unbind "$mosart_kbd" KEY_A
```

The commands returned device-specific acknowledgements. The owner confirmed the physical behavior. Shared profile definitions remained available, and removing the overrides restored normal inherited behavior.

### 5.2 Mouse buttons and wheels

```bash
a devices bind "$hp_mouse" BTN_MIDDLE Space
a devices bind "$mosart_mouse" BTN_MIDDLE KEY_X
a devices unbind "$hp_mouse" BTN_MIDDLE
a devices unbind "$mosart_mouse" BTN_MIDDLE

a devices bind "$hp_mouse" WHEEL_UP KEY_A
a devices bind "$mosart_mouse" WHEEL_UP KEY_B
a devices unbind "$hp_mouse" WHEEL_UP
a devices unbind "$mosart_mouse" WHEEL_UP
```

The owner confirmed that the independent mappings worked. No pointer-remapping functionality was needed; native pointer behavior continued through the existing driver.

### 5.3 Independent reversal window and inheritance

| Device | Temporary test value | Final value | Final source |
|---|---:|---:|---|
| HP mouse | 20 ms | 10 ms | Shared configuration |
| MOSART mouse | 50 ms | 10 ms | Shared configuration |
| Bluetooth shortcut remote | 200 ms | 200 ms | Device override |
| USB shortcut remote | 10 ms | 10 ms, saved | Device override; no active Stage 7 USB session |

The USB entry was disconnected throughout this test. Its override was saved successfully, but live USB filtering at that value was not retested during Stage 7.

### 5.4 Group/dial mode and immediate changes

The Bluetooth remote temporarily selected `navigation` while the four other active devices remained in `drawing`. The remote subsequently returned to `drawing`, switched to `zoom` and returned to `scroll`.

The CLI explicitly reported the device-specific source of group and dial selection. The owner confirmed live operation without restarting the daemon.

### 5.5 Persistence and ownership

The HP keyboard's `KEY_A -> KEY_B` override was saved, the daemon was stopped, and a fresh daemon was started. The inspection output confirmed the override was still saved and the HP keyboard was active. The owner reported physical success, then removed the temporary binding.

Final permission evidence:

```text
user:group 600
```

Regular-user validation also succeeded:

```text
profile=personal group=drawing dial=scroll center=dial.next_mode wheel_ms=10 dial_ms=10
```

Here, the validation output describes the shared profile's 10 ms dial setting. It does not replace the independently configured 200 ms override used by the active Bluetooth remote.

## 6. Final configuration and runtime outcome

| Device | Active? | Profile | Group | Dial | Reversal setting |
|---|---|---|---|---|---|
| HP keyboard | Yes | personal | drawing (inherited) | N/A | N/A |
| MOSART keyboard | Yes | personal | drawing (inherited) | N/A | N/A |
| HP mouse | Yes | personal | drawing (inherited) | N/A | 10 ms (shared) |
| MOSART mouse | Yes | personal | drawing (inherited) | N/A | 10 ms (shared) |
| Bluetooth remote | Yes | personal | drawing (override) | scroll (override) | 200 ms (override) |
| USB remote enrollment | No; disconnected | personal | inherited | inherited | 10 ms (saved override) |

The final configuration contains a Bluetooth entry equivalent to:

```toml
[[devices]]
id = "<BLUETOOTH_DEVICE_ID>"
identity_policy = "bluetooth"
driver = "bluetooth-28bd-0202"
name = "Shortcut Remote Keyboard"
enabled = true
profile = "personal"
group = "drawing"
dial = "scroll"
reversal_ms = 200
```

All six saved entries remain enabled. Only five are active because the USB connection of the remote is disconnected. The original shared profile's button groups, dial modes, 10 ms default and existing shortcuts remain intact. The test deliberately leaves the preferred Bluetooth filter at 200 ms, the USB enrollment at 10 ms and the Bluetooth group/dial selections explicitly set to drawing/scroll.

## 7. Automated validation and implementation quality

Codex reported the following completed checks before the owner performed Stage 7 physical validation:

| Check | Result |
|---|---|
| `cargo check --locked` | PASS |
| `cargo test --locked` | 103 Rust tests passed, 0 failed |
| Python offline tests (via `make check`) | 24 passed |
| **Total automated tests reported** | **127 passed, 0 failed** |
| Formatting | PASS |
| Strict Clippy | PASS |
| `cargo build --release --locked` | PASS |
| `git diff --check` | PASS |

The later local installation transcript also confirms successful use of the locked release build.

No independent benchmark of CPU usage, memory consumption, end-to-end input latency or sustained throughput was performed in this physical test. The successful interactive behavior is qualitative functional evidence, not a measured performance result.

### Source and documentation files reported changed in Stage 7

- `src/config.rs`
- `src/devices.rs`
- `src/devices/runtime.rs`
- `src/devices/display.rs`
- `src/daemon.rs`
- `src/engine/mod.rs`
- `src/cli.rs`
- `tests/inventory.rs`
- `tests/service.rs`
- `docs/usage.md`
- `docs/architecture/0004-managed-devices.md`
- `docs/architecture/0008-unified-configuration.md`
- `docs/hardware/stage6-transports.md`
- `docs/observations/remote-dial-reversal-filter.md`
- `docs/plans/universal-device-remapping.md`
- `docs/plans/device-selection.md`

The implementation report stated that unrelated work was preserved and that the live configuration and hardware were not accessed during development. Physical validation was subsequently performed by the owner.

## 8. Prior observations, limitations and follow-up

1. **Bluetooth dial filtering:** Previous testing found 10 ms insufficient for the owner's Bluetooth remote, whereas 200 ms worked very well. The configured window filters reversals rather than delaying every same-direction event. Bluetooth report batching may affect interpretation of host-side timing. The 200 ms value is a tested owner preference, not a universal Bluetooth default.
2. **Bluetooth reconnection:** During Stage 6, disconnecting the Bluetooth remote while holding a Ctrl-mapped control correctly released the synthetic modifier and left other devices functional. One reconnect attempt failed until the host Bluetooth controller was turned off and on. Root cause remains unresolved; do not attribute it to Afsun without further evidence. Afsun must not automatically reset the host adapter.
3. **Hardware coverage:** Validation applies to the listed physical devices and the tested interfaces. It does not establish support for all wired, wireless or native Bluetooth hardware. Location identity describes a model at an authorized physical connection, and receiver-bound streams cannot establish individual paired-device identity.
4. **Other controls:** Dial center detection is still unresolved; physical high-resolution and horizontal wheel verification remains incomplete. Stage 7 did not add evidence for those capabilities.
5. **Permissions:** Elevated saves preserved the owner's configuration ownership in this test. The temporary elevated hardware-access workflow and previously observed difference in configuration-path resolution remain separate from a complete privilege-separation design.
6. **Physical test scope:** Stage 7 does not independently establish behavior for every configuration-error case or all possible disconnect races. The automated test suite and prior owner-reported lifecycle tests provide complementary coverage.

## 9. Milestone conclusion and next step

Stage 7 demonstrates the central product objective on the owner's current setup: five simultaneously managed devices, independent device-level overrides, shared profiles, live reconfiguration, persistent settings and retained configuration ownership.

**Acceptance: PASS for the completed physical checklist.** No unresolved Stage 7 failure was reported by the owner. The prior Bluetooth reconnection observation and unverified hardware capabilities are retained as explicit limitations.

The next development task should be the **Interactive Binding Wizard**, using the existing device-targeted override/inheritance model. It should let the user select a device, identify the intended physical control, choose an action, preview the result, and explicitly save the device-specific mapping without requiring knowledge of Linux key codes. This is the recommended next task only; this report does not claim that the wizard has been implemented.

---

## Appendix A — Original Stage 7 terminal transcript

The following transcript is included in full, as supplied by the owner. It contains hardware identifiers and local paths; review it before publishing publicly. The log preserves the command-entry error and its successful correction as part of the test record.

```text
user@host:~/afsun$ a() {
    sudo AFSUN_CONFIG="$HOME/.config/afsun/config.toml" \
        "$HOME/.local/bin/afsun" "$@"
}

a stop
cd ~/afsun
make install
[sudo] password prompt:
stopping
cargo build --release --locked
    Finished `release` profile [optimized] target(s) in 0.02s
install -Dm755 target/release/afsun "$HOME/.local/bin/afsun"
install -Dm644 packaging/config.toml "$HOME/.local/share/afsun/config.toml"
install -Dm644 docs/usage.md "$HOME/.local/share/doc/afsun/usage.md"
user@host:~/afsun$ hp_kbd="<DEVICE_ID_1>"

hp_mouse="<DEVICE_ID_2>"

mosart_kbd="<MOSART_KEYBOARD_ID>"

mosart_mouse="<MOSART_MOUSE_ID>"

bt="<BLUETOOTH_DEVICE_ID>"

usb_remote="<USB_REMOTE_ID>"
user@host:~/afsun$ cp -p "$HOME/.config/afsun/config.toml" \
      "$HOME/.config/afsun/config.toml.stage7-backup"
user@host:~/afsun$ a start
a status
live managed 5 active <DEVICE_ID_2> active profile=personal group=drawing group_source=profile_inherited wheel_ms=10 wheel_reversal_source=shared_configuration
<DEVICE_ID_1> active profile=personal group=drawing group_source=profile_inherited
<MOSART_KEYBOARD_ID> active profile=personal group=drawing group_source=profile_inherited
<MOSART_MOUSE_ID> active profile=personal group=drawing group_source=profile_inherited wheel_ms=10 wheel_reversal_source=shared_configuration
<BLUETOOTH_DEVICE_ID> active profile=personal group=drawing group_source=profile_inherited dial=scroll dial_ms=200 center=dial.next_mode dial_source=profile_inherited dial_reversal_source=device_override
<USB_REMOTE_ID> paused disconnected or unknown device bash=false log_limit=33
live managed 5 active <DEVICE_ID_2> active profile=personal group=drawing group_source=profile_inherited wheel_ms=10 wheel_reversal_source=shared_configuration
<DEVICE_ID_1> active profile=personal group=drawing group_source=profile_inherited
<MOSART_KEYBOARD_ID> active profile=personal group=drawing group_source=profile_inherited
<MOSART_MOUSE_ID> active profile=personal group=drawing group_source=profile_inherited wheel_ms=10 wheel_reversal_source=shared_configuration
<BLUETOOTH_DEVICE_ID> active profile=personal group=drawing group_source=profile_inherited dial=scroll dial_ms=200 center=dial.next_mode dial_source=profile_inherited dial_reversal_source=device_override
<USB_REMOTE_ID> paused disconnected or unknown device bash=false log_limit=33
user@host:~/afsun$ a devices bind "$hp_kbd" KEY_A KEY_B
saved device binding <DEVICE_ID_1> KEY_A KEY_B
<DEVICE_ID_1> active profile=personal group=drawing group_source=profile_inherited
user@host:~/afsun$ a devices bind "$mosart_kbd" KEY_A KEY_Z
saved device binding <MOSART_KEYBOARD_ID> KEY_A KEY_Z
<MOSART_KEYBOARD_ID> active profile=personal group=drawing group_source=profile_inherited
user@host:~/afsun$ a devices disable-binding "$hp_kbd" KEY_A
saved disabled device binding <DEVICE_ID_1> KEY_A
<DEVICE_ID_1> active profile=personal group=drawing group_source=profile_inherited
user@host:~/afsun$ a devices unbind "$hp_kbd" KEY_A
saved inherited device binding <DEVICE_ID_1> KEY_A
<DEVICE_ID_1> active profile=personal group=drawing group_source=profile_inherited
user@host:~/afsun$ a devices unbind "$moszrt_kbd" KEY_A
afsun: invalid device argument
user@host:~/afsun$ a devices unbind "$mosart_kbd" KEY_A
saved inherited device binding <MOSART_KEYBOARD_ID> KEY_A
<MOSART_KEYBOARD_ID> active profile=personal group=drawing group_source=profile_inherited
user@host:~/afsun$ a devices bind "$hp_mouse" BTN_MIDDLE Space
a devices bind "$mosart_mouse" BTN_MIDDLE KEY_X
saved device binding <DEVICE_ID_2> BTN_MIDDLE Space
<DEVICE_ID_2> active profile=personal group=drawing group_source=profile_inherited wheel_ms=10 wheel_reversal_source=shared_configuration
saved device binding <MOSART_MOUSE_ID> BTN_MIDDLE KEY_X
<MOSART_MOUSE_ID> active profile=personal group=drawing group_source=profile_inherited wheel_ms=10 wheel_reversal_source=shared_configuration
user@host:~/afsun$ a devices unbind "$hp_mouse" BTN_MIDDLE
a devices unbind "$mosart_mouse" BTN_MIDDLE
saved inherited device binding <DEVICE_ID_2> BTN_MIDDLE
<DEVICE_ID_2> active profile=personal group=drawing group_source=profile_inherited wheel_ms=10 wheel_reversal_source=shared_configuration
saved inherited device binding <MOSART_MOUSE_ID> BTN_MIDDLE
<MOSART_MOUSE_ID> active profile=personal group=drawing group_source=profile_inherited wheel_ms=10 wheel_reversal_source=shared_configuration
user@host:~/afsun$ a devices bind "$hp_mouse" WHEEL_UP KEY_A
a devices bind "$mosart_mouse" WHEEL_UP KEY_B
saved device binding <DEVICE_ID_2> WHEEL_UP KEY_A
<DEVICE_ID_2> active profile=personal group=drawing group_source=profile_inherited wheel_ms=10 wheel_reversal_source=shared_configuration
saved device binding <MOSART_MOUSE_ID> WHEEL_UP KEY_B
<MOSART_MOUSE_ID> active profile=personal group=drawing group_source=profile_inherited wheel_ms=10 wheel_reversal_source=shared_configuration
user@host:~/afsun$ a devices unbind "$hp_mouse" WHEEL_UP
a devices unbind "$mosart_mouse" WHEEL_UP
saved inherited device binding <DEVICE_ID_2> WHEEL_UP
<DEVICE_ID_2> active profile=personal group=drawing group_source=profile_inherited wheel_ms=10 wheel_reversal_source=shared_configuration
saved inherited device binding <MOSART_MOUSE_ID> WHEEL_UP
<MOSART_MOUSE_ID> active profile=personal group=drawing group_source=profile_inherited wheel_ms=10 wheel_reversal_source=shared_configuration
user@host:~/afsun$ a devices reversal-ms "$hp_mouse" 20
a devices reversal-ms "$mosart_mouse" 50
a devices reversal-ms "$bt" 200
a devices reversal-ms "$usb_remote" 10

a status
saved device reversal-ms <DEVICE_ID_2> 20
<DEVICE_ID_2> active profile=personal group=drawing group_source=profile_inherited wheel_ms=20 wheel_reversal_source=device_override
saved device reversal-ms <MOSART_MOUSE_ID> 50
<MOSART_MOUSE_ID> active profile=personal group=drawing group_source=profile_inherited wheel_ms=50 wheel_reversal_source=device_override
saved device reversal-ms <BLUETOOTH_DEVICE_ID> 200
<BLUETOOTH_DEVICE_ID> active profile=personal group=drawing group_source=profile_inherited dial=scroll dial_ms=200 center=dial.next_mode dial_source=profile_inherited dial_reversal_source=device_override
saved device reversal-ms <USB_REMOTE_ID> 10
<USB_REMOTE_ID> paused disconnected or unknown device
live managed 5 active <DEVICE_ID_2> active profile=personal group=drawing group_source=profile_inherited wheel_ms=20 wheel_reversal_source=device_override
<DEVICE_ID_1> active profile=personal group=drawing group_source=profile_inherited
<MOSART_KEYBOARD_ID> active profile=personal group=drawing group_source=profile_inherited
<MOSART_MOUSE_ID> active profile=personal group=drawing group_source=profile_inherited wheel_ms=50 wheel_reversal_source=device_override
<BLUETOOTH_DEVICE_ID> active profile=personal group=drawing group_source=profile_inherited dial=scroll dial_ms=200 center=dial.next_mode dial_source=profile_inherited dial_reversal_source=device_override
<USB_REMOTE_ID> paused disconnected or unknown device bash=false log_limit=33
user@host:~/afsun$ a devices reversal-ms "$hp_mouse" inherit
a devices reversal-ms "$mosart_mouse" inherit
saved device reversal-ms <DEVICE_ID_2> inherit
<DEVICE_ID_2> active profile=personal group=drawing group_source=profile_inherited wheel_ms=10 wheel_reversal_source=shared_configuration
saved device reversal-ms <MOSART_MOUSE_ID> inherit
<MOSART_MOUSE_ID> active profile=personal group=drawing group_source=profile_inherited wheel_ms=10 wheel_reversal_source=shared_configuration
user@host:~/afsun$ a devices group "$bt" navigation
a devices dial "$bt" scroll

a status
saved device group <BLUETOOTH_DEVICE_ID> navigation
<BLUETOOTH_DEVICE_ID> active profile=personal group=navigation group_source=device_override dial=scroll dial_ms=200 center=dial.next_mode dial_source=profile_inherited dial_reversal_source=device_override
saved device dial <BLUETOOTH_DEVICE_ID> scroll
<BLUETOOTH_DEVICE_ID> active profile=personal group=navigation group_source=device_override dial=scroll dial_ms=200 center=dial.next_mode dial_source=device_override dial_reversal_source=device_override
live managed 5 active <DEVICE_ID_2> active profile=personal group=drawing group_source=profile_inherited wheel_ms=10 wheel_reversal_source=shared_configuration
<DEVICE_ID_1> active profile=personal group=drawing group_source=profile_inherited
<MOSART_KEYBOARD_ID> active profile=personal group=drawing group_source=profile_inherited
<MOSART_MOUSE_ID> active profile=personal group=drawing group_source=profile_inherited wheel_ms=10 wheel_reversal_source=shared_configuration
<BLUETOOTH_DEVICE_ID> active profile=personal group=navigation group_source=device_override dial=scroll dial_ms=200 center=dial.next_mode dial_source=device_override dial_reversal_source=device_override
<USB_REMOTE_ID> paused disconnected or unknown device bash=false log_limit=33
user@host:~/afsun$ a devices group "$bt" drawing
a devices dial "$bt" zoom
saved device group <BLUETOOTH_DEVICE_ID> drawing
<BLUETOOTH_DEVICE_ID> active profile=personal group=drawing group_source=device_override dial=scroll dial_ms=200 center=dial.next_mode dial_source=device_override dial_reversal_source=device_override
saved device dial <BLUETOOTH_DEVICE_ID> zoom
<BLUETOOTH_DEVICE_ID> active profile=personal group=drawing group_source=device_override dial=zoom dial_ms=200 center=dial.next_mode dial_source=device_override dial_reversal_source=device_override
user@host:~/afsun$ a devices dial "$bt" scroll
saved device dial <BLUETOOTH_DEVICE_ID> scroll
<BLUETOOTH_DEVICE_ID> active profile=personal group=drawing group_source=device_override dial=scroll dial_ms=200 center=dial.next_mode dial_source=device_override dial_reversal_source=device_override
user@host:~/afsun$ a devices bind "$hp_kbd" KEY_A KEY_B

a save
a stop
saved device binding <DEVICE_ID_1> KEY_A KEY_B
<DEVICE_ID_1> active profile=personal group=drawing group_source=profile_inherited
saved $HOME/.config/afsun/config.toml
stopping
user@host:~/afsun$ a start
a devices inspect "$hp_kbd"
live managed 5 active <DEVICE_ID_2> active profile=personal group=drawing group_source=profile_inherited wheel_ms=10 wheel_reversal_source=shared_configuration
<DEVICE_ID_1> active profile=personal group=drawing group_source=profile_inherited
<MOSART_KEYBOARD_ID> active profile=personal group=drawing group_source=profile_inherited
<MOSART_MOUSE_ID> active profile=personal group=drawing group_source=profile_inherited wheel_ms=10 wheel_reversal_source=shared_configuration
<BLUETOOTH_DEVICE_ID> active profile=personal group=drawing group_source=device_override dial=scroll dial_ms=200 center=dial.next_mode dial_source=device_override dial_reversal_source=device_override
<USB_REMOTE_ID> paused disconnected or unknown device bash=false log_limit=33
mode=managed
<DEVICE_ID_1>  connected
Chicony HP Business Slim Keyboard  USB  03f0:334a  supported  driver=usb-keyboard
  USB keyboard · live grab only /dev/input/event20 · uinput=available · unmapped keys pass through
  Location-based match · <redacted host USB path> · identifies a port, not a unit
  Explicit enrollment: afsun devices enable <DEVICE_ID_1> --allow-location-identity
  /dev/input/event20  evdev · Keyboard (live grab target) · keys=163 buttons=0  read=available  Chicony HP Business Slim Keyboard
  /dev/input/event21  evdev · Unknown · keys=137 buttons=1 HorizontalWheel absolute_axes=1  read=available  Chicony HP Business Slim Keyboard Consumer Control
  /dev/input/event22  evdev · Unknown · keys=3 buttons=0  read=available  Chicony HP Business Slim Keyboard System Control
  /dev/input/event23  evdev · Unknown · keys=3 buttons=0  read=available  Chicony HP Business Slim Keyboard
  /dev/hidraw5  hidraw · Unknown  read=available
  /dev/hidraw6  hidraw · Unknown  read=available
  enabled  policy=location  profile=personal  group=drawing (profile inherited)  dial=not applicable (profile inherited)  reversal_ms=not applicable source=not applicable  bindings=1  saved name=Chicony HP Business Slim Keyboard
    device binding override KEY_A -> KEY_B

Runtime active profile=personal group=drawing group_source=profile inherited
user@host:~/afsun$ a devices unbind "$hp_kbd" KEY_A
saved inherited device binding <DEVICE_ID_1> KEY_A
<DEVICE_ID_1> active profile=personal group=drawing group_source=profile_inherited
user@host:~/afsun$ a status
a show

stat -c '%U:%G %a' "$HOME/.config/afsun/config.toml"

afsun validate
live managed 5 active <DEVICE_ID_2> active profile=personal group=drawing group_source=profile_inherited wheel_ms=10 wheel_reversal_source=shared_configuration
<DEVICE_ID_1> active profile=personal group=drawing group_source=profile_inherited
<MOSART_KEYBOARD_ID> active profile=personal group=drawing group_source=profile_inherited
<MOSART_MOUSE_ID> active profile=personal group=drawing group_source=profile_inherited wheel_ms=10 wheel_reversal_source=shared_configuration
<BLUETOOTH_DEVICE_ID> active profile=personal group=drawing group_source=device_override dial=scroll dial_ms=200 center=dial.next_mode dial_source=device_override dial_reversal_source=device_override
<USB_REMOTE_ID> paused disconnected or unknown device bash=false log_limit=33
version = 1
active_profile = "personal"
wheel_reversal_ms = 10
log_limit = 33

[[devices]]
id = "<USB_REMOTE_ID>"
identity_policy = "location"
driver = "usb-28bd-0202"
name = "HANVON UGEE Shortcut Remote"
enabled = true
profile = "personal"
reversal_ms = 10

[[devices]]
id = "<DEVICE_ID_1>"
identity_policy = "location"
driver = "usb-keyboard"
name = "Chicony HP Business Slim Keyboard"
enabled = true
profile = "personal"

[[devices]]
id = "<DEVICE_ID_2>"
identity_policy = "location"
driver = "usb-mouse"
name = "PixArt HP USB Optical Mouse"
enabled = true
profile = "personal"

[[devices]]
id = "<BLUETOOTH_DEVICE_ID>"
identity_policy = "bluetooth"
driver = "bluetooth-28bd-0202"
name = "Shortcut Remote Keyboard"
enabled = true
profile = "personal"
group = "drawing"
dial = "scroll"
reversal_ms = 200

[[devices]]
id = "<MOSART_KEYBOARD_ID>"
identity_policy = "location"
driver = "usb-keyboard"
name = "MOSART Semi. 2.4G Keyboard Mouse"
enabled = true
profile = "personal"

[[devices]]
id = "<MOSART_MOUSE_ID>"
identity_policy = "location"
driver = "usb-mouse"
name = "MOSART Semi. 2.4G Keyboard Mouse"
enabled = true
profile = "personal"

[[profiles]]
name = "personal"
group = "drawing"
mode = "scroll"
center = "dial.next_mode"
dial_reversal_ms = 10
dial_confirmations = 0

[[profiles.groups]]
name = "drawing"

[profiles.groups.buttons]
K1 = "F13"
K10 = "F15"
K2 = "Shift"
K3 = "Ctrl+O"
K4 = "Space"
K5 = "Ctrl"
K6 = "Ctrl+N"
K7 = "Alt"
K8 = "F5"
K9 = "F14"

[[profiles.groups]]
name = "navigation"

[profiles.groups.buttons]
K1 = "Home"
K10 = "dial.next_mode"
K2 = "Up"
K3 = "End"
K4 = "Left"
K5 = "Enter"
K6 = "Right"
K7 = "PageUp"
K8 = "Down"
K9 = "PageDown"

[[profiles.modes]]
name = "zoom"
clockwise = "Ctrl+KPPlus"
counterclockwise = "Ctrl+KPMinus"

[[profiles.modes]]
name = "scroll"
clockwise = "Mouse.ScrollDown"
counterclockwise = "Mouse.ScrollUp"

[[profiles.modes]]
name = "volume"
clockwise = "VolumeUp"
counterclockwise = "VolumeDown"

user:group 600
profile=personal group=drawing dial=scroll center=dial.next_mode wheel_ms=10 dial_ms=10
user@host:~/afsun$

```
