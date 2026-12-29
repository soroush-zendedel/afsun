# Optional native system notifications

Afsun can send brief, optional state feedback over the current user's
\`org.freedesktop.Notifications\` D-Bus service. The notification daemon is
provided and rendered by the desktop environment. Afsun does not start one,
render popups, or depend on a compositor or graphical toolkit.

## Runtime design

\`notifications::Notifier\` is a small boundary around a bounded queue and a
worker thread. The daemon enqueues notices without waiting for D-Bus. The
worker makes bounded method calls through the user's session bus, asks for a
transient notification, requests the configured expiry, and remembers
replacement IDs per device/event key. A missing bus/service or timed-out call
is discarded quietly; a later event retries with a fresh connection. Daemon
shutdown does not join the notification worker, and the worker's D-Bus method
timeout bounds its remaining work.

Only confirmed profile, group, and dial-mode transitions produce the default
events. No-op selections and failed operations do not. Optional connection,
macro completion, and command launch-success events are off by default.
Command launch failures are on by default when notifications are enabled.
Bodies use fixed state labels only: no IDs, script or macro contents, typed
text, command output, paths, or secrets are sent.

## Configuration

Notifications are disabled for old and new configurations. The optional
\`[notifications]\` table is part of version 1 and omitted when it contains only
default values:

\`\`\`toml
[notifications]
enabled = true
profile_changes = true
group_changes = true
dial_mode_changes = true
connection_changes = false
command_failures = true
macro_events = false
command_successes = false
duration_ms = 2000
\`\`\`

Duration validates to 250–10000 ms. The external service may apply its own
expiration and presentation policy.

## Limitations

Notifications are feedback only. They are unavailable in headless sessions
without the relevant user session bus and service, but remapping, commands,
macros, and shutdown continue normally. Delivery can be dropped when the
bounded queue is full or the service is unavailable. The requested expiration
and replacement behavior depend on the notification service implementation.
