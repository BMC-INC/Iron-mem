<p align="center">
  <img src="memorylogo.png" alt="IronMem" width="100">
</p>

# IronMem

**Persistent, source-backed memory for AI coding assistants.**

IronMem helps developers carry project decisions, fixes, and useful context between
coding sessions. It stores memory in a database you control, retrieves relevant
evidence, and lets an assistant expand a summary back to its original source.
One Rust executable provides a CLI, MCP server, REST API, and local workbench.

[![CI](https://github.com/BMC-INC/Iron-mem/actions/workflows/rust.yml/badge.svg)](https://github.com/BMC-INC/Iron-mem/actions/workflows/rust.yml)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-blue.svg)](LICENSE)
[![OpenSSF Best Practices](https://www.bestpractices.dev/projects/17204/badge)](https://www.bestpractices.dev/projects/17204)

[Install](#install) · [Connect an assistant](#mcp-setup) · [Reference](docs/reference.md) · [Evaluation](#benchmarks) · [Privacy](PRIVACY.md)

## What it does

| Capability | Why it matters |
| --- | --- |
| Project and user memory | Keep project decisions separate from preferences that apply across projects. |
| Keyword, vector, and graph retrieval | Find useful context without copying an entire conversation into each prompt. Vector search depends on the configured embedder. |
| Exact source recovery | Inspect the original transcript or tool evidence behind a compressed memory. |
| Governed retrieval | Apply provenance, namespace, consent, classification, and influence controls before returning memory. |
| Snapshots and recovery | Export recoverable project checkpoints and retain verified database backups during upgrades. |
| Shared client interfaces | Use the same store from CLI, MCP clients, REST integrations, and the local workbench. |

Local session extraction needs no model API key. Claude Code hooks can capture
supported session activity automatically; other clients use MCP tools or their
own integration. The separate [Cursor plugin](https://github.com/BMC-INC/ironmem-cursor-plugin)
provides guided recall and explicit, user-requested saving.

[Governance](GOVERNANCE.md) · [Roadmap](docs/roadmap.md) · [Test results](docs/assurance.md) · [Security assurance](docs/security-assurance.md)

## Project status

The source reports **0.5.2**. Read the [candidate notes](docs/releases/v0.5.2.md) before testing on a copy. A source version does not indicate a published release.
See [releases](https://github.com/BMC-INC/Iron-mem/releases) and
[release procedure](RELEASING.md) for packaged builds.

The default path uses SQLite and local extraction. PostgreSQL and external vector
or graph backends have additional setup and validation requirements. Structured
temporal assertions, working-set selection, chunked writes, and idle synthesis
are opt-in. See the [capability reference](docs/reference.md#current-v040-capabilities)
and [storage methodology](docs/benchmarks/memory-density/README.md).

Memory can be incomplete or wrong. Source evidence and policy controls help a
caller evaluate it; they do not establish model accuracy, regulatory compliance,
or immunity to prompt injection.

## Install

Source builds require **Rust/Cargo, Python 3.9+, and Git**. The SQLx drivers require Rust 1.94 or newer.

### macOS and Linux

```sh
git clone https://github.com/BMC-INC/Iron-mem.git
cd Iron-mem
./install.sh --no-hooks
export PATH="$HOME/.ironmem/bin:$PATH"
ironmem --version
```

This installs the runtime and writes an MCP configuration with its absolute
executable path. To also register Claude Code lifecycle hooks, omit `--no-hooks`.
Add the printed PATH line to your shell configuration if you want it to persist.

### Windows PowerShell

```powershell
git clone https://github.com/BMC-INC/Iron-mem.git
cd Iron-mem
powershell -ExecutionPolicy Bypass -File install.ps1
& "$env:USERPROFILE\.ironmem\bin\ironmem.exe" --version
```

Windows integrations use MCP. Follow the installer's printed instructions to add
the executable directory to your user PATH.

For upgrades, stop existing IronMem processes and keep the verified backup the
installer creates. External databases need their own backup. See
[installation and recovery](docs/installation-and-recovery.md).

## CLI

From a project directory, save and retrieve a harmless project decision:

```sh
ironmem status
ironmem remember "This project uses SQLite for its local cache." --kind architecture
ironmem search "local cache"
```

Expected result: the saved decision appears in the search results. These commands
use the configured memory store. For a disposable evaluation, follow
[isolate a trial](docs/installation-and-recovery.md#isolate-a-trial).

Use `ironmem --help` for commands and `ironmem COMMAND --help` for options.
The [CLI reference](docs/reference.md#cli) covers diagnostics, snapshots,
extraction recovery, policy controls, and source inspection.

## MCP Setup

The installer creates `~/.ironmem/mcp.json` with an absolute executable path and
explicit settings file. Merge its IronMem entry into your client's MCP settings,
preserving other configured servers. GUI apps may not inherit your shell PATH.

| Client | Setup |
| --- | --- |
| Cursor | [Dedicated plugin and local installer](https://github.com/BMC-INC/ironmem-cursor-plugin) or [manual MCP setup](docs/reference.md#cursor-mcp-setup) |
| Claude Code | [MCP and optional lifecycle hooks](docs/reference.md#claude-code-mcp-setup) |
| Claude Desktop | [Stdio MCP configuration](docs/reference.md#claude-desktop-mcp-setup) |
| Codex | [MCP configuration](docs/reference.md#codex-mcp-setup) |
| Other clients | [Transport and client guide](docs/reference.md#mcp-setup) |

After connecting, call `get_status`, save a synthetic project fact with
`remember`, and retrieve it with `search_memories`. Client support depends on its
MCP configuration and policies. A successful standalone protocol check does not
prove that every client UI has loaded the server.

## How it works

```mermaid
flowchart LR
    A[Session activity or explicit fact] --> B[Local extraction and source archive]
    B --> C[Memory database]
    C --> D[Retrieval and policy checks]
    D --> E[Relevant context for the assistant]
    E --> F[Expand original evidence when needed]
```

The default database is `~/.ironmem/mem.db`. Settings live in
`~/.ironmem/settings.json`. Context injection can write `IRONMEM.md` into a
project. Keep databases, generated memory context, credentials, and private
transcripts out of public commits.

Local extraction is the default, but it is not a global network switch. Optional
cloud enrichment, explicit profile refresh, reranking, synthesis, remote
backends, and your assistant's model calls have separate data flows. Read the
[privacy guide](PRIVACY.md) before enabling them.

## Benchmarks

IronMem publishes the harnesses and evidence needed to examine its claims:

- **LoCoMo:** a recorded run achieved **72.4%** on 1,540 scored questions using
  Gemini 2.5 Pro as answerer and judge, hybrid retrieval, and the documented
  synthesis and normalized-hint supplements. It excluded 446 adversarial
  questions from the headline. [Artifacts, configuration, and limitations](https://github.com/BMC-INC/ironmem-locomo-benchmark).
- **Reliability:** [recorded recovery, installation, and scale checks](docs/benchmarks/reliability/VALIDATION.md)
  include failure cases and their scope. The small local-model coding canary did
  **not** establish a coding-accuracy advantage.
- **Storage and context:** [memory-density measurements](docs/benchmarks/memory-density/README.md)
  distinguish synthetic storage savings, latency, context budgets, and unscored
  accuracy. They do not establish a general model-quality improvement.
- **LongMemEval:** the [harness guide](docs/reference.md#longmemeval) supports
  checkpointed evaluations and same-model full-context baselines.

These are configuration-specific results, not an independent product
certification or a ranking against systems tested with different protocols.

## Development and verification

```sh
cargo build --locked
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo run --locked --quiet -- eval --out target/eval-reports
python3 scripts/test_reliability_tools.py
```

[CI](https://github.com/BMC-INC/Iron-mem/actions/workflows/rust.yml) builds and tests
the default feature set on Linux, macOS, and Windows, with separate PostgreSQL
integration checks. Optional ONNX/GPU paths require their own validation. The
newcomer rehearsal uses disposable settings and databases, not personal memory.

## Documentation

- [Complete capability, client, CLI, and configuration reference](docs/reference.md)
- [Installation, upgrade, rollback, and recovery](docs/installation-and-recovery.md)
- [Diagnostics and retention](docs/architecture/diagnostics-and-retention.md)
- [Temporal assertions](docs/architecture/temporal-assertions.md)
- [Sleep-cycle automation](docs/sleep-cycle-autocompress.md)
- [Changelog](CHANGELOG.md), [contributing](CONTRIBUTING.md), and [security reporting](SECURITY.md)

## Contributing and support

Use [issues](https://github.com/BMC-INC/Iron-mem/issues) for reproducible bugs and
feature proposals. Include the source commit or build version, platform,
configuration with secrets removed, and a minimal example. See
[CONTRIBUTING.md](CONTRIBUTING.md) before submitting a change.

## License

[Apache-2.0](LICENSE). Maintained by [ExecLayer Inc.](https://www.execlayer.io/).

## Company chat capture

See [company chat capture](docs/releases/capture-0.5.0.md) for the client
matrix, approved export folders and managed conversation feeds. Existing
MCP access alone cannot confirm that a chat reached storage. The sync
commands run separately and leave your current connections in place.

See [consolidation and contradiction policies](docs/releases/v0.5.2.md) for caller behavior and fixture settings.

## Tools and locations

Use an isolated home and an existing development database. Set `CFG` to a
private settings file with an absolute SQLite `db_path`. Unset `DATABASE_URL`.
Keep copies and reports outside the checkout. The index contains sensitive
search terms even though it stores no second copy of the transcript text.

| Tool | Location and version | Check or run |
| --- | --- | --- |
| Rust, Cargo, rustfmt and Clippy | Stable toolchain on PATH, tested with Cargo 1.99.0. Dependencies in Cargo.lock and the Cargo registry under CARGO_HOME | `cargo test --locked`, `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings` |
| IronMem and bundled SQLite FTS5 | This repository, Cargo.lock, SQLite 3.43+ for contentless deletes | `cargo build --locked`, then use `${CARGO_TARGET_DIR:-target}/debug/ironmem` |
| Git | PATH, 2.31+ for absolute common directory paths | `git --version`, `git rev-parse --show-toplevel --git-common-dir` |
| Python and MCP SDK | Python 3.12+ on PATH, MCP 1.30.0 in a test environment. Python 3.14+ includes compression.zstd for independent blob checks | `python scripts/smoke_mcp_sdk.py --binary "$BIN" --expected-version 0.5.2` and the same arguments for `scripts/smoke_mcp_http_sdk.py` |
| Hook and workflow checks | Bash, curl, Python and OpenSSL on PATH. Scripts in this repository | `bash scripts/test_claude_hooks.sh`, `python3 scripts/test_codex_hooks.py --binary "$BIN"`, `python3 scripts/test_offline_workflows.py "$BIN"`, `python3 scripts/test_tls_rejection.py "$BIN"` |
| Gateway and TypeScript tests | Node 24 on PATH, TypeScript 5.9.3 per sdk/typescript/package-lock.json | `node --test deploy/cloudflare-gateway/test/*.test.js`, `cd sdk/typescript && npm test` |
| PostgreSQL integration | PostgreSQL 16, disposable cluster only | `pg_ctl --version`, set `IRONMEM_TEST_POSTGRES_URL` for the isolated tests in .github/workflows/rust.yml |
| Python coverage fixtures | Python 3.12, tree-sitter 0.25.2 and tree-sitter-rust 0.24.0 from the assurance workflow. Use a temporary module path if the local interpreter lacks these pins | `python3.12 scripts/test_statement_coverage.py` |
| Synthetic capture and retrieval | This repository owns the fixtures in tests/fixtures/density and the scripts in scripts/. Keep outputs in a private temporary directory | `python3 scripts/test_capture_reliability.py "$BIN"`, `"$BIN" eval --out "$TMPDIR/eval"` |
| Offline history and attribution | Python 3.12+ standard library, scripts in this repository. Use private JSON exports and a separate archive per account | `python3 scripts/test_ironmem_history.py`, `python3 scripts/ironmem_attribution.py --copy "$COPY"` |
| Experimental context export | Python 3.14+ with compression.zstd on PATH, synthetic local SQLite fixture | `python3 scripts/test_ironmem_experience.py "$BIN"` |
| Optional local embeddings | Cargo feature local-onnx, fastembed and ORT versions in Cargo.lock. IronMem owns the BGE small English v1.5 model cache under `$HOME/.ironmem/fastembed_cache` | `cargo build --release --locked --offline --features local-onnx --timings` requires cached dependencies and ORT. Use an isolated, preseeded home when testing. |
| Independent vector diagnostics | Optional Python 3.13 environment on PATH with NumPy 2.5.5, ONNX Runtime 1.23.2 and tokenizers 0.23.3. Read the pinned Xenova BGE small English v1.5 ONNX and tokenizer files from an isolated cache copy. No training data | `python3.13 -c 'import numpy, onnxruntime, tokenizers; print(numpy.__version__, onnxruntime.__version__, tokenizers.__version__)'` |
| Managed chat sync | Python 3.12+ standard library on PATH. IronMem owns scripts/ironmem_sync.py and its local fixtures. Use private .imhistory files outside the repository | `python3 scripts/test_ironmem_sync.py` |
| Blind relevance review | Python 3.12+ on PATH, scripts/ironmem_relevance.py and local delivered.txt reports from the Rust snapshot probe | `python3 scripts/test_ironmem_relevance.py` |
| Local cross-encoder | Same Cargo feature and cache as BGE above. Tested with rozgo/bge-reranker-v2-m3 revision fbd57b17b4db111a9d16813bb08b4c804fac18e9 and Xenova/bge-small-en-v1.5 revision ea104dacec62c0de699686887e3f920caeb4f3e3 | `cargo test --locked --features local-onnx`. See [probe instructions](docs/releases/v0.5.0.md#offline-qualification). |
| POSIX install rehearsal | GNU Make 3.81 or later, Bash and install on PATH. The root Makefile stages a disposable copy | `bash scripts/test-staging.sh "$BIN"` |
| Standalone blob store | Rust and Cargo on PATH, independent lockfile in crates/ironmem-blob | `cargo test --locked --manifest-path crates/ironmem-blob/Cargo.toml` |
| Branch and statement coverage | cargo-llvm-cov 0.8.5 on PATH and llvm-tools-preview for stable and nightly-2026-04-23. See .github/workflows/assurance.yml | `cargo llvm-cov --version`, `bash scripts/measure-coverage.sh` with a disposable PostgreSQL database |
| AddressSanitizer | nightly-2026-04-23 and Clang on PATH. For macOS with an incompatible Apple runtime, use upstream Clang 21.1 from ziglang 0.16.0 in a temporary environment | `zig clang --version`. Set ZIG_ROOT to the directory containing zig and lib/include. Set CC to a local wrapper that runs `exec "$ZIG_ROOT/zig" clang -resource-dir "$ZIG_ROOT/lib" -isysroot "$(xcrun --sdk macosx --show-sdk-path)" "$@"`, then run `bash scripts/asan.sh` |
| Release verification | GitHub CLI 2 on PATH, Cosign 3.1.5 from .github/actions/sign-release on the runner, Python 3.12 and scripts/release_manifest.py | `gh --version`, `cosign version`, `python3.12 scripts/test_release_manifest.py`. See [candidate and release verification](RELEASING.md). |
| Editorial review | Sovereign Clean CLI on PATH | `sclean review --json README.md` |

Set `BIN` to the development binary above. These commands need no model,
adapter, provider credentials or training data.

- `"$BIN" --config "$CFG" doctor --json` reports local timestamps in Unix seconds. Omit `--json` for text. An idle session or missing skim warrants review. Neither establishes a client failure.
- `"$BIN" --config "$CFG" index-sources` counts eligible session transcripts. Add `--apply` to verify and index them. A rerun skips linked hashes. New compression checks for the index. Unlinked observations need a governed parent before recall. A question containing one hyphenated part number uses phrase matching. Add the word `family` for prefix matching.
- Run `"$BIN" --config "$CFG" capture-note --event-id "$EVENT_ID"` in the intended workspace and supply approved text on stdin. This creates a closed local session. Use a unique event ID per note. Retry with the same text and event ID in the same workspace. The command returns the memory ID.
- Set `IRONMEM_INCLUDE_BENCHMARKS=1` for a single local `search` or `search-global` invocation to include the known LoCoMo imports. This does not change access policy. The manifest in src/reliability.rs lists the verified paths.
- For a private ranking check, put an authorized SQLite copy named `test.db` and a file named `queries` with one query per line in a new private directory. Set `IRONMEM_AUDIT_DIR` to that directory and run `cargo test --locked --bin ironmem snapshot_probe -- --ignored --nocapture`. The test writes query strings, elapsed milliseconds and candidate IDs to `ranking.txt`. This measures ranking before the delivery gate.

Run `"$BIN" --config "$CFG" repair-skims` to preview missing overviews.
For the import guide, index retirement and recovery procedure, see
[version 0.5.0](docs/releases/v0.5.0.md).
