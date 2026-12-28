# Development Proposal: One-Time Device Access Setup

**Status:** Investigation plan only. No permission changes or setup command are
implemented by this proposal.

## Problem

Afsun currently needs access to specific physical input nodes and `/dev/uinput`
to manage a device. On this system, the user can only run Afsun successfully
with `sudo`. Running the whole application as root is not the desired operating
model: it can create root-owned configuration or state in the user's home and
runs command bindings with elevated privileges.

The goal is to let an administrator authorize the minimum required access
once, after which the user can run Afsun and its daemon as their regular user.
The access should persist appropriately across reboots and device reconnects,
while applying only to devices the user selected for Afsun.

## Requirements

- Normal Afsun commands, daemon, TUI, and configured user commands run as the
  logged-in user, never as root.
- Setup identifies devices by verified properties and interface relationships,
  not transient `/dev/input/eventN` or `/dev/hidrawN` numbers.
- Grant only the access needed for selected devices: read access to selected
  input and required hidraw interfaces, and read/write access to `/dev/uinput`.
- Do not expose unrelated keyboards or all input devices by default.
- Show the exact device identity, interfaces, access being granted, and
  security implications before an administrator applies a persistent rule.
- Provide a clear undo path and explain how to verify and diagnose access.
- Handle reconnects and device-node renumbering without broadening access.
- Keep manual, foreground operation and systems without systemd supported.
- Do not make package installation silently alter permissions or enable a
  privileged component.

## Approaches to investigate

### Device-specific udev rules

Investigate rules matching verified vendor/product/interface attributes and,
where needed, stable parent relationships. Determine whether the rules can
reliably distinguish the intended keyboard, hidraw interface, and selected
mouse across reconnects and identical devices. Rules should assign access only
to the intended device nodes and selected local user or a narrowly scoped
dedicated group. Avoid blanket `MODE="0666"`, broad input-group grants, and
rules that match every HID device.

A setup command could generate a proposed rule and ask the administrator to
install it, or print an exact command for explicit administrator execution.
Afsun must not write system rule directories or reload udev on its own without
an explicit, informed administrator action.

### Logind or session ACLs

Check whether the current distribution grants device ACLs to active local
sessions and whether those grants cover both the required event/hidraw nodes
and `/dev/uinput`. Document cases where ACLs are temporary, session-bound, or
unavailable to a background daemon. Do not assume that access to an event node
also grants access to its hidraw sibling or to uinput.

### Dedicated group

Assess a narrowly scoped group for Afsun-managed devices, including the
administrative cost of membership changes and whether all selected devices can
be matched without granting access to unrelated hardware. Explain that group
membership may require a new login session. Do not add users or change
membership automatically.

### Privileged helper or service

Consider only if device-specific permissions cannot meet the requirements.
Any helper must have a small, auditable interface, authenticate the requesting
user, accept only enumerated device operations, and reject arbitrary paths,
commands, or privileged configuration. User profiles and bash bindings must
never execute through a root helper. A root daemon is not the default and is
not a shortcut for solving device permissions.

## Proposed user workflow

1. The user runs `afsun doctor` or a future setup command as themselves.
2. Afsun lists supported devices and interfaces with identity and current
   permission status. Discovery must not read unrelated keyboard events.
3. The user selects a device and reviews the requested access, including the
   system-wide injection capability associated with `/dev/uinput`.
4. Afsun explains the least-privilege method available on the host. It prints
   the proposed changes and a matching removal procedure.
5. The administrator explicitly applies the system-level change using their
   normal authorization method. If interactive elevation is later offered,
   it must show and confirm the exact operations before writing.
6. The user starts a fresh session if required, reruns `afsun doctor`, and
   starts Afsun without `sudo`.
7. On device removal, Afsun releases synthetic state. On reconnect, it matches
   the selected stable identity and uses the same scoped access.

No setup method should grant permissions merely because a device was
discovered. Discovery and authorization remain separate actions.

## Investigation and validation plan

1. Record current ownership, mode, ACLs, sysfs ancestry, udev properties, and
   interface relationships for the verified remote, a selected mouse, and
   `/dev/uinput` without changing them.
2. Test which access each live mode actually needs, including hidraw use,
   selected device grabs, virtual output, and reconnect behavior.
3. Compare udev rules, logind ACLs, and a dedicated group on supported
   distributions. Identify where behavior differs and what requires logout or
   reboot.
4. Prototype rules in a disposable environment. Verify they grant access only
   to matching selected interfaces and do not affect ordinary keyboard,
   mouse, tablet, or stylus operation.
5. Test disconnect/reconnect, node renumbering, multiple similar devices,
   daemon start as a normal user, revocation, and removal cleanup.
6. Confirm configuration, sockets, logs, and commands remain owned and run by
   the regular user after setup.
7. Document the recommended approach and supported distro behavior before
   implementing any persistent setup command or packaging integration.

Report permission tests separately from hardware remapping tests. Do not claim
that `sudo` is unnecessary until the normal-user path passes on a clean session
with the selected device and `/dev/uinput` access verified.

## Open questions

- Which device identifiers reliably distinguish the target remote's keyboard
  and hidraw interfaces, especially when two identical remotes are connected?
- Can a udev rule scope node access to the selected local user without broad
  group access, and what should happen when no user session is active?
- Does the supported system create `/dev/uinput` with a usable group or ACL,
  or will a separate narrow rule be needed?
- Should Afsun provide a rule generator, a documented administrator command,
  or both?
- How should deselecting a device remove or revise an existing rule without
  disturbing rules for other selected devices?
- Which distributions and init/session managers will be supported by the first
  permission setup workflow?
