# POSIX package staging for the standalone binary. No user configuration changes.
PREFIX ?= /usr/local
bindir ?= $(PREFIX)/bin
CARGO_TARGET_DIR ?= target
BINARY ?= $(CARGO_TARGET_DIR)/release/ironmem
.PHONY: all install uninstall check
all:
	cargo build --release --locked
check:
	cargo fmt --check
	cargo clippy --locked --all-targets -- -D warnings
	cargo test --locked
install:
	test -x "$(BINARY)"
	install -d "$(DESTDIR)$(bindir)"
	install -m 755 "$(BINARY)" "$(DESTDIR)$(bindir)/ironmem"
uninstall:
	rm -f "$(DESTDIR)$(bindir)/ironmem"

.PHONY: dev
dev:
	python3 -m venv target/dev-tools
	target/dev-tools/bin/python -m pip install mcp==1.30.0 tree-sitter==0.25.2 tree-sitter-rust==0.24.0 ./sdk/python
	npm ci --prefix sdk/typescript
	npm run build --prefix sdk/typescript
	npm ci --prefix deploy/cloudflare-gateway
	cargo test --locked --no-run
	cargo build --locked
