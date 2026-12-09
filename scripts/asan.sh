#!/usr/bin/env bash
# Keep host build scripts separate from the instrumented target.
set -euo pipefail
toolchain="${NIGHTLY:-nightly-2026-04-23}"
host=$(rustc "+$toolchain" -vV | awk '/^host:/ {print $2}')
export CARGO_TARGET_DIR=target/asan
export CC="${CC:-clang}" CXX="${CXX:-clang++}"
export CFLAGS="-fsanitize=address -fno-omit-frame-pointer"
export CXXFLAGS="$CFLAGS"
export RUSTFLAGS="-Zsanitizer=address -Cforce-frame-pointers=yes"
export ASAN_OPTIONS=halt_on_error=1
cargo "+$toolchain" test --locked --target "$host" --bin ironmem --no-run
build="$CARGO_TARGET_DIR/$host/debug/build"
for lib in libsqlite3.a libsqlite_vec0.a libzstd.a libtree-sitter.a libtree-sitter-rust.a 'libring_core_*_.a' 'libaws_lc_*_crypto.a'; do
    found=false
    for archive in "$build"/*/out/$lib; do
        [[ -f "$archive" ]] || continue
        nm -u "$archive" > "$CARGO_TARGET_DIR/symbols.txt"
        grep -q __asan_report "$CARGO_TARGET_DIR/symbols.txt" || {
            echo "Missing ASan instrumentation in $archive" >&2
            exit 1
        }
        echo "ASan memory checks present in $archive"
        found=true
    done
    "$found" || { echo "Missing archive: $lib" >&2; exit 1; }
done
cargo "+$toolchain" test --locked --target "$host" --bin ironmem -- --test-threads=2
