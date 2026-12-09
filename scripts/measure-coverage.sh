#!/usr/bin/env bash
# Run only against an isolated test database, never an operator's memory store.
set -euo pipefail
toolchain="${NIGHTLY:-nightly-2026-04-23}"
host=$(rustc +stable -vV | awk '/^host:/ {print $2}')
export LLVM_COV="$(rustc +stable --print sysroot)/lib/rustlib/$host/bin/llvm-cov"
export LLVM_PROFDATA="$(rustc "+$toolchain" --print sysroot)/lib/rustlib/$host/bin/llvm-profdata"
cargo "+$toolchain" llvm-cov --locked --branch --no-report -- --show-output
if [[ -n "${IRONMEM_TEST_POSTGRES_URL:-}" ]]; then
    cargo "+$toolchain" llvm-cov --locked --branch --no-report --bin ironmem -- \
        postgres_foundations access_postgres assertions_postgres --ignored --test-threads=1
fi
cargo "+$toolchain" llvm-cov run --locked --branch --no-report -- eval --out target/eval-reports
LLVM_PROFILE_FILE="$PWD/target/llvm-cov-target/Iron-mem-%p-%m.profraw" \
    python3 scripts/test_offline_workflows.py target/llvm-cov-target/debug/ironmem
LLVM_PROFILE_FILE="$PWD/target/llvm-cov-target/Iron-mem-%p-%m.profraw" \
    python3 scripts/test_tls_rejection.py target/llvm-cov-target/debug/ironmem
cargo "+$toolchain" llvm-cov report --json --output-path target/coverage.json
python3 scripts/coverage.py target/coverage.json | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
python3 scripts/statement_coverage.py target/coverage.json | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
