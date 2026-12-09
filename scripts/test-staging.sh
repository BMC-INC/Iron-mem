#!/usr/bin/env bash
set -euo pipefail
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
export DESTDIR="$stage/stage with spaces" PREFIX=/usr
export BINARY="${1:-target/debug/ironmem}"
make install
installed="$DESTDIR/usr/bin/ironmem"
cmp "$BINARY" "$installed"
LLVM_PROFILE_FILE="$stage/staging-%p.profraw" "$installed" --version
touch "$DESTDIR/usr/bin/keep"
make uninstall
test ! -e "$installed"
test -f "$DESTDIR/usr/bin/keep"
