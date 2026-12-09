#!/usr/bin/env bash
# Same host and source checkout, two empty Cargo target directories.
set -euo pipefail
mkdir -p target
root=$(mktemp -d "$PWD/target/repeat.XXXXXX")
trap 'rm -rf "$root"' EXIT
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
export SOURCE_DATE_EPOCH="$(git log -1 --format=%ct)"
for n in 1 2; do
    export CARGO_TARGET_DIR="$root/build"
    cargo build --locked --offline --bin ironmem
    cp "$CARGO_TARGET_DIR/debug/ironmem" "$root/binary-$n"
    rm -rf "$CARGO_TARGET_DIR"
done
shasum -a 256 "$root"/binary-*
cmp "$root/binary-1" "$root/binary-2"
