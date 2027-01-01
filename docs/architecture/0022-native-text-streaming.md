# 0022. Native text streaming

**Experimental, Stage 21.** A producer supplies literal text. Afsun handles
layout conversion, timing and execution. [Decision 0021](0021-hardware-bound-external-input.md)
defines the physical authorization, isolation and teardown rules. The
existing keyboard client needs no changes. No model or Python runtime runs
inside Afsun.

## Session and wire protocol

Use the external Unix stream at `$XDG_RUNTIME_DIR/afsun/external.sock`
(fallback `~/.cache/afsun/external.sock`). Send one UTF-8 JSON object per
line with LF, at most 2048 bytes including LF. Keep both directions open.
A client without access to the administrative endpoint can request a session.
Only the trusted operator can approve one. At most one connection can be
pending or authorized across both capabilities.

Start with one of these alternatives.

```json
{"v":1,"op":"open","capability":"text"}
{"v":1,"op":"open","capability":"text","device":"DEVICE_ID","layout":"fa"}
```

Omit either override independently. The optional version 1 configuration
map `streaming` stores settings by enrolled ID. A single default can be
selected among devices with explicit external keyboard permission. Absence
of a default gives `no_default_device`. A disabled, missing, ambiguous or
changed device cannot be used. There is no search for a substitute.
Default selection affects new requests only. Disabling external access or
forgetting the device clears its settings. Normal remapping is independent.

The first reply correlates the request. Compare the code, device, capability,
layout and client in the trusted UI. Use `afsun external approve ID CODE`
within 60 seconds of connection. The second reply grants the session on
that connection. Here and below CODE and SESSION stand for fresh values.

```json
{"v":1,"ok":true,"pending":"CODE"}
{"v":1,"ok":true,"session":"SESSION","capabilities":["text"],"layout":"us","layouts":["us","fa"],"pace":{"mode":"native"},"newline":false,"tab":false,"stop_on_press":false,"max_chars":64,"max_line_bytes":2048,"max_in_flight":1,"chunks_per_second":256}
```

Between chunks, `{"v":1,"op":"capabilities","session":"SESSION"}` returns the
current grant details without the session ID. A text grant has no raw key
operations. A keyboard grant has no text operation. Neither grants commands,
physical input access or policy edits.

Send one request and read **two** ordered replies, illustrated below.

```json
{"v":1,"op":"text","session":"SESSION","text":"Hello"}
{"v":1,"ok":true,"accepted":5}
{"v":1,"ok":true,"complete":5}
```

Receiving bytes has no acknowledgement of its own. Acceptance means the
entire chunk has passed validation and occupies the only slot. Completion
means Afsun submitted the last key release to its output backend. It gives
permission to generate and submit another chunk. The desktop may still be
discovering the virtual device, buffering events or dropping input. There is
no application acknowledgement. An error after acceptance can leave a
prefix already delivered.

Decode token bytes incrementally outside Afsun. Carry an incomplete UTF-8
suffix into the next read, reject invalid sequences and truncated EOF, and
frame 1–64 complete Unicode scalar values per request. Never send partial
characters as separate JSON strings. A frame may span socket reads.
Coalescing requests or writing again while busy risks terminal `queue_full`.
The daemon has no second text slot. Kernel buffers and any producer-side
queues are separate. Generate the next chunk **after** completion to bound
work ahead of execution.

After completion send `{"v":1,"op":"close"}`. To cancel, send
`{"v":1,"op":"cancel"}` even while waiting, or disconnect. Both operations
end this connection and discard any remainder. The normal terminal reply is
`{"v":1,"ok":true,"closed":true}`. An earlier response may already be in
transit. Keep reading until terminal response or EOF if confirmation matters.

Monitor the socket for unsolicited cancellation even when idle. Examples
include `{"v":1,"ok":false,"error":"physical_input"}` and
`{"v":1,"ok":false,"error":"authorization_revoked"}`. All errors are
terminal, including `invalid_chunk_size`, `unsupported_character`,
`newline_denied`, `tab_denied`, `invalid_request`, `stale_session`,
`press_monitor_unavailable` and `virtual_keyboard_unavailable`.
Treat EOF, timeout and failed IO as cancellation. Stop generation, drop
unsent text and close. Never retry a chunk automatically. Reconnection
requires fresh approval. Only a cooperating producer stops computation.

## Mapping and pacing

The default is English US with native timing. The caller can select a
supported layout at open. The operator sets pace, newline, tab and press
policy. The receiving layout must already match. Afsun never changes it.
The tables in `src/streaming.rs` use the physical evdev rows from
xkeyboard-config `symbols/us` (basic) and `symbols/ir` (pes). On the
development host the resulting 95 US and 124 Persian-layout entries
including space were independently compared with libxkbcommon using
xkb-data 2.41-2ubuntu1.1. This verifies symbol selection under those maps.
It does not test desktop delivery or custom layout options.

* `us` covers printable ASCII including Shift combinations. Strings like
  `Ctrl+C` and JSON remain literal data.
* `fa` covers Standard Persian letters, spaces, punctuation, vowel signs,
  Persian digits ۰–۹ and selected additional symbols. Shift+B emits ZWNJ
  (U+200C), grave emits ZWJ (U+200D), and Shift+Right Alt selects ASCII
  digits. Right Alt selects third-level symbols. ی and ک are distinct from
  ي and ك. ى, ۀ and ٱ have separate mappings. Arabic-Indic digits ٠–٩,
  general Latin text in Persian mode and arbitrary Unicode are unsupported.
* LF and Tab require separate operator permission and emit Enter and Tab.
  CR and other control characters are rejected. There is no normalization,
  substitution, clipboard operation or shortcut parser.

Each scalar becomes a complete chord using the same grant, held-key tracking,
reverse releases and synchronized uinput output as keyboard requests. Native
adds no typing delay. Fixed uses a 1–1000 characters/s target. Natural varies
that interval deterministically by up to 0–50% and adds 0–5000 ms after
space or Tab and separately after period, exclamation mark, either question
mark or LF. These are presentation controls. Delays use monotonic deadlines
across chunk boundaries without catch-up bursts. The `stream.speed_up`,
`stream.speed_down`, and `stream.native_speed` internal actions update the
active grant at a character boundary and wake its existing deadline. They
change session pace only; saved per-device settings are unchanged. From
Native, speed down enters Fixed at 10 characters/s, and speed up is a no-op.
`stream.cancel` ends the grant through standard session cleanup. Actions are
no-ops without an active text grant. Changing layout policy, interruption or
control permissions revokes the stream.

Pause is deferred because the current one-credit client waits for a completion
ACK under a finite timeout. Stage 23A adds negotiated pause/resume while
preserving this behavior for legacy clients.

Keyboard and control operations retain the shared 32 requests/s limit.
Close and cancel remain available. Text has a separate budget of 256 chunks
per one-second session window. Excess work holds the single slot until the
next window. Each poll turn handles at most eight native characters or one
paced character. The daemon checks physical events and administrative IPC
first, uses nonblocking client IO and shortens poll to the next output
deadline. It rechecks inventory, connection identity and Bluetooth evidence
before each slice. A change during a slice may precede detection. Once
revoked, the daemon removes the binding, attempts all owned releases,
destroys its dedicated keyboard and sends a best-effort terminal response.
Shutdown, output error and peer loss share this cleanup.

## Interruption and limits

Stop on press is **off by default**. With explicit consent, managed devices
use the existing key/button press indication before remapping. Otherwise
Afsun opens the selected verified keyboard or Standard HID remote keyboard
interface read-only and nonblocking during approval. It takes no new grab,
interprets only press presence and monitor health, and never forwards or
logs the physical key. Synthetic devices and unrelated personal devices are
outside this path. Mouse interruption is unsupported. Missing read access,
failed verification or loss of the required source prevents approval or
ends streaming. Passive monitoring cannot detect a press hidden by another
grab or firmware that emits no keyboard event. Test the chosen key and
transport first. Use an already managed source for Vendor Mode.

Physical presence can be spoofed. Bluetooth loss detection depends on Linux
and BlueZ. Same-user processes may have other paths to control the host.
Keys go to the globally focused application and can indirectly enter shell
commands. Human input can interleave and physical modifiers can alter text.
Afsun provides no application isolation, focus management or undo.

See the operator guide for physical validation and `examples/native_stream.rs`
for a direct Rust producer using `TextClient::type_and_wait`. Use the client's
file descriptor in a producer event loop or call `wait` to observe idle
cancellation. The CLI additionally polls a signal descriptor and reads
at most 64 bytes of stdin at a time.

## Owner-reported live rhythm validation

The owner reported successful physical validation of live typing-speed
changes. This records the observed behavior; it does not establish physical
timing guarantees or validate every controller and dial configuration.

## Stage 23A: negotiated pause/resume (Stage 23B contract)

Producers opt in on open:

```json
{"v":1,"op":"open","capability":"text","features":["pause_resume"]}
```

Only an authorization reply containing `"features":["pause_resume"]`
confirms support. Unknown feature names are ignored. Authorization remains
physical and unchanged. Missing features means legacy behavior, including
no new asynchronous frames. The native Rust client remains in legacy mode.

Negotiated grants and capabilities replies include `state`, initially
`running`. Operator actions `stream.pause`, `stream.resume`, and
`stream.toggle_pause` control delivery. State changes send:

```json
{"v":1,"ok":true,"event":"session_state","state":"paused"}
{"v":1,"ok":true,"event":"session_state","state":"running"}
```

Repeated pause or resume is a no-op. Legacy pause attempts produce operator
feedback and leave delivery running. Pausing completes the current chord,
retains the keyboard and exact queue position, and disables scheduling of
text until resumed. Resume discards elapsed pacing debt. Speed changes
remain available while paused. Cancellation and revocation end the grant;
no ended grant can resume and reconnecting needs fresh approval.

One legal chunk may be accepted while paused and retained in the existing
64-character slot. Its acceptance is not completion. A second chunk while
the slot is occupied retains the existing fatal `queue_full` behavior.
Only delivery of the final character produces `complete`.

Liveness reuses `{"v":1,"op":"capabilities","session":"SESSION"}`.
Negotiated clients may query this even with an occupied slot; replies carry
current `state` and grant details, never completion credit. Producers should
send one query every 15 seconds and close if its reply is absent for 10
seconds. Maintain at most one outstanding query. These deadlines continue
while paused. The daemon has no authorized-session idle timeout: Unix EOF,
socket errors, authorization revocation and normal shutdown still clean up
paused sessions. No heartbeat thread or extra polling is introduced.

The cooperative Stage 23B producer reads frames continuously, including between chunks, and
separately track acceptance, completion, state and liveness replies. Suspend
the chunk completion deadline only after observing `paused`; on `running`,
restore the producer's normal bounded completion budget. Liveness replies
must not reset completion waiting. Stop scheduling inference at a safe
producer boundary while paused, continuing connection and revocation
handling. Afsun does not suspend external inference processes. Producers
should opt in only when these behaviors are implemented; an older daemon may
reject the new open field, requiring a fresh legacy connection and
authorization.

## Producer inference controls (Stage 26F-A)

Producer control support is an optional open feature named
`producer_controls`. A producer opts in on the existing text-session socket:

```json
{"v":1,"op":"open","capability":"text","features":["producer_controls"]}
```

Only the authorized grant reply echoes `producer_controls`; a pending reply
does not grant it. Unknown features remain ignored. Without this feature the
daemon emits no producer-control frames, and legacy request/reply behavior is
unchanged. This feature does not imply or alter `pause_resume`.

The only initial control types are `inference_tolerance` with direction `up`
or `down`. A dial action produces one unsolicited frame on the same socket:

```json
{"v":1,"ok":true,"event":"producer_control","control":{"type":"inference_tolerance","direction":"up"}}
```

Frames are written in daemon poll-thread action order, relative to other
unsolicited session events. They can arrive while the producer is idle between
chunks or while the stream is paused. Afsun never puts these controls in the
text slot, synthesizes keys, or changes typing pace. Ravi owns tolerance
interpretation, step size, validation and inference state. Future controls
extend `control.type` and its validated payload; they use this same envelope
and socket. Token-step generation is not part of this contract.

To bound bursts and prevent stale delayed adjustments, Afsun emits controls
immediately and allows at most eight events in a one-second session window.
Further dial turns in that window are discarded, not queued or replayed. A
send failure ends the session. Cancellation, disconnect, physical revocation,
authorization revocation and daemon shutdown discard the grant; controls
cannot cross a session boundary. Reconnection still requires fresh approval.

### Producer status feedback

Producer status feedback is a separate optional feature named
`producer_status`; it does not imply `producer_controls` or `pause_resume`.
The producer opts in on `open`, and the authorized grant echoes the feature.
An opted-in producer reports only values it has confirmed as active using a
normal request/reply line on the same socket:

```json
{"v":1,"op":"producer_status","session":"SESSION","tolerance":0.7,"uncertainty":0.6917,"generation":42,"state":"generating"}
```

`session` must match the active grant. `tolerance` is required and is a JSON
number from 0 through 1 inclusive. `uncertainty`, when present, has the same
range. `generation` is an optional unsigned 64-bit integer. `state` is
optional and is exactly `generating`, `paused`, or `idle`. Omit unavailable
optional fields. The complete newline-terminated JSON request is limited to
the existing 2048-byte message bound; unknown fields are rejected. The daemon
replies `{"v":1,"ok":true,"accepted":true}` after accepting the report.
Invalid values, stale sessions, or reporting without negotiated support are
rejected and end the connection through normal session cleanup.

The daemon displays the reported tolerance as a percentage, optionally with
uncertainty and state, and exposes the latest report in active external
session status. Percentages describe producer parameters, not factual
correctness. Afsun does not predict a value from dial controls. Updates share
the `inference-tolerance` replacement key, so rapid reports replace and
coalesce in the existing notification path. Feedback is memory-only and is
discarded on cancellation, revocation, disconnection, or session termination.

### Manual inference steps (Stage 27B-A)

Manual inference uses the same authorized text socket. Ravi requests all four
features in one `open` request:

```json
{"v":1,"op":"open","capability":"text","features":["pause_resume","producer_controls","producer_status","manual_step_v1"]}
```

Only an authorized grant echoes the supported features. `manual_step_v1` is
echoed only when all four features above were requested; partial requests keep
their existing behavior and never receive token-step events. The pending
approval reply is not a grant. Liveness/capabilities replies include the
negotiated feature list.

Ravi reports manual state as an optional `manual` object on the existing
`producer_status` request, retaining the required top-level `tolerance` field:

```json
{"v":1,"op":"producer_status","session":"SESSION","tolerance":0.66,"state":"paused","manual":{"phase":"waiting","committed":6,"ready_id":7}}
```

`phase` is exactly `waiting`, `blocked`, `generating`, `output`, or `idle`.
`committed` is an unsigned 64-bit count of committed non-EOG tokens.
`ready_id` is a positive unsigned 64-bit ID required only for `waiting`.
Readiness IDs must be fresh and are never reusable within a grant; each new
waiting ID must be greater than every readiness ID previously advertised in
that grant. `last_id`
and `result` are optional but must be supplied together; `last_id` is positive
unsigned 64-bit and `result` is `accepted` or `discarded`. Optional
`tolerance_enabled` is boolean and defaults to false. Unknown fields, invalid
combinations, unnegotiated manual objects, and stale sessions follow protocol
error cleanup. A valid request receives the existing
`{"v":1,"ok":true,"accepted":true}` acknowledgement. Manual phases map to
the informational producer state: waiting/blocked to paused, generating/output
to generating, idle to idle. They do not change Afsun's operator pause state.
An otherwise valid status request that omits `manual` preserves the last
reported manual phase/count for display, disarms readiness, and leaves manual
tolerance controls disabled until another manual object arrives.

On one eligible clockwise physical detent while the current opportunity is
armed, Afsun consumes it before writing exactly one unsolicited frame:

```json
{"v":1,"ok":true,"event":"producer_control","control":{"type":"token_step","ready_id":7}}
```

The frame is a provisional request, not a generated token. Ravi resolves it in
a later status snapshot with matching `last_id` and `result`. `accepted` means
Ravi accepted the request; `committed` still counts only committed non-EOG
tokens, so an accepted EOG decision can leave it unchanged. `discarded` means
the request produced no accepted token. Afsun never infers generation or
increments `committed`. Duplicate status snapshots are idempotent. A spent ID,
or one invalidated by a nonwaiting phase or any operator pause edge, cannot be
restored; after resume Ravi must advertise a fresh ID. Disconnect, cancel,
revocation, shutdown, and termination clear all readiness and feedback.

Token-step and inference-tolerance events share the eight-events-per-one-
second-session-window limit. Busy, blocked, unarmed, repeated, and excess
detents are discarded immediately without queueing or catch-up. In a manual
session inference-tolerance actions are discarded unless the latest manual
status says `tolerance_enabled:true`. Nonmanual tolerance behavior is
unchanged. The 2048-byte LF-delimited message limit and single socket ordering
continue to apply.

Configure the profile-scoped `manual-inference` dial mode with clockwise
`stream.token_step` and counterclockwise `disabled`. It preserves other modes,
the center binding, custom profile bindings, and the existing dial reversal
filter. Manual state and the latest disposition appear in external session
status; coalesced notifications use the `manual-inference` replacement key.

The profile-scoped `inference-tolerance` dial mode maps clockwise to
`stream.tolerance_up` and counterclockwise to `stream.tolerance_down`. It is
independent of `typing-speed` and does not change saved streaming pace.
