# Architecture decision 0014: Unified terminal management interface

For saved ACK05 entries the device screen also shows the selected Standard HID
or Vendor Mode. The TUI asks for confirmation before changing modes; K11 is
listed only for Vendor Mode. This remains a presentation over the existing
`devices driver-mode` IPC operation.

## Decision

`afsun tui` is a terminal presentation layer over the existing command
handlers, daemon IPC, device inventory, permission manager, configuration
validation and binding wizard. The TUI does not own evdev or hidraw files and
does not implement binding resolution or output generation. A selected
binding wizard uses the daemon's existing, leased, per-device capture path.

The implementation reuses the terminal input decoder and termios guard already
used by the wizard. This avoids a second terminal dependency and keeps the
hardware and remapping libraries independent of presentation code. Each menu
has a short raw-mode scope; it restores terminal settings before prompts,
permission operations, daemon operations, or wizard capture. The guard also
restores termios during unwinding. ANSI emphasis is optional and disabled for
`NO_COLOR` and `TERM=dumb`; a non-ANSI selection marker remains available.

## Screens and state

The dashboard presents Devices, Profiles & Groups, Bindings, Permissions,
Service Management, Diagnostics, Settings and Exit. Daemon availability,
active/paused session count, configuration and permission warnings are read
from the current daemon/configuration/permission state. If the daemon is
stopped, the TUI remains available for saved-device browsing, permission
management and diagnostics; session-only actions report the daemon error.

Device rows are built from `Inventory`, `SavedDevice`, and typed daemon session
records. The TUI joins them by the stable persisted device identity, including
function suffixes for receiver keyboard and mouse streams; it never scrapes
human-readable CLI listings to create state. Duplicate live identities become
paused/ambiguous rather than duplicate rows. Unsupported interfaces are hidden
from the default browser and available in a separate read-only detail view.
Column rows show name, function, transport and state; capabilities, IDs,
permission details and settings stay in device details. Terminal height is
re-read on each draw and the selected row is kept in the visible window.

Device operations delegate to the existing `devices` daemon/CLI operations.
Shared profile edits stay visibly separate from per-device profile, group,
dial and filter operations. Binding capture calls the existing wizard only
after the TUI menu has restored normal terminal mode, so there is no competing
terminal reader or hardware grab. Enrollment remains an explicit operation;
location identity displays its acceptance warning. Permission screens use
the existing setup/add/repair/selective-remove/remove-all implementation and
its confirmation and privilege boundaries.

Each enrolled device opens a dashboard assembled from `SavedDevice`, effective
profile configuration, current inventory, and session state. It displays the
device's profile/group assignment, binding override count, applicable filter,
and active runtime selections. A read-only typed `wizard runtime` IPC response
provides the active session profile, group, dial mode, and filter value; saved
configuration is labeled separately when no session exists. Enable and
disable are mutually exclusive context actions. Capture is only offered for
an active device.

The binding browser resolves the selected profile and group and joins profile
bindings, device overrides, repeat policies, cycles, and cycle-repeat policy
into a typed view model. It lists configured/effective controls by default;
native passthrough controls can be browsed on request from the verified
interface. Search filters controls, actions, and binding sources. Direct edits
call the existing device binding/repeat/cycle operations, including their
validators, atomic save, and live Fleet update. The capture action delegates
to the existing wizard. Cycle edits remain local until review and confirmation
and are submitted in one `cycle-config` update. No TUI-side action execution
or binding engine exists.

Hardware details use a structured section view for identity, transport,
driver, verified required interface(s), sibling interfaces, permission
availability, manageable controls, effective configuration, and runtime
state. Sibling interface metadata is explicitly labeled unmanaged. Raw
diagnostic CLI output is available only through an advanced detail option.
The main view describes verified control classes rather than treating
advertised Linux capability codes as a count of physical controls.

With no command arguments, an interactive stdin/stdout pair opens this TUI.
Without an interactive terminal, no arguments show the existing CLI help;
`--help` and all explicit commands retain their existing paths.

The UI deliberately does not create profiles, binding models, permission
rules, or service lifecycle semantics of its own. Existing non-interactive
commands remain the automation interface. Configuration version 1 and current
atomic persistence behavior are unchanged.

## Navigation and recovery

Up/Down and Tab move the current selection, Enter activates it, Escape backs
out, and Ctrl+C exits. `q` also backs out of menus. Menu rendering clips long
labels and limits visible rows to the terminal height. `wizard::RawTerminal`
restores the original termios state on normal return and error unwinding.
Permission prompts and binding prompts are delegated only after that guard is
dropped. The TUI refuses to run as root; an individual permission operation
may request only the administrative work already approved by the permission
manager.

## Validation and limits

Offline tests cover structured inventory reconciliation, duplicate identity
handling, active/disabled/disconnected/unmanaged/permission-required/paused
states, aligned labels and menu entries, the no-argument TTY decision,
context-sensitive device actions, dashboard data, profile-vs-device binding
resolution, repeat/cycle rows, and typed active runtime settings.
The shared terminal decoder has PTY regression coverage for fragmented arrows,
standalone Escape, Enter, Ctrl+C and terminal restoration. Existing daemon,
permission, configuration and wizard suites exercise delegated behavior. No
physical device is opened by the TUI itself. Exact layout and interactive
permission confirmation still require owner validation on a terminal; small
and monochrome terminal behavior has not been physically validated.

## Stage 12.2 owner observation

The owner reports that the tested TUI displayed device identification, active
state, and existing device-specific bindings. This is limited owner-reported
physical evidence; it does not validate the new dashboard, binding browser,
repeat/cycle editor, or structured hardware detail screens. Those changes
remain subject to the physical checklist in `docs/usage.md`.

## Owner-reported Stage 11/11.1 physical validation

The owner reports successful interactive setup and automatic USB/Bluetooth
permission generation, rootless operation for the USB keyboard, USB mouse,
MOSART wireless receiver functions and Bluetooth remote, and preservation of
existing device settings. Selective removal and repeated remove/add/remove
were successful; effective HP mouse access was revoked after physical
reconnection. The MOSART keyboard recovered automatically from the protective
"release all keys before input grab" state. All five connected functions were
reported active. Re-enrollment of the USB remote permission in the current
managed rule set remains unverified. These are owner-reported physical results
and are separate from automated tests.
