# First-run setup, permissions and installation

## First-run contract

`afsun setup` is a regular-user CLI. It discovers current inventory and
verifies each candidate through the existing driver architecture. It shows
only functions for which identity and interface checks succeeded, including
receiver-bound logical keyboard and mouse functions separately. It requests a
numbered selection, prints the complete proposed Afsun rule file, explains
keyboard privacy and synthetic-input risk, and requires confirmation before
any administrative command. Cancel or EOF leaves system permissions
unchanged. After permission setup, a second explicit prompt can save selected
devices as enabled managed devices. A location-based device requires the
existing separate location warning and confirmation. Declining either prompt
leaves that device unmanaged. Setup creates a private version 1 configuration
only if the configured path is absent; a private regular file owned by the
user is kept byte-for-byte. It never starts the daemon.

## Rule generation

The permission plan is an in-memory projection of a freshly scanned, verified
device and interface. The generated file is
`/etc/udev/rules.d/71-afsun-managed.rules`, the only system rule path managed
by these commands. Stable selectors are:

1. verified non-placeholder serial evidence where udev exposes the same value;
2. a verified Bluetooth input/HID identity, model and unique identifier; or
3. an explicitly accepted USB location identity, model, input role and
   interface name.

The generator rejects ambiguous inventory, incomplete evidence, unsafe udev
text and unsupported interfaces. It does not persist event or hidraw node
names. A receiver creates separate keyboard/mouse plans, so consumer-control,
system-control, tablet and other sibling interfaces receive no rule. A remote
raw-HID rule imports properties in a model-scoped rule, then applies the exact
HID_ID plus HID_UNIQ/HID_PHYS condition in a later rule. This split is
intentional: udev conditions on parent attributes must match one ancestor,
and the host investigation demonstrated that HID uevent values are not
necessarily available through `IMPORT{parent}`. No `udevadm test` is used;
on the validated host its behavior changed live device-node permissions.

Rules assign mode 0660 to `afsun-input`. The group can read selected physical
input and write `/dev/uinput`; its members are trusted with typed input and
system-wide injection. There is no world-writable fallback, setuid, broad
input/hidraw wildcard, service-manager requirement or automatic permission
installation. If udev or reliable identity evidence is unavailable, the
candidate remains unavailable for managed rootless access.

## Permission command lifecycle

- `permissions status` reads group, managed-file and access state.
- `permissions add` re-scans and merges new identities into the marked Afsun
  file; an existing device section is not duplicated. Disconnected sections
  are retained. If the file and measured access already match the selection,
  no privileged update is requested.
- `permissions repair` validates the existing file, reloads udev and triggers
  change only at current verified sysfs paths; it does not rewrite sections,
  including sections for disconnected devices.
- `permissions remove [DEVICE_ID ...]` removes only the selected marked device
  sections, including saved sections for disconnected devices. It preserves
  unselected sections and the shared `/dev/uinput` rule.
- `permissions remove --all` is the separate explicit operation that removes
  the marked file, including its uinput rule. Neither operation removes the
  group, membership, configuration, or separate administrator rules such as a
  manual Stage 10 `70-...` file.

Device sections are kept before the shared uinput block when adding new
entries. Removal parsing also recognizes device sections after that block,
because older merged files could append a re-added device after uinput. The
removal operation carries its own intent and selected ID set; the add-side
hardware-access no-op optimization is never applied to a removal. Before
success is reported, Afsun compares the complete installed rule file with the
desired contents and verifies that every selected ID is absent.

Rule removal is not proof of effective permission revocation. udev may leave
current node ownership/mode or ACL state in place, active group membership may
still grant access, and another administrator rule may still match. Before
removal Afsun refuses to proceed if the daemon is reachable, so managed
sessions release their handles first. It reloads udev and refreshes only
currently connected selected interfaces (and uinput for `--all`), then checks
effective access for the current login. Still-readable devices and uinput are
reported as accessible; disconnected or no-longer-verified devices are
reported as unverified until they can be checked again. Afsun never chmods
nodes or removes ACLs to force revocation.
The owner previously observed all five input functions and uinput remain
accessible after the managed Stage 11 file was removed. The separate Stage 10
administrator rule is intentionally preserved and can continue granting that
access; retained node state or other policy may also contribute, so the exact
source must be checked on the host.

Administrative actions use fixed executable paths and argument vectors, not a
shell, and are reached only after preview/confirmation. The destination is
fixed. Existing destination metadata is inspected without following symlinks;
only an Afsun-marked root-owned regular file with safe permissions can be
replaced or removed. User staging is created with mode 0700 and the staged
rule file with mode 0600. udev is reloaded and only planned live interfaces
are refreshed. Newly added group membership needs a new login. No automatic
rollback removes an existing group or account membership because it may be
shared with other administrator policy; the permission rule itself can be
removed using the command above.

## Packaging

`make install`/`make uninstall` manage the user prefix (default `~/.local`)
and never touch user configuration, cache or state. `make package` creates a
native Linux tar archive. `make deb` stages a Debian package for the native
architecture. Packages contain the executable, configuration example and
operator documentation only. They have no maintainer scripts, udev rules,
group changes or service enablement. Package installation does not enroll
devices. A user who wants live input first runs `afsun setup` and confirms the
separate permission plan. Neither package format is published by this stage.

## Validation boundary

Rule builders and selection, refusal, merge, configuration-preservation,
selective removal, cancellation, and managed-target safety paths have offline
tests. They do not prove selectors match another distribution's udev database
or a device's future topology. The owner reports successful Stage 11/11.1 interactive setup, automatic USB
and Bluetooth permission generation, and rootless operation for the USB
keyboard, USB mouse, MOSART receiver functions, and Bluetooth remote. Selective
removal and repeated remove/add/remove succeeded; HP mouse access was revoked
after physical reconnection. Existing settings and independent configurations
were preserved, and the MOSART keyboard recovered from the protective
"release all keys before input grab" state. All five connected functions were
reported active. Re-enrollment of the USB remote permission in the current
managed rule set remains unverified. These are owner-reported physical results,
separate from automated evidence. The earlier failed removal observation is
retained as the reason effective access is checked rather than inferred from
rule-file deletion. Package installation and rollback still need target-system
validation. Do not use `udevadm test` on a live host to substitute for that
pass.
