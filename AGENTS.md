# Repository Guidelines

## Project Structure & Module Organization

Afsun is a native Linux input remapping engine. This checkout currently contains only `README.md`, the project specification; source code, tests, and build configuration are not yet present.

Follow the README’s proposed Rust layout as implementation develops: `src/hardware/` for discovery and device decoding, `src/engine/` for remapping, `src/output/uinput/` for virtual input, and separate configuration, daemon, IPC, CLI, and TUI modules. Place fixtures and integration tests under `tests/`, investigation notes under `docs/hardware/`, and deployment files under `packaging/`. Create modules only when needed.

## Build, Test, and Development Commands

Rust with Cargo is preferred; document the language decision before establishing the implementation. Once `Cargo.toml` exists, use:

- `cargo build`: compile a development executable.
- `cargo build --release`: build the optimized executable.
- `cargo test`: run automated tests without connected hardware.
- `cargo fmt --check`: verify Rust formatting.
- `cargo clippy`: check code for common mistakes.

These commands are planned, not currently runnable. The README also proposes Makefile wrappers; do not assume they exist.

## Coding Style & Naming Conventions

Use standard Rust formatting with four-space indentation and rustfmt. Use `snake_case` for modules and functions, `UpperCamelCase` for types, and `SCREAMING_SNAKE_CASE` for constants. Keep device protocols separate from normalized events and remapping logic. Hardware backends must not depend on TUI libraries.

Preserve headless, offline operation through native Linux interfaces. Avoid desktop dependencies and mandatory systemd integration.

## Testing Guidelines

Use Cargo’s test harness when Rust is initialized. Give tests descriptive behavior-based names. Cover decoder fixtures, configuration validation, remapping transitions, modifier release, disconnect recovery, and hotplug behavior. No numerical coverage threshold is specified.

Report automated and physical hardware validation separately. Do not claim ACK05 compatibility until the device identity and behavior are verified. Use non-destructive bindings during hardware tests.

## Commit & Pull Request Guidelines

No usable Git history is available to establish an existing message convention. Write concise, imperative commit subjects and keep changes focused. PR descriptions should explain behavior, validation commands and results, hardware evidence where relevant, and remaining limitations. Link relevant issues when available.

## Hardware Safety

Use least-privilege device access. Never capture unrelated keyboard input or silently change permissions, driver bindings, or persistent hardware state. Explain privileged operations and request approval before performing them. Preserve tablet, stylus, mouse, and keyboard operation.
