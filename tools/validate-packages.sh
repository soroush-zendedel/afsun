#!/bin/sh
set -eu

fail() {
    message=$1
    printf 'FAIL: %s\n' "$message" >&2
    printf '::error title=Afsun package validation::%s\n' "$message" >&2
    exit 1
}

check_equal() {
    label=$1
    expected=$2
    observed=$3
    if [ "$expected" != "$observed" ]; then
        fail "$label: expected <$expected>; observed <$observed>"
    fi
    printf 'OK: %s = %s\n' "$label" "$observed"
}

check_file() {
    label=$1
    path=$2
    if [ ! -s "$path" ]; then
        fail "$label: expected a non-empty file at $path; observed missing or empty"
    fi
    printf 'OK: %s exists and is non-empty\n' "$label"
}

run_or_fail() {
    label=$1
    shift
    printf 'CHECK: %s\n' "$label"
    if ! "$@"; then
        fail "$label failed (command: $*)"
    fi
}

if [ "$#" -ne 3 ]; then
    echo "usage: $0 VERSION UNAME_ARCH DEB_ARCH" >&2
    exit 2
fi

version=$1
machine_arch=$2
deb_arch=$3
target_dir=${AFSUN_TARGET_DIR:-target}
archive="$target_dir/afsun-v${version}-linux-${machine_arch}.tar.gz"
deb="$target_dir/afsun-v${version}-linux-${deb_arch}.deb"
deb_version=$(printf '%s' "$version" | tr '-' '~')

check_file "Linux archive" "$archive"
check_file "Debian package" "$deb"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT HUP INT TERM
bundle="$tmp/afsun-v${version}-linux-${machine_arch}"
run_or_fail "extract archive $archive" tar -xzf "$archive" -C "$tmp"

for path in afsun README.md usage.md config.toml LICENSE THIRD_PARTY_NOTICES.md install.sh uninstall.sh docs/architecture/0018-sequential-macros.md docs/architecture/0019-command-script-manager.md docs/architecture/0020-native-notifications.md docs/architecture/0021-hardware-bound-external-input.md docs/architecture/0022-native-text-streaming.md docs/examples/external_keyboard.py docs/examples/keyboard_stream.py docs/examples/demo_text_producer.py docs/examples/llm_stream_producer.py docs/examples/native_stream.rs docs/releases/v0.1.0-beta.1.md docs/releases/v0.1.0-beta.1-validation.md docs/releases/v0.1.0-beta.2.md docs/releases/v0.1.0-beta.2-validation.md docs/releases/v0.1.0-beta.3.md docs/releases/v0.1.0-beta.3-validation.md docs/releases/v0.2.0-beta.1.md docs/releases/v0.2.0-beta.1-validation.md docs/releases/v0.1.0-alpha.3.md docs/releases/v0.1.0-alpha.3-validation.md; do
    check_file "archive member $path" "$bundle/$path"
done
for path in afsun install.sh uninstall.sh; do
    if [ ! -x "$bundle/$path" ]; then
        fail "archive executable $path: expected executable mode; observed non-executable"
    fi
done
run_or_fail "archive executable --help" "$bundle/afsun" --help

observed=$(dpkg-deb --field "$deb" Package) ||
    fail "read Debian Package field: expected package metadata; observed dpkg-deb command failure"
check_equal "Debian package field Package" "afsun" "$observed"
observed=$(dpkg-deb --field "$deb" Version) ||
    fail "read Debian Version field: expected package metadata; observed dpkg-deb command failure"
check_equal "Debian package field Version" "$deb_version" "$observed"
observed=$(dpkg-deb --field "$deb" Architecture) ||
    fail "read Debian Architecture field: expected $deb_arch; observed dpkg-deb command failure"
check_equal "Debian package field Architecture" "$deb_arch" "$observed"
depends=$(dpkg-deb --field "$deb" Depends) ||
    fail "read Debian Depends field: expected libc6 >= 2.35 and libgcc-s1 >= 3.0; observed dpkg-deb command failure"
case "$depends" in
    *"libc6 (>= 2.35)"*"libgcc-s1 (>= 3.0)"*)
        printf 'OK: Debian runtime dependencies = %s\n' "$depends"
        ;;
    *)
        fail "Debian runtime dependencies: expected libc6 >= 2.35 and libgcc-s1 >= 3.0; observed <$depends>"
        ;;
esac

contents=$(dpkg-deb --contents "$deb") ||
    fail "list Debian package contents: expected package file listing; observed dpkg-deb command failure"
for path in "./usr/bin/afsun" "./usr/share/afsun/config.toml" \
    "./usr/share/doc/afsun/LICENSE" \
    "./usr/share/doc/afsun/THIRD_PARTY_NOTICES.md" \
    "./usr/share/doc/afsun/architecture/0018-sequential-macros.md" \
    "./usr/share/doc/afsun/architecture/0019-command-script-manager.md" \
    "./usr/share/doc/afsun/architecture/0021-hardware-bound-external-input.md" \
    "./usr/share/doc/afsun/architecture/0022-native-text-streaming.md" \
    "./usr/share/doc/afsun/examples/keyboard_stream.py" \
    "./usr/share/doc/afsun/examples/llm_stream_producer.py" \
    "./usr/share/doc/afsun/examples/native_stream.rs" \
    "./usr/share/doc/afsun/examples/demo_text_producer.py" \
    "./usr/share/doc/afsun/examples/external_keyboard.py" \
    "./usr/share/doc/afsun/architecture/0020-native-notifications.md" \
    "./usr/share/doc/afsun/docs/releases/v0.1.0-beta.1-validation.md" \
    "./usr/share/doc/afsun/docs/releases/v0.1.0-beta.1.md" \
    "./usr/share/doc/afsun/docs/releases/v0.1.0-beta.2-validation.md" \
    "./usr/share/doc/afsun/docs/releases/v0.1.0-beta.2.md" \
    "./usr/share/doc/afsun/docs/releases/v0.1.0-beta.3-validation.md" \
    "./usr/share/doc/afsun/docs/releases/v0.1.0-beta.3.md" \
    "./usr/share/doc/afsun/docs/releases/v0.2.0-beta.1-validation.md" \
    "./usr/share/doc/afsun/docs/releases/v0.2.0-beta.1.md" \
    "./usr/share/doc/afsun/docs/releases/v0.1.0-alpha.3-validation.md" \
    "./usr/share/doc/afsun/docs/releases/v0.1.0-alpha.3.md" \
    "./usr/share/doc/afsun/copyright"; do
    case "$contents" in
        *"$path"*) printf 'OK: Debian package contains %s\n' "$path" ;;
        *) fail "Debian package contents: expected $path; observed no matching member" ;;
    esac
done

run_or_fail "extract Debian package $deb" dpkg-deb --extract "$deb" "$tmp/deb-root"
deb_binary="$tmp/deb-root/usr/bin/afsun"
check_file "extracted Debian executable" "$deb_binary"
run_or_fail "Debian executable --help" "$deb_binary" --help
observed=$("$bundle/afsun" --version) || fail "cannot read archive executable version"
check_equal "archive executable version" "afsun $version" "$observed"
observed=$("$deb_binary" --version) || fail "cannot read Debian executable version"
check_equal "Debian executable version" "afsun $version" "$observed"
for example in external_keyboard.py keyboard_stream.py demo_text_producer.py llm_stream_producer.py native_stream.rs; do
    run_or_fail "archive example contents $example" cmp "examples/$example" "$bundle/docs/examples/$example"
    run_or_fail "Debian example contents $example" cmp "examples/$example" "$tmp/deb-root/usr/share/doc/afsun/examples/$example"
done
run_or_fail "archive license contents" cmp LICENSE "$bundle/LICENSE"
run_or_fail "Debian license contents" cmp LICENSE "$tmp/deb-root/usr/share/doc/afsun/LICENSE"
run_or_fail "archive release notes contents" cmp "docs/releases/v$version.md" "$bundle/docs/releases/v$version.md"
run_or_fail "Debian release notes contents" cmp "docs/releases/v$version.md" "$tmp/deb-root/usr/share/doc/afsun/docs/releases/v$version.md"
run_or_fail "x86_64/aarch64, amd64/arm64, filenames, and ELF architecture" \
    python3 tools/package_arch.py "$version" "$machine_arch" "$deb_arch" \
    "$archive" "$deb" "$bundle/afsun"
run_or_fail "verify Debian ELF architecture" \
    python3 tools/package_arch.py "$version" "$machine_arch" "$deb_arch" \
    "$archive" "$deb" "$deb_binary"
if ! cmp -s "$bundle/afsun" "$deb_binary"; then
    fail "archive and Debian executables differ; expected byte-identical release binaries"
fi
printf 'OK: archive and Debian executables are byte-identical\n'

# Exercise Debian install, upgrade, and removal in a private root as this user.
# No package scripts exist; force-depends is needed because this empty root does
# not contain its own libc or libgcc packages.
mkdir -p "$tmp/older/DEBIAN" "$tmp/dpkg-root/var/lib/dpkg" "$tmp/dpkg-root/var/log"
run_or_fail "extract package control for upgrade fixture" dpkg-deb --extract "$deb" "$tmp/older"
run_or_fail "extract package metadata for upgrade fixture" dpkg-deb --control "$deb" "$tmp/older/DEBIAN"
old_version="${deb_version}~ci"
sed -i "s/^Version: .*/Version: $old_version/" "$tmp/older/DEBIAN/control"
run_or_fail "build older Debian upgrade fixture" \
    dpkg-deb --build --root-owner-group "$tmp/older" "$tmp/older.deb"
: > "$tmp/dpkg-root/var/lib/dpkg/status"
run_or_fail "install older Debian fixture in private root" \
    dpkg --log="$tmp/dpkg.log" --force-not-root --force-depends \
    --root="$tmp/dpkg-root" --install "$tmp/older.deb"
check_file "older package installed executable" "$tmp/dpkg-root/usr/bin/afsun"
run_or_fail "upgrade private root to current Debian package" \
    dpkg --log="$tmp/dpkg.log" --force-not-root --force-depends \
    --root="$tmp/dpkg-root" --install "$deb"
status_file="$tmp/dpkg-root/var/lib/dpkg/status"
if ! grep -Fq "Version: $deb_version" "$status_file"; then
    observed=$(grep -F "Version:" "$status_file" | head -n 1 || true)
    fail "dpkg installed version: expected <$deb_version>; observed <$observed>"
fi
printf 'OK: dpkg installed version = %s\n' "$deb_version"
run_or_fail "remove Afsun from private dpkg root" \
    dpkg --log="$tmp/dpkg.log" --force-not-root --force-depends \
    --root="$tmp/dpkg-root" --remove afsun
if [ -e "$tmp/dpkg-root/usr/bin/afsun" ]; then
    fail "dpkg removal: expected executable to be absent; observed it still exists"
fi
printf 'OK: dpkg removal deleted the package executable\n'
echo "Validated package names, metadata, ELF architecture, contents, and install/upgrade/removal."
