# 0021. Hardware-bound external input

Experimental API introduced in v0.1.0-alpha.3. The alpha.2 release is unchanged.

**Physical presence is required to maintain hardware-bound external input
authorization. Physical absence revokes that authorization.** Afsun also
requires saved permission and a new human approval for each connection.

## Roles and evidence

The optional version 1 root key `external_keyboard` lists saved device IDs.
It defaults to an empty set and is omitted when empty. An unknown ID fails
validation. Forgetting a device removes its permission. An example entry for
a synthetic USB keyboard with serial `first` is

```toml
external_keyboard = ["0003-abcd-1234-s6669727374"]
```

The device must also have a corresponding saved record. Its `enabled` flag
controls ordinary remapping independently. External enrollment reuses
validated identity, driver, location consent and atomic config publication.
It preserves any existing remapping choice and saves new devices with
remapping off. As with ordinary enrollment, the first saved device selects
managed mode, replacing legacy automatic remote selection. Use the existing
managed configuration for this experiment. Keep a backup before opting in.
An alpha.2 executable rejects the new optional field. Disable external
permissions before sharing a file with that executable.

Authorization uses only inventory metadata and, for Bluetooth, a read-only
connection check. It requires no evdev or hidraw acquisition, grab, keystroke
observation, pairing, driver changes or new permissions. The live daemon
still requires its usual uinput access. Simulation exposes no client socket.
Ordinary remapping, if separately enabled, retains its existing device access.
The optional text interruption policy in decision 0022 additionally needs
a working press source on that device. Only the operator can enable it.

- The same [managed verification](0004-managed-devices.md) checks model,
  identity, function and driver. Missing or duplicate evidence, incomplete
  inventory (even an unrelated scan error), a changed driver or a failed
  scan prevents a grant or retires it. Sysfs input paths and inode numbers
  are compared only within a connection to catch re-enumeration between
  scans. No event number is saved. Identity evidence in IDs is reversible.
- USB serials can be cloned. A location ID requires explicit consent and
  identifies a model at one port. An identical replacement can be
  indistinguishable. For a supported USB wireless receiver the authorization
  device is the USB receiver. Individual radio peripherals can disappear
  without removing it. There is no automatic switch to another transport,
  identity policy or fallback device.
- Bluetooth support is limited to the existing verified
  [0005:28bd:0202 HID topology](0007-wireless-transports.md). Matching
  HID_UNIQ, input address, descriptor, keyboard capabilities and raw sibling
  are required. While a request is pending or active, one observer also
  requires a unique matching BlueZ candidate and a matching address. It
  reads Device1.Connected with the existing bounded, uncached property
  proxy at roughly 500 ms intervals. The observer never activates GATT.
  Approval waits for confirmation. Failure, observer loss or a sample older
  than two seconds invalidates the grant. Slow discovery cannot block the
  daemon. A previous observer still exiting can cause `bluetooth_busy`.
  Re-pairing or address rotation may require explicit new enrollment.

Identifiers are spoofable. Presence is a condition, never cryptographic
proof. A link flap invisible to Linux or entirely between observations with
unchanged connection evidence cannot be reliably detected. Battery removal
may take time to reach BlueZ. No physical timing or compatibility claim is
made for this stage.

## Trust boundary

The live daemon listens on `$XDG_RUNTIME_DIR/afsun/external.sock` only with
a configured permission. The fallback is `~/.cache/afsun/external.sock`.
The socket is mode 0600 under the existing private runtime directory.
The lifecycle lock protects stale socket replacement and cleanup checks
ownership and inode. The daemon keeps the administrative text protocol on
`control.sock`. A separate parser and endpoint make it possible to give a
container only the client interface, with no administrative request routing.

A person compares a daemon-generated random 128-bit request code shown by
the intended client and the trusted CLI or TUI. Approval must name that
device and code on the control socket. The code only correlates the pending
connection. It grants no authority on the external socket. A new random
session ID issued after approval prevents pre-submitted input from using a
later grant. A PID from SO_PEERCRED helps inspection but can be reused.
The connection itself can be passed to another process. Approval trusts the
holder of that connection for the entire session.

An unrestricted process running as the same user may already be able to
reach the control socket, modify files, or open uinput. This design cannot
enforce isolation from such a process. For RaviOS, independently confine
the client, map a socket-compatible identity and bind-mount just the
external socket inode at a private path. Provide only the selected ID.
Exclude the parent directory, control socket, host configuration, host
process access, device nodes including /dev/uinput, desktop control sockets
and host buses. Refresh the mount when the socket is recreated. The host
operator retains the approval path. Container enforcement remains external.

**Global keyboard output can operate any focused application, including a
terminal.** A client can indirectly type shell commands or invoke shortcuts.
There is no focus restriction or application sandbox. Physical and virtual
modifiers can interact at the desktop. Ordinary keyboard grants ignore
physical input. The operator can enable text interruption on the selected
device. The protocol provides no input reading, commands (including
named Bash), settings changes, raw event injection, profiles, timers, macro
scheduling, pointer or stylus access. `--allow-bash` has no effect here.

## Protocol v1

Use a connected Unix stream with one UTF-8 JSON object per LF-terminated
line. Wait for each reply. Keep the write side open. One client at a time
may be pending or active across all devices. The daemon processes one frame
per poll turn and holds at most one incomplete request. Keyboard operations
are synchronous. [Native text streaming](0022-native-text-streaming.md) adds
a separate text grant with one bounded chunk and two ordered replies. Maximum line length is 2048 bytes including LF. Coalesced
requests are rejected. The kernel socket buffers are bounded. Replies are
nonblocking. Slow readers lose their grant. The daemon allows 32 parsed
keyboard and control operations per one-second window across connections. Close and cancel are
always available. Pending clients expire 60 seconds after acceptance.

A sample exchange uses the fixture ID above. Send

```json
{"v":1,"op":"open","capability":"keyboard","device":"0003-abcd-1234-s6669727374"}
```

Read a pending reply. Wait for a second line after the operator runs
`afsun external approve 0003-abcd-1234-s6669727374 00000000000000000000000000000001`.
These codes are illustrative. Use the actual returned values.

```json
{"v":1,"ok":true,"pending":"00000000000000000000000000000001"}
{"v":1,"ok":true,"session":"00000000000000000000000000000002","capabilities":["keyboard"]}
```

Send each of these separately, using the granted session ID.

```json
{"v":1,"op":"capabilities","session":"00000000000000000000000000000002"}
{"v":1,"op":"tap","session":"00000000000000000000000000000002","key":"A"}
{"v":1,"op":"press","session":"00000000000000000000000000000002","key":"B"}
{"v":1,"op":"release","session":"00000000000000000000000000000002","key":"B"}
{"v":1,"op":"shortcut","session":"00000000000000000000000000000002","keys":"Shift+C"}
{"v":1,"op":"release_all","session":"00000000000000000000000000000002"}
{"v":1,"op":"close"}
```

The query returns `{"v":1,"ok":true,"capabilities":["keyboard"]}`.
Successful key operations return `{"v":1,"ok":true}`. Close or
`{"v":1,"op":"cancel"}` ends this connection with
`{"v":1,"ok":true,"closed":true}`, including while pending.
Afsun accepts only supported keyboard keys from its action parser.
A shortcut is a pulse of 2–8 distinct keys, modifiers first and reverse
release order. An already held key cannot be pressed or pulsed again.
Release requires ownership. The client can hold a modifier separately
and tap another key. Linux layout and repeat settings still apply.

Errors are terminal. An example unsolicited disconnect response is
`{"v":1,"ok":false,"error":"authorization_revoked"}`. Other errors include
`busy`, `disabled`, `device_unavailable`, `unauthorized`, `approval_timeout`,
`capability_denied`, `invalid_request`, `unsupported_version`,
`message_too_large`, `queue_full`, `rate_limit`, `stale_session`,
`invalid_key`, `already_held`, `not_held` and `virtual_keyboard_unavailable`.
Treat EOF, write failure and timeout as loss of authority. Never replay
work automatically. A success means submission succeeded. It cannot
confirm desktop delivery, especially while a newly created device is
being discovered.

## Ordering and costs

The existing poll thread processes physical events and administrative IPC
before external requests. The regular one-second fleet inventory checks
pending and active bindings. The daemon revalidates inventory on open,
approval and before each authorized operation. This favors detection over
throughput. Scan cost depends on the host. There is a time window between
the final check and an already executing key operation. Revocation removes
the client and its buffer first, attempts every held release in reverse
order, then drops the dedicated Afsun external keyboard before reporting
the error. Client exit, cancellation, output failure, disable, forget and
shutdown use the same path. A failed write cannot guarantee delivery of a
release. Destruction closes the handle even on failure. No grant survives
reconnect or daemon restart. Normal Engine and Fleet ownership remain
separate. Shutdown retains [release before transport teardown](0016-daemon-shutdown.md).
Optional notifications use fixed messages without hardware IDs or key data.

For measurements use `status --json` and read `external_access[].last_cleanup`
after disconnect, before another session ends or the policy is removed.
Record an independent physical loss marker on the same CLOCK_MONOTONIC
timeline. Subtract it from `detected_monotonic_ns` for detection delay,
including kernel, BlueZ and daemon observation time. `revoke_ns` spans entry
into cleanup through detaching the client and binding.
`release_and_destroy_ns` spans release attempts and closing the keyboard.
These host durations exclude compositor delivery. Shutdown discards the
in-memory record. Record uncertainties in the physical marker separately.

## Scope of future work

Streaming adapters, musical performance clients, artistic stroke planning,
language models and orchestration belong in clients. Future capability
decisions could cover normalized relative movement, buttons, wheels,
stylus/tablet output, simultaneous independent sessions and RaviOS grant
management. Each needs its own validation, lifecycle and ownership rules.
No such permissions are negotiated in v1.

## Owner-reported Stage 18 physical validation

The owner reports that the Python client requested authorization, the user
approved it, and the dedicated keyboard typed `abC` with working Shift
handling. Normal session closure succeeded. Bluetooth remote disconnection
revoked authorization, destroyed the associated virtual keyboard and returned
the session count to zero. Reconnection was tested successfully. The ordinary
keyboard and mouse continued operating, with no stuck keys or observed
problems. These are owner observations, separate from automated fixture
results. No physical latency measurements or additional hardware coverage
were reported.

## Stage 19 streaming consumer

`examples/keyboard_stream.py` is an independently replaceable text adapter.
It uses the existing JSON socket protocol and requires manual approval. Its
standard-library transport follows the reference example with bounded reads,
reply validation and socket readiness monitoring during all waits. This
additional monitoring is necessary for revocation while stdin is idle or a
focus delay is active. The original demonstration remains unchanged. No Rust
runtime changes or API defects were needed. Each ASCII character is one
validated tap or Shift shortcut, with no pending daemon sequence. The adapter
keeps at most 256 input bytes plus incremental decoder state (at most three
incomplete UTF-8 bytes), one decoded chunk, one API request and a bounded
2048-byte reply. OS pipe and socket buffers are additional bounded transport
storage. Already emitted text cannot be recalled after an error.
External language models may later pipe UTF-8 into the same client. Generation,
tokens, provider APIs and decisions remain outside Afsun and this adapter.


## Alpha.3 stabilization

Owner-reported Stage 19 streaming and local Qwen/llama.cpp integration evidence
is preserved in [the release validation record](../releases/v0.1.0-alpha.3-validation.md).
The optional local SSE producer is independent of the keyboard client and
requires neither model downloads nor inference inside Afsun. A manual SIGUSR1
start gate allows approval before the HTTP request begins. The audit, remaining
physical checks, historical measurements and test coverage are in that record.
The mechanism revokes the specific controlled input capability. It provides
neither a universal AI kill switch nor comprehensive sandboxing.
