# Rootless operation and permission management

## Stage 10 owner-confirmed physical results

The owner reports that rootless access is working on the tested host: the
`afsun-input` group is active, `/dev/uinput` is readable and writable, five
intended evdev interfaces are readable, and configuration ownership and
privacy are correct. The owner also confirmed that a narrowly scoped USB
Shortcut Remote hidraw rule now grants access to the verified raw interface.
The USB and Bluetooth remote enrollments share a profile while using separate
reversal settings (10 ms for USB and 200 ms for Bluetooth). These are owner-
reported physical results, distinct from automated tests. The 200 ms setting
is a preference for this Bluetooth setup, not an application default.

The Bluetooth remote released its synthetic Ctrl key on disconnect. On one
occasion it did not reconnect until the host Bluetooth controller was toggled.
The cause remains unknown; Afsun does not reset adapters or alter pairing.

## Stage 11 first-run and permission commands

`afsun setup` and `afsun permissions add` scan the current inventory, show
only supported unambiguous logical functions, and preview an Afsun-owned udev
file before asking for confirmation. The generated file is
`/etc/udev/rules.d/71-afsun-managed.rules`; it matches the verified input
role and a serial, verified Bluetooth identity, or explicitly enrolled USB
location. For remote hidraw access, a model-scoped import rule is separate
from the later exact HID identity rule, following the host's confirmed udev
same-ancestor and rule-evaluation behavior. Rules are refreshed only at
sysfs paths resolved from the current inventory. Node numbers appear only in
diagnostic display, never in the generated selectors.

Setup grants access only. It does not enroll devices, change bindings, start
the daemon, pair Bluetooth devices, change kernel bindings, or grant access to
consumer/system-control receiver siblings. A newly added group membership
requires a new login. Existing settings are preserved; an absent version 1
configuration is created with private mode. Permission removal now selects
individual saved device sections, including disconnected USB and Bluetooth
entries; `permissions remove --all` is the explicit whole-file removal. Both
keep the group and membership and preserve a separate administrator-created
rule such as the Stage 10 `70-afsun-input.rules` file. Effective access is
checked after a targeted udev refresh. If another rule, group membership, ACL,
or current node state still grants access, Afsun reports that access remains
instead of claiming revocation. Removal is blocked while the daemon is active.

## Stage 11 owner-reported physical results

The owner reports that interactive setup, automatic USB and Bluetooth
permission generation, rootless daemon operation, and preservation of
existing device settings worked on the tested host. These observations are
separate from automated tests. The owner also confirmed independent USB and
Bluetooth Shortcut Remote reversal settings (10 ms and 200 ms) while sharing
one profile. The 200 ms value remains device-specific.

The owner observed that removing the Stage 11 managed rule file left all five
input functions and `/dev/uinput` accessible. The Stage 10 administrator rule
was preserved by design and can continue granting access; active membership,
ACLs, other rules, or current node permissions can also contribute. Selective
removal and effective revocation after this correction still require physical
validation. No permission source is blindly reset.

The commands use udev's standard `udevadm` and fixed, Afsun-specific paths.
They do not run `udevadm test`: on the previously tested host that command
changed real device-node permissions despite its diagnostic framing. The
permission manager uses no wildcard input/hidraw grants and fails closed if
the verified identity or interface role cannot be expressed safely.

Package installation is unprivileged for a user-local `make install`, or uses
the normal package manager for an optional `.deb`. Neither path installs
permission rules, adds group membership, enrolls devices, or starts a daemon.
See the installation and rollback instructions in `docs/usage.md`.

## Stage 9 and 9.1 physical validation

The owner reports that Cyclic Bindings and Cycle Repeat were physically
validated. Cycle Repeat worked correctly, managed devices remained independent,
and settings persisted after rebuilding and reinstalling Afsun. This is
owner-reported physical evidence. It is separate from the automated test suite;
no timing measurements or additional device-specific results are inferred here.

## Process model

Afsun remains an ordinary per-user process. No setuid bit, ambient capability,
root daemon, systemd service, or desktop service is required. Permission setup
is an explicit administrator action performed once; the daemon, CLI, build,
test, and user-prefix install then run as the user. Configuration version 1
and existing device enrollment, profiles, bindings, cycle modes and identity
policies are unchanged.

An `afsun-input` group is the recommended access boundary. Rules grant mode
0660 to this group for only reviewed evdev interfaces that Afsun will manage,
required hidraw interfaces, and `/dev/uinput`. Do not grant the group every
`event*` or `hidraw*` node. For each device, inspect its udev attributes and
match stable model/serial/transport evidence plus the relevant interface role
where possible. For location-enrolled devices, a physical port selector is
acceptable only with the documented limitation that the same model at that
port can be indistinguishable. For the MOSART receiver, separately match its
keyboard and mouse interfaces; do not grant consumer-control/system-control
siblings unless a future driver requires them. For the remote, grant only the
verified remote keyboard event interface and its required HID interface.

Suggested rule form, to be adapted from `udevadm info --attribute-walk` for
the specific node (placeholders must be replaced and reviewed):

```udev
# One exact, verified evdev interface; do not use as a catch-all.
SUBSYSTEM=="input", KERNEL=="event*", ENV{ID_INPUT_KEYBOARD}=="1", ATTRS{idVendor}=="vvvv", ATTRS{idProduct}=="pppp", GROUP="afsun-input", MODE="0660"
# The pointer equivalent uses ENV{ID_INPUT_MOUSE}=="1". Add an exact
# interface/serial/location condition if the device exposes other functions.
# hidraw must likewise be limited to a verified interface, never all hidraw.
KERNEL=="uinput", GROUP="afsun-input", MODE="0660"
```

The packaged example contains only the uinput rule and comments; it deliberately
does not grant broad physical input access. A user who cannot write a safe
selector for a device should keep it unmanaged. A udev rule's presence is not
proof that its selectors are correct. Afsun does not change ACLs, groups,
permissions, kernel modules, pairing or rules itself.

## Security properties and tradeoffs

Reading an evdev keyboard node can reveal typed input. Reading hidraw can
reveal device reports and proprietary data. Membership in `afsun-input` is
therefore trusted-user access, not a harmless convenience. Writing `/dev/uinput`
can synthesize keyboard and pointer input into the session; restrict that node
to the same trusted group. The implementation opens/grabs only explicitly
enrolled and verified interfaces and keeps other physical functions outside
the session. Access rules must remain at least as narrow as that runtime
selection. No world-writable device node, setuid executable, broad `input`
group dependency, or automatic privilege escalation is used.

## Read-only doctor

`afsun doctor` checks the effective configuration file type, owner, mode and
read/write availability; private runtime directory and lock metadata; daemon
connectivity; uinput access; metadata-only supported input candidates; and
read access for the verified candidate nodes. It does not open devices, write
configuration, repair ownership, reload udev, or install permissions. A rule
file's existence is reported without claiming its contents are correct.

## Daemon lifecycle

A private per-user runtime directory contains the Unix socket and an owner-only
lock. The lock is acquired before stale socket cleanup or listener creation.
Startup refuses foreign or non-socket paths, and cleanup unlinks only the
socket inode created by that daemon. `afsun stop` requests graceful shutdown,
then waits for the socket to disappear and the daemon lock to become available.
The daemon exits its event loop, releases synthetic state, stops the fleet and
drops hardware sessions before removing the socket and releasing the lock. A
bounded timeout reports a shutdown failure rather than claiming success.

The runtime directory and filesystem lock work without a service manager.
Bluetooth pairing and adapter recovery remain the operating system's role.
`/dev/uinput` must be available from the kernel; on modular kernels an explicit
`modprobe uinput` may be needed.

## ACK05 Vendor Mode permission scope

Permission planning now follows the saved ACK05 `remote_mode`. Standard HID
keeps its existing targets. Explicit USB Vendor Mode adds the descriptor-
verified hidraw endpoint on interface 02 and constrains its rule with
`ATTRS{bInterfaceNumber}=="02"` plus the verified HID identity; the necessary
remote keyboard evdev interface remains separately identified. Bluetooth
Vendor Mode uses the already-connected BlueZ FFE0 service and the keyboard
evdev interface, so it adds no vendor hidraw rule. `permissions add` or
`repair` is still an explicit administrative operation; switching a driver
mode never changes system rules itself. Physical rule verification should
confirm the generated selector against the host's actual udev ancestry before
installation.
