# Afsun — Agent-Controlled Input and Automation API

**Status — Experimental keyboard subset implemented in alpha.3**

[Decision 0021](../architecture/0021-hardware-bound-external-input.md)
defines the implemented v1 wire protocol, access model and limitations.
Physical presence is required to maintain hardware-bound external input
authorization. Physical absence revokes that authorization.

The branch uses a separate local client socket and reserves approval and
revocation for administrative IPC. It reuses managed verification, the
keyboard action parser and uinput implementation. One approved connection
has its own disposable keyboard so revocation can remove the device and
release its keys independently of ordinary remapping. No queued sequence
or approval survives disconnect. The operator must compare the pending
code and approve each new connection. Only keyboard operations are exposed.

The remaining design questions below describe the original proposal.
Streaming adapters, musical performance clients and composition remain
outside Afsun. Pointer and virtual stylus capabilities, simultaneous
sessions and RaviOS capability management remain future work.

The published alpha.2 release has no external session endpoint.

## Motivation

Afsun began as a physical input remapper. Its virtual keyboard and pointer,
normalized actions, synthetic output ownership, monotonic macro scheduler,
named local commands, and local daemon could also serve as a shared input
execution layer for explicitly authorized local software.

Potential consumers include local language models and agents, accessibility
tools, application automation, interactive experiments, musical performance
applications, custom controllers, and RaviOS. Afsun remains an independent
Linux application. RaviOS is one possible consumer and is not a dependency.

## Current state in v0.1.0-alpha.2

The following facilities already exist, primarily for bindings and device
management:

- Virtual keyboard and pointer output through Linux uinput.
- Key presses, releases, shortcuts, mouse buttons, wheel events, and pointer
  motion through the shared output path.
- Normalized device controls and a shared remapping engine.
- Bounded sequential macros scheduled by the daemon's monotonic clock.
- Named local command definitions and asynchronous process launch. Command
  bindings require the explicit `--allow-bash` authorization for a daemon
  session.
- Shared profiles, independent device profile selection, and device/profile
  binding overrides.
- Existing private Unix-domain-socket daemon IPC.
- Synthetic key and button ownership, release on lifecycle transitions, and
  bounded daemon shutdown ordering.
- Optional native notifications delivered through the user's existing
  freedesktop notification service.

These are application capabilities, not a general external automation
interface. **Afsun v0.1.0-alpha.2 does not expose a general-purpose,
authorized agent-control API.** Existing CLI, TUI, binding, macro, and named
command interfaces do not provide an agent session API. In particular,
`--allow-bash` is a separate named-command authorization and must not become
an implicit API capability.

## Proposed architecture

```text
AI agent / external application
              |
       authorized local API
              |
      Afsun automation engine
              |
          Linux uinput
              |
     applications and Linux UI
```

The API should submit validated normalized actions to existing execution and
output infrastructure. The implementation shares the output code and uses a separate keyboard
instance with an independent lifetime. It adds no remapping engine, macro
scheduler or command runner. A future client
must not gain access to physical input streams merely because it can request
synthetic output.

The existing daemon IPC is a useful candidate: it uses a Unix-domain socket
under a private, user-owned runtime directory and has a lifecycle lock. Its
current requests are small textual operations with bounded message and I/O
limits; they are not a versioned general-purpose structured API. Access to the
private socket is a local user boundary, not by itself a per-agent identity or
capability grant. A design review must decide whether to extend this socket
with a separately versioned protocol or introduce a distinct local endpoint.
Stage 18 chose a distinct endpoint so the control socket can stay private.

Any design should prefer local communication, minimal dependencies, small
resource use, versioned structured messages, explicit capability negotiation,
and reuse of existing engine operations. Negotiation should allow a client to
learn protocol version, action classes, bounds, and granted capabilities
before it submits work. The transport must reject malformed, oversized,
unsupported, stale, and unauthorized requests explicitly. No mandatory HTTP
server, graphical interface, cloud service, AI framework, or model runtime is
proposed.

## Possible input capabilities

Candidate operations for review include:

- Tap, press, and release a validated key; submit a keyboard shortcut.
- Enter text through the existing supported key generation path.
- Move the pointer, click supported mouse buttons, and emit wheel events.
- Submit a bounded sequential action list with explicit or default delays.
- Trigger an approved saved macro without exposing its contents.
- Select a profile on a device for which that client has an explicit grant.
- Cancel its pending actions and release every synthetic input owned by its
  own session.
- Schedule simultaneous controls where the existing output path can frame
  them consistently.

The current key, pointer, shortcut, and macro execution paths are possible
building blocks. A client-session API, per-client ownership, simultaneous
multi-action submission, cancellation handles, capability negotiation,
profile authorization, and API-specific resource limits would require design
and implementation. The current macro engine is not an API and does not by
itself provide per-client authorization.

Text entry is layout-dependent: Afsun emits key events interpreted by the
active Linux keyboard layout. It does not imply universal Unicode entry,
clipboard access, or application focus control. Input reaches whichever
application currently receives the user's input. Afsun cannot guarantee
focus, inspect application state, infer whether an action succeeded, or
provide application-specific automation semantics.

Timed actions can use a monotonic scheduler, but scheduling is subject to
process wakeups and operating-system load. This is not a real-time timing
guarantee. Simultaneous key events can be framed together, but physical and
virtual device delivery order remains subject to Linux input handling.

## Example use cases

### General application interaction

An explicitly authorized local agent could enter text and activate keyboard
shortcuts in a local application. The agent would still need an independent
way to know which application is focused and whether the operation succeeded;
this API would supply input execution, not visual perception or reasoning.

### Application-independent automation

An agent could interact with an application that has no suitable automation
API by using the same keyboard and pointer actions a person can issue. This
does not bypass authentication, CAPTCHA, anti-bot protections, or application
security boundaries, and must not be designed to do so.

### Musical performance with Shenobin

A composition system could generate an original sequence of notes and
durations, and a client could translate it into keyboard events for
Shenobin's existing keyboard input interface:

```text
Musical composition
        |
Notes, durations, timing
        |
      Afsun
        |
Virtual keyboard events
        |
    Shenobin
```

This needs investigation of monotonic scheduling precision, note-on/note-off
duration, overlapping notes, simultaneous chords, cancellation, and cleanup
when a client disconnects. The current macro scheduler is designed for input
automation and should not be assumed to provide musical timing accuracy. MIDI
or a dedicated audio/MIDI path may be more appropriate when precise timing,
velocity, or musical event semantics matter.

### RaviOS integration

RaviOS could optionally use Afsun as an input execution tool for authorized
local agents. Afsun would provide input actions and cancellation, not visual
perception, reasoning, application state understanding, or a language model.
Sura, language models, vision systems, and other RaviOS components would
remain independent. Afsun must continue to work without RaviOS.

## Security and user control requirements

The future API would be a powerful capability within the current user's
session. Before implementation, its threat model must define who can connect,
how a person authorizes and revokes each client, what the client can do, and
how access is audited. A process running as the same Unix user may already
share access to that user's files and sockets; filesystem permissions alone
must not be described as strong isolation between same-user agents.

Required design properties:

- Explicit opt-in; disabled unless a user deliberately enables the API.
- Local-only transport by default. No TCP listener or remote access by
  default.
- Client authorization and capability-scoped permissions, with independent
  sessions and revocation.
- Rate limits, bounded request and action queues, bounded sequence length,
  and finite execution time.
- Cancellation by the user, a client, or an emergency stop, with a clear
  activity indicator and a defined precedence policy for physical user
  input.
- Synthetic input ownership per client. A client may release only inputs it
  owns; disconnect, revocation, cancellation, failure, and daemon shutdown
  release those inputs promptly.
- No reading or forwarding of raw physical keyboard input or captured
  sensitive text to clients by default.
- No implicit authorization to run shell commands, alter device modes,
  change permissions, escalate privileges, or grant additional capabilities.
  Named command execution remains separately authorized under its existing
  policy.

The existing rootless security model must not be weakened. A client must not
be able to bypass device enrollment, permission controls, command
authorization, or other application security boundaries.

## Performance and minimalism

Keep the API in the existing Rust/Linux architecture where practical. A
future implementation should measure executable-size change, idle memory and
CPU use, per-request overhead, input latency, scheduler jitter, and behavior
under bounded load. It should avoid an idle polling loop, unbounded worker
creation, a second timer system, and unnecessary dependencies. Any additional
dependency needs a documented reason and a headless/offline test strategy.

No performance result is asserted by this proposal. Real-time musical
performance claims would need separate measurement on supported systems.

## Possible development stages

These stages are proposals, not committed release milestones:

1. Review IPC, threat model, authorization, protocol versioning, and
   capability boundaries.
2. Design and test explicitly authorized local client sessions.
3. Expose bounded basic synthetic input actions through existing output.
4. Add timed sequences and approved macro invocation through existing
   scheduling infrastructure.
5. Validate cancellation, per-client ownership, disconnect cleanup, and
   shutdown behavior.
6. Explore optional agent/tool integrations without adding an AI runtime.
7. Measure musical timing and compare the result with MIDI alternatives.
8. Explore optional RaviOS integration while retaining Afsun independence.

## Open architectural questions

- Can the existing textual IPC be extended without making daemon requests
  block the hardware and timer event loop, or is a separate endpoint needed?
- What client identity and authorization UX can meaningfully separate
  same-user processes without adding privileged infrastructure?
- Should permissions be granted per action class, per device profile, per
  saved macro, or in a combination of those scopes?
- How should physical input priority interact with agent-issued held keys,
  pointer motion, and simultaneous controls?
- What are the acceptable queue, duration, rate, and cancellation bounds for
  interactive and long-running use?
- Which API operations should survive a client reconnect, if any? The safe
  initial expectation is session-local work that is cancelled on disconnect.
- What timing precision can the monotonic scheduler provide on supported
  distributions, and when should clients use MIDI or application-native APIs
  instead?

## References to implemented architecture

- [Managed devices and private IPC](../architecture/0004-managed-devices.md)
- [Unified configuration and bindings](../architecture/0008-unified-configuration.md)
- [Rootless permissions](../architecture/0012-rootless-permissions.md)
- [Daemon shutdown and synthetic release ordering](../architecture/0016-daemon-shutdown.md)
- [Per-device profiles](../architecture/0017-per-device-profiles.md)
- [Sequential macro scheduling](../architecture/0018-sequential-macros.md)
- [Named command authorization](../architecture/0019-command-script-manager.md)
- [Optional notifications](../architecture/0020-native-notifications.md)

## Stage 21 and future producers

[Native text streaming](../architecture/0022-native-text-streaming.md)
implements a local text capability on the external socket. A cooperating
producer can submit a small string, wait for dispatch and stop on revocation.
The daemon owns the mapping, timing and physical lifecycle.

A future, **unimplemented** integration might offer
`llama-cli -m model.gguf --output afsun`. Device and layout would be
optional. Open a text session, show its approval code, wait for the operator
and editor focus, decode generated bytes incrementally and call
`type_and_wait` before generating the next chunk. Monitor the socket while
computing, interrupt inference cooperatively on cancellation, discard pending
output and close on completion. No changes to llama.cpp, tokenizers, model
weights or inference are part of Stage 21. Adaptive reasoning, inference
speed control, RaviOS resource orchestration, compositor routing, pointer
streaming and virtual stylus support remain future work.
