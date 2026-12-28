#!/bin/sh
set -eu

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
test -s "$archive"
test -s "$deb"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT HUP INT TERM
tar -xzf "$archive" -C "$tmp"
bundle="$tmp/afsun-v${version}-linux-${machine_arch}"
for path in afsun README.md usage.md config.toml LICENSE THIRD_PARTY_NOTICES.md install.sh uninstall.sh; do
    test -f "$bundle/$path"
done
test -x "$bundle/afsun"
test -x "$bundle/install.sh"
test -x "$bundle/uninstall.sh"
"$bundle/afsun" --help >/dev/null

test "$(dpkg-deb --field "$deb" Package)" = afsun
test "$(dpkg-deb --field "$deb" Version)" = "$deb_version"
test "$(dpkg-deb --field "$deb" Architecture)" = "$deb_arch"
depends=$(dpkg-deb --field "$deb" Depends)
case "$depends" in
    *"libc6 (>= 2.35)"*"libgcc-s1 (>= 3.0)"*) ;;
    *) echo "Debian runtime dependencies are missing or unexpected: $depends" >&2; exit 1 ;;
esac
contents=$(dpkg-deb --contents "$deb")
case "$contents" in *"./usr/bin/afsun"*) ;; *) echo "Debian package is missing its executable" >&2; exit 1 ;; esac
case "$contents" in *"./usr/share/afsun/config.toml"*) ;; *) echo "Debian package is missing its example configuration" >&2; exit 1 ;; esac
dpkg-deb --extract "$deb" "$tmp/deb-root"
test -x "$tmp/deb-root/usr/bin/afsun"
"$tmp/deb-root/usr/bin/afsun" --help >/dev/null
for path in LICENSE THIRD_PARTY_NOTICES.md copyright; do
    test -s "$tmp/deb-root/usr/share/doc/afsun/$path"
done

# Exercise Debian install, upgrade, and removal in a private root as this user.
# No package scripts exist; force-depends is needed because this empty root does
# not contain its own libc or libgcc packages.
mkdir -p "$tmp/older/DEBIAN" "$tmp/dpkg-root/var/lib/dpkg" "$tmp/dpkg-root/var/log"
dpkg-deb --extract "$deb" "$tmp/older"
dpkg-deb --control "$deb" "$tmp/older/DEBIAN"
old_version="${deb_version}~ci"
sed -i "s/^Version: .*/Version: $old_version/" "$tmp/older/DEBIAN/control"
dpkg-deb --build --root-owner-group "$tmp/older" "$tmp/older.deb" >/dev/null
: > "$tmp/dpkg-root/var/lib/dpkg/status"
dpkg --log="$tmp/dpkg.log" --force-not-root --force-depends --root="$tmp/dpkg-root" --install "$tmp/older.deb" >/dev/null
test -x "$tmp/dpkg-root/usr/bin/afsun"
dpkg --log="$tmp/dpkg.log" --force-not-root --force-depends --root="$tmp/dpkg-root" --install "$deb" >/dev/null
grep -Fq "Version: $deb_version" "$tmp/dpkg-root/var/lib/dpkg/status"
dpkg --log="$tmp/dpkg.log" --force-not-root --force-depends --root="$tmp/dpkg-root" --remove afsun >/dev/null
test ! -e "$tmp/dpkg-root/usr/bin/afsun"
echo "Validated archive and Debian install/upgrade/removal in a temporary unprivileged root; no system devices or permissions were touched."
