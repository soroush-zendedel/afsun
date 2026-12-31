# Repository Guidelines

## Project Structure & Module Organization

Afsun is a native Linux input remapping engine. The README specifies the target product. The current checkout contains the Rust remapper, diagnostic tools, offline tests and hardware evidence. See `docs/usage.md` for current behavior.

Follow the README’s proposed Rust layout as implementation develops: `src/hardware/` for discovery and device decoding, `src/engine/` for remapping, `src/output/uinput/` for virtual input, and separate configuration, daemon, IPC, CLI, and TUI modules. Place fixtures and integration tests under `tests/`, investigation notes under `docs/hardware/`, and deployment files under `packaging/`. Create modules only when needed.

## Build, Test, and Development Commands

Stable Rust and Cargo are selected in `docs/architecture/0001-rust.md`. Follow the README setup as the regular user. For normal local development, run only checks relevant to the changed area:

- `cargo fmt --check` when Rust formatting may have changed.
- `cargo check --locked` when a Rust change needs compilation validation.
- `cargo test --locked TEST_FILTER` for focused Rust regressions.
- `python3 -B -m unittest discover -s tests -p 'test_*.py'` or a focused module/test for Python tool changes.

Keep Cargo.lock in version control and synchronized with Cargo.toml. Use `--frozen` for offline Cargo builds with cached dependencies. `make check` and `make check-lean` remain available for optional comprehensive local validation. Do not run full validation or build release packages before every push; GitHub Actions owns comprehensive CI and release packaging.

## Development and Release Workflow

- Inspect the smallest source and infrastructure area relevant to the task. Do not audit unrelated history or modules.
- Prefer focused local formatting, compilation, and regression checks. Do not rebuild unchanged components unnecessarily.
- Delegate comprehensive CI and release validation to GitHub Actions.
- CI runs the full required matrix for pull requests and explicit manual runs. Release Actions validates the exact tag and builds release artifacts.
- After pushing, report the commit, workflow links, and remaining automated checks, then finish. Do not repeatedly poll GitHub Actions or wait for remote workflows unless the user explicitly requests it.
- Cargo.toml is the project version source. Release tags use `v` plus that version. Add release documentation under `docs/releases/`; packaging includes release documents dynamically.

## Coding Style & Naming Conventions

Use standard Rust formatting with four-space indentation and rustfmt. Use `snake_case` for modules and functions, `UpperCamelCase` for types, and `SCREAMING_SNAKE_CASE` for constants. Keep device protocols separate from normalized events and remapping logic. Hardware backends must not depend on TUI libraries.

Preserve headless, offline operation through native Linux interfaces. Avoid desktop dependencies and mandatory systemd integration.

## Testing Guidelines

Use Cargo’s test harness when Rust is initialized. Give tests descriptive behavior-based names. Cover decoder fixtures, configuration validation, remapping transitions, modifier release, disconnect recovery, and hotplug behavior. No numerical coverage threshold is specified.

Report automated and physical hardware validation separately. Do not claim ACK05 compatibility until the device identity and behavior are verified. Use non-destructive bindings during hardware tests.

## Commit & Pull Request Guidelines

Write concise, imperative commit subjects and keep changes focused. PR descriptions should explain behavior, validation commands and results, hardware evidence where relevant, and remaining limitations. Link relevant issues when available.

## Hardware Safety

Use least-privilege device access. Never capture unrelated keyboard input or silently change permissions, driver bindings, or persistent hardware state. Explain privileged operations and request approval before performing them. Preserve tablet, stylus, mouse, and keyboard operation.

Keep button groups and dial modes independent. The default center action cycles
dial modes once per press when detectable. An explicit assignment replaces it.
Do not infer center presses from neutral reports alone. The mouse wheel window
defaults to 10 ms in both implementations. Test dial filtering separately. Treat
`--live` as a privileged physical test that temporarily grabs and re-emits
mouse input. Keep diagnostic logs outside the repository.
