PREFIX ?= $(HOME)/.local
DESTDIR ?=
CARGO ?= cargo
PACKAGE := afsun-$(shell uname -m)-linux
.PHONY: build release test check install package clean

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
install: release
	install -Dm755 target/release/afsun "$(DESTDIR)$(PREFIX)/bin/afsun"
	install -Dm644 packaging/config.toml "$(DESTDIR)$(PREFIX)/share/afsun/config.toml"
	install -Dm644 docs/usage.md "$(DESTDIR)$(PREFIX)/share/doc/afsun/usage.md"
package: release
	install -Dm755 target/release/afsun target/$(PACKAGE)/afsun
	install -m644 packaging/config.toml docs/usage.md target/$(PACKAGE)/
	tar -C target -czf target/$(PACKAGE).tar.gz $(PACKAGE)/afsun $(PACKAGE)/usage.md $(PACKAGE)/config.toml
clean:
	$(CARGO) clean
