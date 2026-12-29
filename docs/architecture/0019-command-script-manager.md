# Command and script manager

## Existing execution path

Named command bindings remain the existing `bash:NAME` action. A binding
resolves through the ordinary profile and device scopes, and the engine
returns that action to the daemon's `activity::Commands` dispatcher. This
document adds frontends and command-definition types around that dispatcher;
it does not add another remapping engine or execution path.

`Commands::new` disables dispatch unless the daemon was started explicitly
with `--allow-bash`. Simulation returns before storage access or process
creation. Authorized dispatch validates the stored name and private file,
spawns a child asynchronously, tracks up to eight direct children, and
reaps completed children during normal daemon service. Each name is limited
to one launch per 200 ms to bound repeated wheel or rapid-control triggers.
The engine's repeat validators continue to reject command actions for
Hold-to-Repeat and Cycle Repeat. Sequential macros reject command actions.

The daemon does not wait for command completion in its input loop. It passes
no input and discards stdout/stderr. Child applications that outlive their
launcher are not killed at daemon shutdown; Afsun neither waits indefinitely
for them nor signals arbitrary user processes. They run with the daemon
user's permissions and environment. `command run` is a separate, explicit,
foreground test as the current unprivileged user and reports the exit result.

## Private definitions

Definitions live in `$XDG_CONFIG_HOME/afsun/commands/`, defaulting to
`~/.config/afsun/commands/`. The directory must be owned by the current user
and private; files are mode 0600, regular files, and user-owned. Names are
restricted to 1–64 ASCII letters, digits, underscore, and hyphen. Writes use
a private same-directory temporary file, fsync, and atomic rename. Symlink
targets and unsafe ownership/modes are rejected. No files are imported or
executed automatically.

Legacy files created by `command set` are plain Bash source and remain
compatible. New definitions can be shell snippets, Bash scripts, Python
source, or an executable plus arguments. Non-legacy types store a short
`# afsun-command-kind:` header before the source. Shell and Bash run using
`/bin/bash`; Python runs with an optional `python3` interpreter. Program
arguments are parsed into argv without invoking a shell, so shell operators
and expansions are ordinary argument characters. This is not a general shell
quoting language.

## Management and binding references

CLI, Wizard, and TUI call the same `activity` storage and process helpers.
The Wizard and TUI save a `bash:NAME` action only through the existing
binding-scope operations. The action's effective source never changes the
chosen destination scope. The browser displays a command as `Run: NAME` and
type `Command`.

Reference inspection covers shared group buttons and remote center/dial
actions, global device bindings, and device-profile bindings. Rename and
delete are refused while references exist; the user must explicitly update
or remove those bindings first. Editing a body keeps its name and references.
This conservative rule avoids partial configuration rewrites and preserves
the binding's profile/device scope.

## Authorization and diagnostics

`afsun start` leaves named command execution disabled. `afsun start
--allow-bash` authorizes every saved named command for that one daemon
session, including commands that may be bound later. The TUI's restart option
states that scope and requires confirmation. No command runs merely because
authorization is enabled. TUI test runs require a second, command-specific
confirmation. No command runs during capture, previews, validation,
discovery, or simulation.

`afsun command status` and `afsun status` report whether the live session is
authorized and the number of tracked direct children. The report never
includes a private command body or process output.

Python is not an Afsun installation/runtime requirement. A selected Python
command fails clearly if the user has not installed `python3`. Commands that
launch graphical programs may need session variables present when the daemon
starts. Afsun does not grant privileges, invoke sudo, or change permissions.

