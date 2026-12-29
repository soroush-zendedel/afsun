# Per-device profiles and binding resolution

## Purpose

Stage 15 adds independent profile collections and profile-specific overrides
without replacing shared profile definitions or changing the meaning of
existing global device configuration. A device can use the same shared
profile as another device while selecting it independently and overriding
individual controls only for itself in one profile.

## Configuration model

`SavedDevice.profile` remains the saved active profile. Optional
`SavedDevice.profile_order` stores that device's ordered `profile.next` /
`profile.previous` sequence. An empty/missing order is the version 1 legacy
form and means all shared profiles remain selectable. Newly enrolled devices
start with only the then-active profile in their new order. Creating a shared
profile does not assign it to existing devices.

`SavedDevice.bindings`, `repeat`, `cycles`, cycle policies, group, dial and
reversal settings keep their existing global-device meaning. Optional
`profile_overrides` maps a shared profile name to `DeviceProfileOverride`.
That structure contains per-control bindings, explicit cycle disables,
repeat/cycle policies, and supported group, dial and reversal values. Driver
mode, identity, enrollment and permissions are still device-level.

Configuration version remains 1. Old entries deserialize with empty profile
order and no profile overrides, so their effective behavior is unchanged.
The legacy global device fields are not migrated or silently recast as
profile-scoped fields. Removing an association preserves its profile override
for a possible later re-add. Shared profile deletion is refused while saved
devices reference its active selection, order or overrides.

## Resolution

For a physical control or supported setting the effective precedence is:

1. Device-profile override for the selected profile.
2. Global device override, applying across all profiles.
3. Shared binding/setting in the selected profile and group.
4. Native passthrough or the established application default.

The literal `disabled` binding is a value at its scope. It shadows lower
scopes. Removing the override reveals the next lower scope. Cycle disable is
stored separately from removing a cycle override so an inherited cycle can be
explicitly suppressed. Repeat and cycle settings are resolved with the
effective action/cycle and validated together; conflicting Hold-to-Repeat and
cycle policies are rejected.

Shared definitions remain common to every assigned device that does not
override them. A device-profile edit changes only one saved device. The
interactive Wizard and TUI default binding writes to the selected
device/profile. The effective source shown in the browser is informational; it
does not determine the destination of an edit. The user can deliberately
choose the global device scope or shared profile scope. A shared change names
the devices assigned to and inheriting that profile/group and requires
confirmation. The TUI has a separate all-profile device binding browser for
permanent controls such as profile navigation.

## Runtime and profile navigation

Every Fleet slot already owns an independent Engine. Its effective Config is
constructed from the shared profiles and only that slot's SavedDevice
overrides. `Engine::names("profile")` uses that device's profile order; the
legacy empty list resolves to the full shared profile list. `profile.next`
and `profile.previous` therefore wrap independently per device.

Switching profile uses the current engine rather than reopening hardware.
The existing engine switch path releases synthetic held controls, clears
repeat timers and runtime cycle positions, resets dial filtering, and then
selects the target profile. Profile group/mode, bindings and supported
per-profile filter values are already resolved in that Engine config. The
daemon persists a successful active-profile transition on that device; a
failure is surfaced in daemon diagnostics and does not rewrite other device
settings. Reconnect and daemon restart construct a fresh Engine from the
saved profile selection.

Global device bindings remain usable in every profile, which is the intended
place for permanent navigation controls such as K9=`profile.next` and
K10=`profile.previous`. The Wizard warns when a profile-specific binding
would shadow such a global navigation action. A user can still make that
choice explicitly.

## Frontends

The CLI adds device profile list/add/remove/order operations, profile-scoped
binding/repeat/cycle/settings operations, and profile/shared binding scopes.
Existing `devices bind`, `unbind`, `disable-binding`, and device settings
commands retain global-device semantics. The TUI profile manager edits device
association/order independently of shared profile creation, duplication and
rename. Its binding browser can inspect any assigned profile without making
it active, and labels shared, global-device and device-profile sources.

The Wizard captures the original normalized physical control using the
selected active session. The TUI can pass its viewed profile to the Wizard;
the daemon resolves that profile from saved configuration without activating
it. The Wizard displays effective source, active profile, viewed profile, and
destination separately. It previews the chosen scope and action before
calling the existing validated atomic device operation. Cancellation does not
persist. A profile-specific setting can be edited without activating the
profile through the profile settings path. Runtime Fleet configuration
updates the selected device's effective profile definitions in place, so an
inactive profile edit remains dormant until selected, while an active profile
edit applies immediately without reopening hardware.

## Validation and limitations

Offline tests cover three-scope precedence, explicit disable and inheritance,
device-local profile order, profile switching and wraparound, independent
Fleet slots, persisted scoped CLI edits, TUI source labels, shared profile
compatibility, repeat/cycle resolution and profile-specific settings.
Physical verification remains necessary for the owner's intended workflows.
There is no automatic foreground-application detection, and Afsun does not
switch profiles based on application focus.

## Owner-reported physical validation

The owner reported successful physical validation of Stage 15 and 15.1:
profile switching and profile-scoped binding edits behaved as expected on the
tested devices. In particular, editing a viewed profile remained scoped to
that device/profile and did not disturb another active profile. This is
owner-reported hardware evidence; automated Fleet tests are recorded
separately and do not establish compatibility with untested hardware.
