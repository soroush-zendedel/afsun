# Changelog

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
