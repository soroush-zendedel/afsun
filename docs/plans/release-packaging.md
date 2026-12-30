# Development Proposal: Releases, Debian Packages, and Optional systemd

Development packages on the native streaming branch retain the beta.3
version for validation only. Keep them separate from published packages.
The archive includes `docs/architecture/0022-native-text-streaming.md` and
`docs/examples/native_stream.rs`. Debian installs the same files under
`/usr/share/doc/afsun/{architecture,examples}/`. The source example uses
the Afsun crate from a checkout. The installed binary includes
`afsun stream --demo` with no extra runtime dependency.

## Current implementation status

The Make targets build a user-local Linux archive and a Debian package. The
archive includes install and uninstall scripts that operate under the regular
user's prefix and leave user configuration and permission state alone. CI
validates package contents and a disposable, unprivileged Debian
install/upgrade/removal lifecycle. GitHub Actions are configured for native
Ubuntu 22.04 x86_64 and AArch64 runners. The release workflow requires a tag to
match Cargo.toml, runs validation first, builds both architectures, creates
SHA-256 checksums, and grants release-write permission only to its publish
job.

The Afsun project license is still awaiting owner approval; no release should
be published until the approved license is added. No license file is created
by this preparation task.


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

For each candidate tag:

1. Run formatting, strict Clippy, Rust tests, Python investigation tests, and
   configuration validation.
2. Build the release executable with the committed lockfile.
3. Build the standalone archive and each Debian package in a clean environment.
4. Inspect package file lists, metadata, scripts, dependencies, and unit
   enablement behavior.
5. Install and remove the package in a disposable Debian-family environment.
6. Verify `afsun --help`, `afsun init`, `afsun validate`, and simulation after
   installation.
7. Verify the executable runs without a systemd manager.
8. If an optional user unit is included, verify it is disabled by default,
   starts as the user when explicitly requested, and stops cleanly.
9. Generate checksums and attach artifacts and release notes to the GitHub
   release.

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
