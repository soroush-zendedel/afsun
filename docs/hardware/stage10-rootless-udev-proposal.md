# Stage 10: owner-review udev proposal

Status: this repository file is a proposal, not an installed system file.
The owner later reports installing a corrected narrow USB remote hidraw rule
on the host. Afsun did not install or activate it. No device node was opened
to prepare this proposal. Event and hidraw names below are observation
references only; the proposed rules never match those numbers.

## Observed connected topology

`udevadm info --query=property` and `--attribute-walk` showed these current
USB event functions and interface properties. The Bluetooth row below is the
previously observed transport-specific state; USB and Bluetooth modes cannot
be active together:

| Function | Observed node (reference only) | Stable match evidence proposed |
|---|---|---|
| HP Business Slim Keyboard | event20 | USB 03f0:334a, keyboard role, interface 00, `ID_PATH` ending `<redacted host USB port>` |
| HP Optical Mouse | event11 | USB 03f0:094a, mouse role, interface 00, `ID_PATH` ending `<redacted host USB port>` |
| MOSART Keyboard | event4 | USB 062a:4101, keyboard role, interface 00, receiver `ID_PATH` ending `<redacted host USB port>` |
| MOSART Mouse | event5 | USB 062a:4101, mouse role, interface 01, receiver `ID_PATH` ending `<redacted host USB port>` |
| USB Shortcut Remote keyboard | keyboard event node (number omitted) | USB 28bd:0202, keyboard role, zero placeholder uniq, location `<redacted host USB port>` |
| Bluetooth Shortcut Remote keyboard (previous transport observation) | keyboard event node (number omitted) | bus 0005, 28bd:0202, `Shortcut Remote Keyboard`, HID/input uniq `<redacted Bluetooth address>` |

The connected USB remote has mouse event node (number omitted) as its mouse sibling, keyboard event node (number omitted) as the
keyboard, and stylus event node (number omitted) as the stylus/tablet function. The proposed keyboard
rule excludes mouse event node (number omitted) by role/name and stylus event node (number omitted) by interface path and role. The
Bluetooth stylus sibling was separately observed as stylus event node (number omitted) in Bluetooth mode
and is excluded by the Bluetooth keyboard name/role conditions. The earlier
Bluetooth mouse sibling is not a supported managed function in this proposal
and receives no Bluetooth event-node rule.

For the connected USB remote, Afsun discovery and sysfs ancestry agree on
keyboard event node (number omitted) as its verified keyboard and hidraw node (number omitted) as the raw report interface. Both
are under USB interface 00 at `ID_PATH=<redacted USB port path>`. The
mouse event node (number omitted) mouse shares the HID parent but does not have the keyboard role and is
not opened by Afsun's remote driver. Event10 is on USB interface 01 and is the
stylus/tablet function. HID descriptor sizes were 102 bytes for hidraw node (number omitted), 109
for hidraw4, and 36 for hidraw8; only hidraw node (number omitted) matches the verified remote
keyboard HID parent and the stored descriptor. The proposed USB raw selector
uses parent `HID_ID` plus `HID_PHYS=<redacted host HID physical path>`, not a hidraw
number, and excludes the input1/input2 siblings. The zero serial is a
placeholder, so this is a port-specific rule, not a serial identity.

The Bluetooth remote's hidraw parent exposes `HID_ID=0005:000028BD:00000202`
and `HID_UNIQ=<redacted Bluetooth address>` in its sysfs `uevent`. The parent has no
corresponding `/run/udev/data` database entry on this host. `udevadm info`
shows properties read from sysfs too, so seeing them in its output did not
prove that `IMPORT{parent}` could import them. The installed rule used
`IMPORT{parent}`; the child hidraw database has no imported HID properties
and `/dev/hidraw node (number omitted)` remains `root:root 0600`. This is the exact mismatch:
`IMPORT{parent}` reads the parent's udev database, while these values are
available only in its sysfs `uevent` here. The resulting hidraw node is still
`root:root 0600` with no group ACL, explaining the doctor's read failure.

The first and second corrections did not fix the rule. The owner installed
the second (`IMPORT{program}`) form, reloaded, tested, and triggered `change`;
hidraw node (number omitted) remained root:root 0600. The complete `udevadm test --action=change`
output reads `/etc/udev/rules.d/70-afsun-input.rules`, then runs unrelated
`hwdb` and `fido_id` imports, but contains no Afsun `cat` process and no Afsun
GROUP/MODE lines. For the USB rule, `SUBSYSTEM=="hidraw"` and
`KERNEL=="hidraw*"` are true (`SUBSYSTEM=hidraw`, `DEVNAME=/dev/hidraw node (number omitted)`).
The first failing predicate is `ENV{HID_ID}`: it is absent from the child
event properties at match time. The import and HID_ID/HID_PHYS predicates
were on the same rule, so udev rejected the rule before running its import.
The same ordering problem affected both the earlier file import and this
program import; the previous `%p` diagnosis was incorrect.

The installed rule has no ACTION condition, so both add and change events
qualify. Rule-order inspection found no later hidraw GROUP or MODE assignment
that overrides this file; `70-uaccess.rules` only adds tags for unrelated
properties. The device ancestry is correct: hidraw node (number omitted)'s `device` symlink
resolves to the HID parent, and that parent's live `uevent` contains
`HID_ID=0003:000028BD:00000202` and
`HID_PHYS=<redacted host HID physical path>`.

The proposed correction separates property import from the rules that test
the imported values. A model-scoped rule first imports the HID parent uevent;
the following rule then tests exact HID_ID and HID_PHYS/HID_UNIQ and assigns
GROUP/MODE. I validated the full proposed file with `udevadm test` in a
private mount namespace, overlaying only the test rule and test udev database.
For hidraw node (number omitted) the complete trace showed `/bin/cat` reading the resolved
`.../hidraw node (number omitted)/device/uevent`, outputting the expected HID_ID and HID_PHYS,
then the assignment rule logging `GROUP 984` and `MODE 0660`. Across all
eight currently connected hidraw nodes, only hidraw node (number omitted) reached those assignment
lines; remote siblings hidraw4/input1 and hidraw5/input2 and all other nodes
did not.

Important: `udevadm test` is not permission-read-only on this host. Although
the rules and udev database were isolated in a private mount namespace, the
test applied the matching GROUP/MODE to the real `/dev/hidraw node (number omitted)`. I restored
its observed prior state (`root:root 0600`) immediately and verified it with
`stat`. Do not run this test as a harmless dry-run. The assignment trace is
strong rule-engine evidence, but the live permission remains unchanged until
the owner applies the approved rule.

I also tested a direct selector using the USB interface parent
`KERNELS=="1-7:1.0"`, `SUBSYSTEMS=="usb"`, driver `usbhid`, and
`bInterfaceNumber=="00"`. It matched hidraw node (number omitted) only among those eight current
nodes, but adding `idVendor`/`idProduct` from the USB-device ancestor to the
same rule prevented the assignment: udev requires parent-matching keys in a
rule to refer to one and the same ancestor, while bInterfaceNumber is on
`1-7:1.0` and idVendor/idProduct are on `1-7`. The location/interface-only
selector also cannot verify the model if another device is later plugged
into that port. The split imported-property check preserves both model and
physical-function checks without granting sibling interfaces access.

The Bluetooth branch remains transport-specific and uses the observed
HID_UNIQ after the separate import. Its current physical rule-engine match
was not tested because the remote is presently in USB mode. The Bluetooth
address is evidence for this pairing, not a guarantee across adapter,
firmware, pairing or address-randomization changes. A changed value fails
closed and requires rule review.

## Proposed file

Review [`70-afsun-input.rules.proposed`](../../packaging/udev/70-afsun-input.rules.proposed).
It grants only the four original USB event functions, the verified Bluetooth
keyboard and its uniquely observed hidraw parent, the USB remote keyboard and
its paired hidraw interface, and `/dev/uinput`. USB input
selectors include model, interface role and physical `ID_PATH`, matching the
owner's location enrollments. The USB remote serial is all zeroes; its USB
input/hidraw rules therefore use the current port path and associated HID
physical path. Moving a location-enrolled device to another port makes the
rule stop applying until reviewed selectors are updated. An identical
replacement at the enrolled port can receive the same access and is an
inherent location-identity limitation. `ATTRS{bInterfaceNumber}` confirms the
separate MOSART function number; the other conditions are udev event
properties. Bluetooth `ATTRS` fields come from the same input parent.

The proposed file is not a package default and has not been installed. Before
installation on another Ubuntu release, check `udevadm --version` and its
local `man 7 udev`, then run `udevadm verify
packaging/udev/70-afsun-input.rules.proposed`. The corrected pair has been
tested against the current USB topology as described above. After owner
approval and installation, a targeted `change` event is sufficient; no USB
reconnection is needed. Note that `udevadm test` may itself apply matching
GROUP/MODE values to the device node. Verify access through `afsun doctor`.
No broad
`input` group, wildcard event/hidraw permissions, ACL changes, setuid, or
permissions for unrelated devices are proposed.

## Apply the hidraw correction without rebooting (owner action only)

The commands below are prepared for owner review and were not run. First
confirm hidraw node (number omitted) is still the Shortcut Remote's verified USB report interface.
The corrected rule pair has already been exercised against the current sysfs
topology in the isolated test described above. Do not use `udevadm test` as a
dry-run: on this host it can immediately apply matching GROUP/MODE to the real
node. After the owner approves installing the rules, trigger only hidraw node (number omitted).
No physical USB reconnection should be needed because the rule has no ACTION
restriction and a targeted change event is sufficient.

```sh
sudo cp -a /etc/udev/rules.d/70-afsun-input.rules \
  /etc/udev/rules.d/70-afsun-input.rules.before-program-import
sudo install -o root -g root -m 0644 \
  packaging/udev/70-afsun-input.rules.proposed \
  /etc/udev/rules.d/70-afsun-input.rules
sudo udevadm control --reload-rules
sudo udevadm trigger --action=change --subsystem-match=hidraw --sysname-match=hidraw node (number omitted)
sudo udevadm settle
```

Then verify as the regular user:

```sh
stat -c '%A %a %U:%G %n' /dev/hidraw node (number omitted)
getfacl -p /dev/hidraw node (number omitted)
afsun doctor
```

Expected: `/dev/hidraw node (number omitted)` is `root:afsun-input` mode `0660`, its ACL grants
group read/write, and doctor reports the remote HID interface available. Do
not use `chmod` or `setfacl` as a workaround.

To restore the previous file without rebooting:

```sh
sudo install -o root -g root -m 0644 \
  /etc/udev/rules.d/70-afsun-input.rules.before-program-import \
  /etc/udev/rules.d/70-afsun-input.rules
sudo udevadm control --reload-rules
sudo udevadm trigger --action=change --subsystem-match=hidraw --sysname-match=hidraw node (number omitted)
sudo udevadm settle
```

## Ubuntu installation (owner action only)

From the repository, after reviewing the proposed selectors, run as the owner. These
commands were not run during preparation:

```sh
getent group afsun-input >/dev/null || sudo groupadd --system afsun-input
sudo usermod -aG afsun-input "$USER"
sudo install -o root -g root -m 0644 \
  packaging/udev/70-afsun-input.rules.proposed \
  /etc/udev/rules.d/70-afsun-input.rules
sudo udevadm control --reload-rules
```

Reconnect only the listed devices to apply the rules, then log out and back in
so the new group membership reaches the session. `/dev/uinput` already exists
on this host; if absent on another Ubuntu install, check kernel support and
load the module explicitly with `sudo modprobe uinput`. No service manager is
needed.

## Verify

Run these as the regular user after reconnecting:

```sh
id
afsun doctor
stat -c '%U:%G %a %n' /dev/input/event* /dev/hidraw* /dev/uinput
getfacl /dev/input/event20 /dev/input/event11 /dev/input/event4 /dev/input/event5 \
  /dev/input/keyboard event node (number omitted) /dev/hidraw node (number omitted) /dev/uinput
```

`afsun doctor` should report read access for the intended verified event
functions and the remote hidraw interface for the currently active transport
(USB or Bluetooth), and read/write access for uinput.
The rules must leave the Bluetooth stylus/mouse, USB remote mouse and stylus,
MOSART hidraw functions and unmanaged event siblings, HP keyboard consumer
control/system-control siblings, other USB input nodes, and unrelated hidraw
nodes inaccessible to `afsun-input`.
Inspect the actual current node names again before relying on the illustrative
`stat`/`getfacl` paths. Then preview and explicitly enable devices; use
`afsun start` without sudo.

## Owner-confirmed Stage 10 result

After the final udev investigation and correction, the owner reports that
`afsun-input` membership was active, `/dev/uinput` read/write access worked,
five intended evdev interfaces were readable, and the USB Shortcut Remote's
verified hidraw interface became readable. The owner also confirmed correct
configuration ownership and independent 10 ms USB and 200 ms Bluetooth remote
reversal settings with a shared profile. These are owner-reported physical
results, not tests of the Stage 11 rule generator. The Bluetooth 200 ms value
is specific to the owner's setup and is not a default.

The owner additionally reported that a Bluetooth disconnect released a
synthetic Ctrl key, but that one reconnection required toggling the host
controller. The cause was unresolved. No automatic adapter reset or pairing
change is part of Afsun.

## Roll back

Stop Afsun and remove only the installed file; reconnect devices to restore
the distro's default node permissions. Remove membership only if this setup
added it. Do not remove a pre-existing group used elsewhere.

```sh
afsun stop
sudo rm -- /etc/udev/rules.d/70-afsun-input.rules
sudo udevadm control --reload-rules
# Disconnect/reconnect the listed devices, then:
sudo gpasswd -d "$USER" afsun-input
```

Log out and back in after removing membership. The proposal does not create
ACLs or change ownership, so no recursive permission cleanup is required.
