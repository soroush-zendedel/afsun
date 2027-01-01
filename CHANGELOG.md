# Changelog

## [0.4.0-beta.1] — One Turn, One Token

Give humans control over the rhythm of generation.

- Add negotiated `manual_step_v1` for producer-confirmed manual inference
  stepping, interoperable with Ravi v0.5.0-alpha.1.
- Add profile-scoped Manual Inference dial setup. Each eligible detent spends
  one fresh readiness ID; requests never accumulate credit, and generated
  token counts come from producer-confirmed committed tokens.
- Keep typing speed, inference tolerance, and token-step controls independent;
  preserve native streaming behavior, authorization, revocation, and legacy
  client compatibility.
- Record owner-reported joint physical observations with Ravi: dial-controlled
  token generation, interruption at the inference tolerance threshold, live
  tolerance adjustment, and a fresh manual request required after hesitation
  was cleared. No physical claim is made for disconnect, rapid-spin discard,
  or extended manual idle behavior.

See the [release notes](docs/releases/v0.4.0-beta.1.md).

## [0.3.0-beta.1] — The Courage Dial

Give the producer a say in its inference tolerance.

- Add independently negotiated `producer_controls` events for inference
  tolerance up/down, and `producer_status` reports for confirmed producer
  feedback.
- Add the profile-scoped Inference Tolerance dial mode, independent of
  typing-speed controls and saved streaming pace.
- Show confirmed tolerance feedback in external-session status and coalesced
  desktop notifications.
- Preserve manual authorization, fresh approval after revocation, and legacy
  behavior for clients that do not negotiate the features.
- Record the owner's physical validation of live Ravi tolerance adjustment
  and confirmation of desktop tolerance notifications. Automated protocol
  regressions cover negotiation, validation and feedback handling; they do
  not establish physical timing or complete hardware lifecycle behavior.

See the [release notes](docs/releases/v0.3.0-beta.1.md).

## [0.2.0-beta.3] — Tea Break

Sometimes the most useful thing a machine can do is wait.

- Add negotiated pause and resume for opted-in external streaming clients;
  legacy clients retain their existing protocol behavior.
- Keep paused sessions live and observable, while physical revocation,
  disconnect, and producer termination clean them up without auto-resume.
- Integrate Ravi's cooperative producer pause at safe inference boundaries.
- Record owner-reported physical validation of pause, resume, revocation, and
  cleanup with a local Qwen2.5-0.5B model and Bluetooth shortcut remote.

See the [release notes](docs/releases/v0.2.0-beta.3.md).

## [0.2.0-beta.2] — In Your Hands

Put the rhythm of artificial intelligence in human hands.

- Add live speed up, slow down, and return-to-native controls for active text
  streaming sessions, without changing saved pace settings.
- Add profile-scoped typing-speed dial setup in the TUI and CLI, preserving
  customized modes and surfacing conflicting overrides.
- Preserve Ravi compatibility, including producer backpressure and completion
  acknowledgements.
- Record the owner's physical validation of live typing-speed changes.
- Defer pause and resume: the current completion-based client flow has a finite
  acknowledgement timeout, so indefinite pause needs a coordinated protocol
  and client change.

See the [release notes](docs/releases/v0.2.0-beta.2.md).

## [0.2.0-beta.1] — Human Rhythm

Compute at machine speed. Communicate at human speed.

- Publish native Rust text streaming over a local Unix-domain socket, with
  manual physical-device authorization and a dedicated external virtual
  keyboard.
- Add English US and Standard Persian mappings, including Persian digits and
  ZWNJ, with Native, Fixed, and Natural typing modes and live pace changes.
- Add bounded chunks, accepted and complete acknowledgements, producer-level
  backpressure, physical-device revocation, and optional designated-device
  interruption.
- Document Ravi integration while keeping both projects independently
  installable and operated.
- Preserve configuration version 1 and safe defaults for external access and
  newly introduced permissions.

Natural mode provides configurable timing variation and pauses for a
human-readable, collaborative communication rhythm. It is not intended for
impersonation or bypassing security or automation detection. The user controls
authorization, pacing, and revocation.

See [release notes](docs/releases/v0.2.0-beta.1.md) and the
[validation record](docs/releases/v0.2.0-beta.1-validation.md).
