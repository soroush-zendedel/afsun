#!/bin/sh
set -eu

if [ "$(id -u)" -eq 0 ]; then
    echo "Do not run the Afsun user uninstaller as root or with sudo." >&2
    exit 1
fi
if [ -z "${HOME:-}" ]; then
    echo "HOME is not set; cannot choose the user-local install directory." >&2
    exit 1
fi
prefix=${PREFIX:-"$HOME/.local"}
case "$prefix" in
    /*) ;;
    *) echo "PREFIX must be an absolute path." >&2; exit 1 ;;
esac

rm -f "$prefix/bin/afsun" "$prefix/share/afsun/config.toml"
rm -f "$prefix/share/doc/afsun/README.md" "$prefix/share/doc/afsun/usage.md" "$prefix/share/doc/afsun/LICENSE" "$prefix/share/doc/afsun/THIRD_PARTY_NOTICES.md"
rm -f "$prefix/share/doc/afsun/architecture/0021-hardware-bound-external-input.md" "$prefix/share/doc/afsun/architecture/0022-native-text-streaming.md" "$prefix/share/doc/afsun/examples/external_keyboard.py" "$prefix/share/doc/afsun/examples/keyboard_stream.py" "$prefix/share/doc/afsun/examples/demo_text_producer.py" "$prefix/share/doc/afsun/examples/llm_stream_producer.py" "$prefix/share/doc/afsun/examples/native_stream.rs" "$prefix/share/doc/afsun/docs/releases/v0.1.0-beta.1.md" "$prefix/share/doc/afsun/docs/releases/v0.1.0-beta.1-validation.md" "$prefix/share/doc/afsun/docs/releases/v0.1.0-beta.2.md" "$prefix/share/doc/afsun/docs/releases/v0.1.0-beta.2-validation.md" "$prefix/share/doc/afsun/docs/releases/v0.1.0-beta.3.md" "$prefix/share/doc/afsun/docs/releases/v0.1.0-beta.3-validation.md" "$prefix/share/doc/afsun/docs/releases/v0.1.0-alpha.3.md" "$prefix/share/doc/afsun/docs/releases/v0.1.0-alpha.3-validation.md"
rmdir "$prefix/share/doc/afsun/docs/releases" "$prefix/share/doc/afsun/docs" "$prefix/share/doc/afsun/architecture" "$prefix/share/doc/afsun/examples" "$prefix/share/doc/afsun" "$prefix/share/afsun" 2>/dev/null || true
echo "Removed Afsun user-local program files. User configuration, state, and permissions were not changed."
