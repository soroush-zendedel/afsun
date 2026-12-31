# Release and Debian Package Workflow

`Cargo.toml` is the authoritative package version; keep `Cargo.lock`
synchronized. The release tag must be `v` followed by that version, and
`docs/releases/vVERSION.md` must contain the release title and notes. Release
documentation is discovered from `docs/releases/*.md` by packaging and
validation, so adding a release does not require editing package file lists.

## Current implementation status

Local development uses focused formatting, compilation, and regression checks.
`make check` and `make check-lean` remain optional comprehensive checks.
Pull-request CI runs the required x86_64 and AArch64 tests, strict Clippy,
formatting, and repeated lifecycle regressions once before merge. Release CI
repeats authoritative checks against the exact tag, builds the binary once per
architecture, creates both package formats, validates package contents and
ELF architecture, and verifies SHA-256 checksums before publication. Only the
publisher job has release-write permission and it targets the repository
explicitly.


## Release goals

Publish Afsun releases on the GitHub Releases page with clear downloadable
artifacts for users who want to install the application. Provide a standalone
Linux binary archive and a Debian `.deb` package where the target architecture
and release have passed validation. Publish checksums and concise installation
instructions with each artifact.

Afsun must remain runnable as a normal user process without systemd. The
standalone binary and command-line operation are primary. A `.deb` package may
integrate with Debian-family systems, and an optional systemd unit may be
provided as a convenience. Installing a package must not require systemd or
enable a service automatically.

## GitHub release artifacts

Each tagged release should publish:

- A versioned standalone executable archive per validated target, such as
  `afsun-VERSION-x86_64-unknown-linux-gnu.tar.gz`.
- A `.deb` package per validated Debian architecture.
- SHA-256 checksums for every artifact.
- A source archive or tag reference.
- Release notes with supported targets, install and removal steps, permission
  guidance, known limits, and automated and physical validation results.

Only publish a target when the build and smoke checks passed on that target or
through a documented cross-compilation and test process. Label dynamically
linked binaries with their runtime requirements. Do not describe a build as
universal or statically linked without verification.

## Debian package proposal

The package should install:

- The Afsun executable under `/usr/bin/afsun`.
- Example configuration under `/usr/share/afsun/`.
- User documentation under `/usr/share/doc/afsun/`.
- An optional systemd user unit in a package path that does not enable it.

The package must not overwrite an existing user configuration. User-specific
configuration, state, logs, scripts, and runtime sockets belong in the normal
XDG user directories and are created by Afsun with private permissions.

Package scripts should not add users to broad device groups, change ACLs,
modify udev rules, bind or unbind kernel drivers, or enable background
services. Explain device permissions and privilege implications in the
installed documentation. The package should not run Afsun as root to provide
ordinary user remapping.

Package dependencies should match verified runtime needs. Avoid mandatory
Python, desktop libraries, or systemd dependencies. A package that includes a
systemd unit may install the unit file without requiring a systemd manager to
be present.

## Optional systemd integration

Systemd support is an optional way to start Afsun at the user's request. It is
not a prerequisite for the executable, device configuration, TUI, CLI, or
manual daemon operation.

If provided, use a user service. Do not install an enabled system-wide root
service for ordinary input remapping. Do not enable, start, or linger the
service automatically during package installation. Users may choose to enable
or start the user unit through standard systemd commands, or continue to run
`afsun start` and `afsun stop` manually.

The unit should run as the user, use that user's configuration and runtime
directories, and avoid elevated capabilities. Document how device access is
provisioned separately. Bash bindings must continue to run only with the
existing explicit opt-in and as the regular user.

Systems without systemd should be able to use the standalone archive or
package executable with manual foreground or detached operation. Provide no
systemd command as the only startup or shutdown path.

## Build and release pipeline

For each candidate tag, GitHub Actions:

1. Require the tag version to match Cargo.toml and require the matching
   `docs/releases/vVERSION.md` file and title.
2. Run formatting, locked compilation, Rust tests, Python tests, strict Clippy,
   and repeated keyboard and native-stream lifecycle regressions.
3. Build the executable once for each supported architecture, then create and
   validate its archive and Debian package.
4. Verify package file lists, metadata, dependencies, executable version,
   license notices, docs, and ELF architecture. Exercise Debian installation,
   upgrade, and removal in a private root.
5. Generate and verify SHA256SUMS, then publish the prerelease or stable
   release from its versioned notes.

Keep hardware tests separate from packaging checks. A package smoke test must
not capture or alter physical input. Physical validation results must be
reported separately for each supported device and transport.

## User installation examples

The exact filenames and commands depend on the release version and target.
The release page should provide copyable commands similar to:

```sh
# Standalone archive
curl -LO <release-archive>
sha256sum -c <checksum-file>
tar -xzf afsun-VERSION-TARGET.tar.gz

# Debian package
sudo apt install ./afsun_VERSION_ARCH.deb
```

The release instructions must state whether a package install needs root and
why. Running Afsun itself for normal remapping should use the user's account.

## Removal and rollback

Provide clear package removal instructions. Removing the application package
should remove package-owned executables, example data, and optional unit
files. Do not delete user profiles, scripts, logs, or state automatically.
If a future version migrates configuration, preserve a backup and document
how to roll back. A systemd unit should remain disabled unless the user
explicitly enabled it.

## Open decisions

- Which Linux architectures and distributions can be validated for each
  release?
- Should `.deb` builds use native CI runners or a trusted cross-build setup?
- Which minimum glibc version should the standalone GNU/Linux binary target?
- Should the systemd user unit be included in the `.deb`, a separate package,
  or both?
- Which signing method should supplement artifact checksums?
