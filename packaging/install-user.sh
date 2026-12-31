#!/bin/sh
set -eu

if [ "$(id -u)" -eq 0 ]; then
    echo "Do not run the Afsun user installer as root or with sudo." >&2
    exit 1
fi
if [ -z "${HOME:-}" ]; then
    echo "HOME is not set; cannot choose a user-local install directory." >&2
    exit 1
fi

prefix=${PREFIX:-"$HOME/.local"}
case "$prefix" in
    /*) ;;
    *) echo "PREFIX must be an absolute path." >&2; exit 1 ;;
esac
bundle_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
for file in afsun config.toml README.md usage.md LICENSE THIRD_PARTY_NOTICES.md; do
    if [ ! -f "$bundle_dir/$file" ]; then
        echo "Release archive is incomplete: missing $file." >&2
        exit 1
    fi
done
version=$("$bundle_dir/afsun" --version)
case "$version" in
    "afsun "*) release_doc="$bundle_dir/docs/releases/v${version#afsun }.md" ;;
    *) echo "Cannot identify Afsun version from bundled executable: $version" >&2; exit 1 ;;
esac
if [ ! -s "$release_doc" ]; then
    echo "Release archive is incomplete: missing $release_doc." >&2
    exit 1
fi

install -Dm755 "$bundle_dir/afsun" "$prefix/bin/afsun"
install -Dm644 "$bundle_dir/config.toml" "$prefix/share/afsun/config.toml"
install -Dm644 "$bundle_dir/README.md" "$prefix/share/doc/afsun/README.md"
install -Dm644 "$bundle_dir/usage.md" "$prefix/share/doc/afsun/usage.md"
install -Dm644 "$bundle_dir/LICENSE" "$prefix/share/doc/afsun/LICENSE"
install -Dm644 "$bundle_dir/THIRD_PARTY_NOTICES.md" "$prefix/share/doc/afsun/THIRD_PARTY_NOTICES.md"
for file in architecture/0021-hardware-bound-external-input.md architecture/0022-native-text-streaming.md examples/external_keyboard.py examples/keyboard_stream.py examples/demo_text_producer.py examples/llm_stream_producer.py examples/native_stream.rs; do
    if [ ! -s "$bundle_dir/docs/$file" ]; then
        echo "Release archive is incomplete: missing docs/$file." >&2
        exit 1
    fi
    install -Dm644 "$bundle_dir/docs/$file" "$prefix/share/doc/afsun/$file"
done
for release_doc in "$bundle_dir"/docs/releases/*.md; do
    if [ ! -s "$release_doc" ]; then
        echo "Release archive contains no release documentation." >&2
        exit 1
    fi
    install -Dm644 "$release_doc" "$prefix/share/doc/afsun/docs/releases/${release_doc##*/}"
done
echo "Installed Afsun under $prefix. User configuration and device permissions were not changed."
case ":${PATH:-}:" in
    *":$prefix/bin:"*) ;;
    *) echo "Add $prefix/bin to PATH, then run: afsun setup" ;;
esac
