PREFIX ?= $(HOME)/.local
DESTDIR ?=
CARGO ?= cargo
CARGO_TARGET_DIR ?= target
VERSION ?= $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
ARCH ?= $(shell uname -m)
DEB_ARCH ?= $(shell dpkg --print-architecture 2>/dev/null)
DEB_VERSION = $(subst -,~,$(VERSION))
PACKAGE = afsun-v$(VERSION)-linux-$(ARCH)
DEB_PACKAGE = afsun-v$(VERSION)-linux-$(DEB_ARCH).deb
DEB_STAGE := $(CARGO_TARGET_DIR)/deb/afsun
.PHONY: build release test check check-lean install uninstall package deb clean

build:
	$(CARGO) build --locked
release:
	$(CARGO) build --release --locked
test:
	$(CARGO) test --locked
	python3 -B -m unittest discover -s tests
check: test
	$(CARGO) fmt --check
	$(CARGO) clippy --locked --all-targets -- -D warnings
check-lean:
	CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 $(MAKE) check
install: release
	@if [ "$(shell id -u)" = "0" ]; then echo "make install is user-local; run it without sudo" >&2; exit 1; fi
	python3 tools/generate-third-party-notices.py "$(CARGO_TARGET_DIR)/THIRD_PARTY_NOTICES.md"
	install -Dm755 $(CARGO_TARGET_DIR)/release/afsun "$(DESTDIR)$(PREFIX)/bin/afsun"
	install -Dm644 packaging/config.toml "$(DESTDIR)$(PREFIX)/share/afsun/config.toml"
	install -Dm644 docs/usage.md "$(DESTDIR)$(PREFIX)/share/doc/afsun/usage.md"
	install -Dm644 LICENSE "$(DESTDIR)$(PREFIX)/share/doc/afsun/LICENSE"
	install -Dm644 "$(CARGO_TARGET_DIR)/THIRD_PARTY_NOTICES.md" "$(DESTDIR)$(PREFIX)/share/doc/afsun/THIRD_PARTY_NOTICES.md"
	install -Dm644 docs/architecture/0012-rootless-permissions.md "$(DESTDIR)$(PREFIX)/share/doc/afsun/architecture/0012-rootless-permissions.md"
	install -Dm644 docs/architecture/0013-first-run-installation.md "$(DESTDIR)$(PREFIX)/share/doc/afsun/architecture/0013-first-run-installation.md"
	install -Dm644 docs/architecture/0017-per-device-profiles.md "$(DESTDIR)$(PREFIX)/share/doc/afsun/architecture/0017-per-device-profiles.md"
	install -Dm644 docs/architecture/0018-sequential-macros.md "$(DESTDIR)$(PREFIX)/share/doc/afsun/architecture/0018-sequential-macros.md"
	install -Dm644 docs/architecture/0019-command-script-manager.md "$(DESTDIR)$(PREFIX)/share/doc/afsun/architecture/0019-command-script-manager.md"
	install -Dm644 docs/architecture/0020-native-notifications.md "$(DESTDIR)$(PREFIX)/share/doc/afsun/architecture/0020-native-notifications.md"
	install -Dm644 docs/architecture/0021-hardware-bound-external-input.md "$(DESTDIR)$(PREFIX)/share/doc/afsun/architecture/0021-hardware-bound-external-input.md"
	install -Dm644 docs/architecture/0022-native-text-streaming.md "$(DESTDIR)$(PREFIX)/share/doc/afsun/architecture/0022-native-text-streaming.md"
	install -Dm644 examples/external_keyboard.py "$(DESTDIR)$(PREFIX)/share/doc/afsun/examples/external_keyboard.py"
	install -Dm644 examples/keyboard_stream.py "$(DESTDIR)$(PREFIX)/share/doc/afsun/examples/keyboard_stream.py"
	install -Dm644 examples/demo_text_producer.py "$(DESTDIR)$(PREFIX)/share/doc/afsun/examples/demo_text_producer.py"
	install -Dm644 examples/llm_stream_producer.py "$(DESTDIR)$(PREFIX)/share/doc/afsun/examples/llm_stream_producer.py"
	install -Dm644 examples/native_stream.rs "$(DESTDIR)$(PREFIX)/share/doc/afsun/examples/native_stream.rs"
	install -Dm644 docs/releases/v0.1.0-beta.1.md "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs/releases/v0.1.0-beta.1.md"
	install -Dm644 docs/releases/v0.1.0-beta.1-validation.md "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs/releases/v0.1.0-beta.1-validation.md"
	install -Dm644 docs/releases/v0.1.0-beta.2.md "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs/releases/v0.1.0-beta.2.md"
	install -Dm644 docs/releases/v0.1.0-beta.2-validation.md "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs/releases/v0.1.0-beta.2-validation.md"
	install -Dm644 docs/releases/v0.1.0-beta.3.md "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs/releases/v0.1.0-beta.3.md"
	install -Dm644 docs/releases/v0.1.0-beta.3-validation.md "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs/releases/v0.1.0-beta.3-validation.md"
	install -Dm644 docs/releases/v0.2.0-beta.1.md "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs/releases/v0.2.0-beta.1.md"
	install -Dm644 docs/releases/v0.2.0-beta.1-validation.md "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs/releases/v0.2.0-beta.1-validation.md"
	install -Dm644 docs/releases/v0.1.0-alpha.3.md "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs/releases/v0.1.0-alpha.3.md"
	install -Dm644 docs/releases/v0.1.0-alpha.3-validation.md "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs/releases/v0.1.0-alpha.3-validation.md"
uninstall:
	@if [ "$(shell id -u)" = "0" ]; then echo "make uninstall is user-local; run it without sudo" >&2; exit 1; fi
	rm -f "$(DESTDIR)$(PREFIX)/bin/afsun" "$(DESTDIR)$(PREFIX)/share/afsun/config.toml"
	rm -f "$(DESTDIR)$(PREFIX)/share/doc/afsun/usage.md" "$(DESTDIR)$(PREFIX)/share/doc/afsun/LICENSE" "$(DESTDIR)$(PREFIX)/share/doc/afsun/THIRD_PARTY_NOTICES.md" "$(DESTDIR)$(PREFIX)/share/doc/afsun/architecture/0012-rootless-permissions.md" "$(DESTDIR)$(PREFIX)/share/doc/afsun/architecture/0013-first-run-installation.md" "$(DESTDIR)$(PREFIX)/share/doc/afsun/architecture/0017-per-device-profiles.md" "$(DESTDIR)$(PREFIX)/share/doc/afsun/architecture/0018-sequential-macros.md" "$(DESTDIR)$(PREFIX)/share/doc/afsun/architecture/0019-command-script-manager.md" "$(DESTDIR)$(PREFIX)/share/doc/afsun/architecture/0020-native-notifications.md" "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs/releases/v0.1.0-beta.1.md" "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs/releases/v0.1.0-beta.1-validation.md" "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs/releases/v0.1.0-beta.2.md" "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs/releases/v0.1.0-beta.2-validation.md" "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs/releases/v0.1.0-beta.3.md" "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs/releases/v0.1.0-beta.3-validation.md" "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs/releases/v0.2.0-beta.1.md" "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs/releases/v0.2.0-beta.1-validation.md" "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs/releases/v0.1.0-alpha.3.md" "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs/releases/v0.1.0-alpha.3-validation.md" "$(DESTDIR)$(PREFIX)/share/doc/afsun/architecture/0021-hardware-bound-external-input.md" "$(DESTDIR)$(PREFIX)/share/doc/afsun/architecture/0022-native-text-streaming.md" "$(DESTDIR)$(PREFIX)/share/doc/afsun/examples/external_keyboard.py" "$(DESTDIR)$(PREFIX)/share/doc/afsun/examples/keyboard_stream.py" "$(DESTDIR)$(PREFIX)/share/doc/afsun/examples/demo_text_producer.py" "$(DESTDIR)$(PREFIX)/share/doc/afsun/examples/llm_stream_producer.py" "$(DESTDIR)$(PREFIX)/share/doc/afsun/examples/native_stream.rs"
	rmdir "$(DESTDIR)$(PREFIX)/share/doc/afsun/examples" "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs/releases" "$(DESTDIR)$(PREFIX)/share/doc/afsun/docs" "$(DESTDIR)$(PREFIX)/share/doc/afsun/architecture" "$(DESTDIR)$(PREFIX)/share/doc/afsun" "$(DESTDIR)$(PREFIX)/share/afsun" 2>/dev/null || true
package: release
	python3 tools/generate-third-party-notices.py "$(CARGO_TARGET_DIR)/THIRD_PARTY_NOTICES.md"
	install -Dm755 $(CARGO_TARGET_DIR)/release/afsun $(CARGO_TARGET_DIR)/$(PACKAGE)/afsun
	install -Dm644 README.md $(CARGO_TARGET_DIR)/$(PACKAGE)/README.md
	install -Dm644 LICENSE $(CARGO_TARGET_DIR)/$(PACKAGE)/LICENSE
	install -Dm644 "$(CARGO_TARGET_DIR)/THIRD_PARTY_NOTICES.md" $(CARGO_TARGET_DIR)/$(PACKAGE)/THIRD_PARTY_NOTICES.md
	install -Dm644 docs/usage.md $(CARGO_TARGET_DIR)/$(PACKAGE)/usage.md
	install -Dm644 packaging/config.toml $(CARGO_TARGET_DIR)/$(PACKAGE)/config.toml
	install -Dm644 docs/architecture/0012-rootless-permissions.md $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/architecture/0012-rootless-permissions.md
	install -Dm644 docs/architecture/0013-first-run-installation.md $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/architecture/0013-first-run-installation.md
	install -Dm644 docs/architecture/0017-per-device-profiles.md $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/architecture/0017-per-device-profiles.md
	install -Dm644 docs/architecture/0018-sequential-macros.md $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/architecture/0018-sequential-macros.md
	install -Dm644 docs/architecture/0019-command-script-manager.md $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/architecture/0019-command-script-manager.md
	install -Dm644 docs/architecture/0020-native-notifications.md $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/architecture/0020-native-notifications.md
	install -Dm644 docs/architecture/0021-hardware-bound-external-input.md $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/architecture/0021-hardware-bound-external-input.md
	install -Dm644 docs/architecture/0022-native-text-streaming.md $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/architecture/0022-native-text-streaming.md
	install -Dm644 examples/external_keyboard.py $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/examples/external_keyboard.py
	install -Dm644 examples/keyboard_stream.py $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/examples/keyboard_stream.py
	install -Dm644 examples/demo_text_producer.py $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/examples/demo_text_producer.py
	install -Dm644 examples/llm_stream_producer.py $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/examples/llm_stream_producer.py
	install -Dm644 examples/native_stream.rs $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/examples/native_stream.rs
	install -Dm644 docs/hardware/stage10-rootless-udev-proposal.md $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/hardware/stage10-rootless-udev-proposal.md
	install -Dm644 docs/releases/v0.1.0-beta.1.md $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/releases/v0.1.0-beta.1.md
	install -Dm644 docs/releases/v0.1.0-beta.1-validation.md $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/releases/v0.1.0-beta.1-validation.md
	install -Dm644 docs/releases/v0.1.0-beta.2.md $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/releases/v0.1.0-beta.2.md
	install -Dm644 docs/releases/v0.1.0-beta.2-validation.md $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/releases/v0.1.0-beta.2-validation.md
	install -Dm644 docs/releases/v0.1.0-beta.3.md $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/releases/v0.1.0-beta.3.md
	install -Dm644 docs/releases/v0.1.0-beta.3-validation.md $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/releases/v0.1.0-beta.3-validation.md
	install -Dm644 docs/releases/v0.2.0-beta.1.md $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/releases/v0.2.0-beta.1.md
	install -Dm644 docs/releases/v0.2.0-beta.1-validation.md $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/releases/v0.2.0-beta.1-validation.md
	install -Dm644 docs/releases/v0.1.0-alpha.3.md $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/releases/v0.1.0-alpha.3.md
	install -Dm644 docs/releases/v0.1.0-alpha.3-validation.md $(CARGO_TARGET_DIR)/$(PACKAGE)/docs/releases/v0.1.0-alpha.3-validation.md
	install -Dm755 packaging/install-user.sh $(CARGO_TARGET_DIR)/$(PACKAGE)/install.sh
	install -Dm755 packaging/uninstall-user.sh $(CARGO_TARGET_DIR)/$(PACKAGE)/uninstall.sh
	tar -C $(CARGO_TARGET_DIR) -czf $(CARGO_TARGET_DIR)/$(PACKAGE).tar.gz $(PACKAGE)/afsun $(PACKAGE)/README.md $(PACKAGE)/LICENSE $(PACKAGE)/THIRD_PARTY_NOTICES.md $(PACKAGE)/usage.md $(PACKAGE)/config.toml $(PACKAGE)/install.sh $(PACKAGE)/uninstall.sh $(PACKAGE)/docs/architecture/0012-rootless-permissions.md $(PACKAGE)/docs/architecture/0013-first-run-installation.md $(PACKAGE)/docs/architecture/0017-per-device-profiles.md $(PACKAGE)/docs/architecture/0018-sequential-macros.md $(PACKAGE)/docs/architecture/0019-command-script-manager.md $(PACKAGE)/docs/architecture/0020-native-notifications.md $(PACKAGE)/docs/hardware/stage10-rootless-udev-proposal.md $(PACKAGE)/docs/releases/v0.1.0-beta.1.md $(PACKAGE)/docs/releases/v0.1.0-beta.2.md $(PACKAGE)/docs/releases/v0.1.0-beta.3.md $(PACKAGE)/docs/releases/v0.2.0-beta.1.md $(PACKAGE)/docs/releases/v0.1.0-beta.1-validation.md $(PACKAGE)/docs/releases/v0.1.0-beta.2-validation.md $(PACKAGE)/docs/releases/v0.1.0-beta.3-validation.md $(PACKAGE)/docs/releases/v0.2.0-beta.1-validation.md $(PACKAGE)/docs/releases/v0.1.0-alpha.3.md $(PACKAGE)/docs/releases/v0.1.0-alpha.3-validation.md $(PACKAGE)/docs/architecture/0021-hardware-bound-external-input.md $(PACKAGE)/docs/architecture/0022-native-text-streaming.md $(PACKAGE)/docs/examples/external_keyboard.py $(PACKAGE)/docs/examples/keyboard_stream.py $(PACKAGE)/docs/examples/demo_text_producer.py $(PACKAGE)/docs/examples/llm_stream_producer.py $(PACKAGE)/docs/examples/native_stream.rs
deb: release
	@command -v dpkg-deb >/dev/null 2>&1 || { echo "make deb requires dpkg-deb; use make package for a Linux archive" >&2; exit 1; }
	@test -n "$(DEB_ARCH)" || { echo "could not detect Debian architecture; set DEB_ARCH explicitly" >&2; exit 1; }
	rm -rf $(DEB_STAGE)
	python3 tools/generate-third-party-notices.py "$(CARGO_TARGET_DIR)/THIRD_PARTY_NOTICES.md"
	install -Dm755 $(CARGO_TARGET_DIR)/release/afsun $(DEB_STAGE)/usr/bin/afsun
	install -Dm644 LICENSE $(DEB_STAGE)/usr/share/doc/afsun/LICENSE
	install -Dm644 "$(CARGO_TARGET_DIR)/THIRD_PARTY_NOTICES.md" $(DEB_STAGE)/usr/share/doc/afsun/THIRD_PARTY_NOTICES.md
	install -Dm644 packaging/debian/copyright $(DEB_STAGE)/usr/share/doc/afsun/copyright
	install -Dm644 packaging/config.toml $(DEB_STAGE)/usr/share/afsun/config.toml
	install -Dm644 docs/usage.md $(DEB_STAGE)/usr/share/doc/afsun/usage.md
	install -Dm644 docs/architecture/0012-rootless-permissions.md $(DEB_STAGE)/usr/share/doc/afsun/architecture/0012-rootless-permissions.md
	install -Dm644 docs/architecture/0013-first-run-installation.md $(DEB_STAGE)/usr/share/doc/afsun/architecture/0013-first-run-installation.md
	install -Dm644 docs/architecture/0017-per-device-profiles.md $(DEB_STAGE)/usr/share/doc/afsun/architecture/0017-per-device-profiles.md
	install -Dm644 docs/architecture/0018-sequential-macros.md $(DEB_STAGE)/usr/share/doc/afsun/architecture/0018-sequential-macros.md
	install -Dm644 docs/architecture/0019-command-script-manager.md $(DEB_STAGE)/usr/share/doc/afsun/architecture/0019-command-script-manager.md
	install -Dm644 docs/architecture/0020-native-notifications.md $(DEB_STAGE)/usr/share/doc/afsun/architecture/0020-native-notifications.md
	install -Dm644 docs/architecture/0021-hardware-bound-external-input.md $(DEB_STAGE)/usr/share/doc/afsun/architecture/0021-hardware-bound-external-input.md
	install -Dm644 docs/architecture/0022-native-text-streaming.md $(DEB_STAGE)/usr/share/doc/afsun/architecture/0022-native-text-streaming.md
	install -Dm644 examples/external_keyboard.py $(DEB_STAGE)/usr/share/doc/afsun/examples/external_keyboard.py
	install -Dm644 examples/keyboard_stream.py $(DEB_STAGE)/usr/share/doc/afsun/examples/keyboard_stream.py
	install -Dm644 examples/demo_text_producer.py $(DEB_STAGE)/usr/share/doc/afsun/examples/demo_text_producer.py
	install -Dm644 examples/llm_stream_producer.py $(DEB_STAGE)/usr/share/doc/afsun/examples/llm_stream_producer.py
	install -Dm644 examples/native_stream.rs $(DEB_STAGE)/usr/share/doc/afsun/examples/native_stream.rs
	install -Dm644 docs/releases/v0.1.0-beta.1.md $(DEB_STAGE)/usr/share/doc/afsun/docs/releases/v0.1.0-beta.1.md
	install -Dm644 docs/releases/v0.1.0-beta.1-validation.md $(DEB_STAGE)/usr/share/doc/afsun/docs/releases/v0.1.0-beta.1-validation.md
	install -Dm644 docs/releases/v0.1.0-beta.2.md $(DEB_STAGE)/usr/share/doc/afsun/docs/releases/v0.1.0-beta.2.md
	install -Dm644 docs/releases/v0.1.0-beta.2-validation.md $(DEB_STAGE)/usr/share/doc/afsun/docs/releases/v0.1.0-beta.2-validation.md
	install -Dm644 docs/releases/v0.1.0-beta.3.md $(DEB_STAGE)/usr/share/doc/afsun/docs/releases/v0.1.0-beta.3.md
	install -Dm644 docs/releases/v0.1.0-beta.3-validation.md $(DEB_STAGE)/usr/share/doc/afsun/docs/releases/v0.1.0-beta.3-validation.md
	install -Dm644 docs/releases/v0.2.0-beta.1.md $(DEB_STAGE)/usr/share/doc/afsun/docs/releases/v0.2.0-beta.1.md
	install -Dm644 docs/releases/v0.2.0-beta.1-validation.md $(DEB_STAGE)/usr/share/doc/afsun/docs/releases/v0.2.0-beta.1-validation.md
	install -Dm644 docs/releases/v0.1.0-alpha.3.md $(DEB_STAGE)/usr/share/doc/afsun/docs/releases/v0.1.0-alpha.3.md
	install -Dm644 docs/releases/v0.1.0-alpha.3-validation.md $(DEB_STAGE)/usr/share/doc/afsun/docs/releases/v0.1.0-alpha.3-validation.md
	mkdir -p $(DEB_STAGE)/DEBIAN
	sed -e 's/@VERSION@/$(DEB_VERSION)/g' -e 's/@ARCH@/$(DEB_ARCH)/g' packaging/debian/control.in > $(DEB_STAGE)/DEBIAN/control
	dpkg-deb --build --root-owner-group $(DEB_STAGE) $(CARGO_TARGET_DIR)/$(DEB_PACKAGE)
clean:
	$(CARGO) clean
