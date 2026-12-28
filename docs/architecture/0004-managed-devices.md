# 0004. Explicit persistent device management

ACK05 saved entries now carry an optional `remote_mode` (`standard-hid` by
default, or explicitly selected `vendor`). This value selects acquisition
only; profile, group, bindings, repeat/cycle policies, filters, and identity
remain independently saved and unchanged. Fleet drops and releases only the
target session before reopening it in a different mode. See
[decision 0015](0015-ack05-vendor-mode.md).

## Design before implementation

Keep version 1 profiles as shared definitions. An absent devices array
preserves the single-remote workflow. A present array, even empty, opts
into managed mode. First successful enable creates the array. Forgetting
the final entry leaves it empty. Never enroll from discovery or a reload.

Save driver, display name, independent profile selection and optional
reversal window with a bus, model and policy-specific ID. A port alone
cannot distinguish a same-model replacement. Reject missing or colliding
identities for management. Keep event and hidraw nodes, access and connection state transient.

Use the existing private daemon socket for running updates. Validate a copy
and atomically save before applying changes. Preserve unaffected sessions.
Recheck identities during polling and before opening. Use separate engines
and track ownership of held virtual keys and buttons across sessions.
No changes to the mouse proxy or command authorization.

## Selection and persistence

A version 1 file may contain an array of device tables. New files created
by `init` start with an empty array. The packaged legacy example and
`init --legacy` omit the field. The latter is an explicit choice to use
the previous one-remote behavior, including the risk that a different
single matching unit can be picked up on a later scan. An active managed
daemon refuses reloads that remove the array. Returning to legacy mode
requires an explicit file edit and a restart.

## Approved identity policies

IDs encode the bus, vendor and product as four-digit hex fields and the
evidence bytes in lowercase hex. This encoding is reversible. Treat IDs as
identifying information. The saved identity_policy defaults to serial for
older files. Validation requires the corresponding ID marker.

- `serial` uses `-s` and a usable serial or equivalent input uniq. Port
  changes do not affect matching. Duplicate serials pause all candidates.
  A cloned serial on a replacement used alone cannot be distinguished.
- `location` uses `-p` and the shared physical path after USB interface
  suffix normalization. A missing or placeholder serial, including all
  zeros, permits this candidate. Enable requires explicit acceptance with
  `--allow-location-identity`. This authorizes a verified model at that
  location. A compatible replacement with the same evidence may take over.
  Changing ports does not transfer authorization.

Choose evidence before checking collisions. Never downgrade a serial match
to location or promote a saved port to a serial. If a usable serial later
appears, the port entry stays disconnected and serial enrollment requires a
separate choice. Missing evidence, collisions or failed driver checks
prevent opening and retire affected sessions. Runtime matching and fresh
pre-open verification use the same policy-specific inventory identities.

The initial driver is usb-28bd-0202. The driver validates the HID identity,
recorded descriptor, key capability and raw sibling. Its managed open
rechecks only the selected candidate in a fresh inventory. The legacy
path retains the global single-candidate check. Device discovery groups
interfaces by sysfs ancestry. Unknown roles remain unknown. Access checks
use access(2) and do not guarantee that another process will permit a grab.

An enabled record chooses an existing profile. Each running session gets
its own engine and decoder. Optional reversal_ms overrides the applicable dial
or wheel filter for that device. Stage 7 also adds optional group, dial and
control binding overrides; older entries omit these and inherit. See
[unified configuration](0008-unified-configuration.md) for resolution and
compatibility rules. Profile, group and mode renames update saved references.
Referenced profiles cannot be deleted.

## Runtime and failure handling

While running, the daemon serializes commands over its existing private
socket. Without a daemon, mutations take the same runtime lock. Keep
one account and runtime directory per configuration. Edits use validated
copies, write and sync a private sibling file, then rename it atomically.
Creation uses a hard link to publish without overwriting an existing file.
Device commands reject external changes until reload. No permission changes
or service installation occur.

Live reconciliation runs about once a second. Only enabled, matched entries
reach open. A lost, changed or ambiguous device drops its session and
releases its output. Other sessions continue. The poll loop reads ordered
batches using the Stage 2 mapping and command policy. Output ownership is
tracked per Linux key code, including mouse buttons. The first owner emits
a press and the last emits a release. Scroll deltas pass through. The
devices share a desktop, so simultaneous modifier effects remain possible.
An output write failure stops the daemon to close the virtual devices.

The active selection of a managed engine may temporarily diverge from its
saved starting choices through bindings. Device-targeted settings are
persisted and propagated to the selected Fleet engine without reopening its
hardware session. Other sessions retain their own selection and filter state.
Held synthetic controls retain their original release mapping; disconnect
releases them and a reconnect starts from saved choices with fresh filter
state.

## Validation boundary

Synthetic sysfs trees and mock sessions cover selection, renumbering,
replacement, ambiguity, cleanup and concurrent ownership. Simulated daemon
tests exercise the real socket and restart path without opening hardware.
The owner's Stage 2 results are recorded in [0003](0003-remote-driver.md).
Later owner-reported keyboard, mouse and wireless results are summarized in
[unified configuration](0008-unified-configuration.md); they remain distinct
from automated fixture and simulated-session evidence.

## Stage 3 owner-reported physical validation

The owner reports successful explicit location enrollment of the HANVON
UGEE Shortcut Remote, persistent selection across daemon restarts, retained
profiles and bindings, live managed buttons and dial, modifier release on
disconnect, reconnect on the enrolled port, refusal on another port and
recovery after returning. These are owner observations separate from
automated fixtures. They do not validate generic keyboards.

Regular execution showed managed mode while sudo initially showed legacy.
In src/cli.rs, path() uses XDG_CONFIG_HOME or HOME/.config normally, but
uses the passwd home directly for SUDO_UID before appending afsun/config.toml.
The owner resolved this with an existing explicit AFSUN_CONFIG path as
documented in usage. The permission stage should unify path and ownership
handling without making elevated services trust user scripts. Socket
ownership and runtime directories also differ between accounts.
