# Changelog

All notable changes to IronMem will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## Unreleased

### [0.5.2 candidate](docs/releases/v0.5.2.md)

- Consolidate duplicate statements within a project without reducing source relevance. Preserve corrections, negation and changed measurements.
- Report unresolved contradictions in recall decisions. Test advisory and strict behavior through MCP and REST.
- Check observer lineage on the retrieved observation that matched the query.

### [0.5.1 candidate](docs/releases/v0.5.1.md)

- Return HTTP 503 when Cloudflare signing keys are unavailable. Keep the existing login and reject invalid assertions.
- Limit retries to discovery requests at the gateway. A lost response to a write still requires a readback before another save.
- Count pending recovery work in SQL and group audit events before computing status. SQLite reads project metadata without loading each summary.
- Use ThinLTO and 16 code generation units for release builds. CI keeps the same Rust test suites and adds gateway checks.

### [0.5.0 candidate](docs/releases/v0.5.0.md)

- Keep known benchmark imports out of ordinary recall. Search verified transcripts through an optional SQLite index.
- Record approved notes atomically. Add local recovery previews and an offline conversation archive for each account.
- Show observed engineering activity separately from extracted facts. Test optional assistant capture and research context export on private fixtures.
- Process approved conversation exports and managed message feeds incrementally. Keep the archive and checkpoint for each account separate.
- Add quoted phrase lookup, an optional local reranker with no LLM fallback and a blind review workflow.
- Recheck research dependencies on each turn. Keep feedback in the current session and fit supporting evidence into the context budget.

- CLI, REST and MCP reject unrecognized memory governance labels before storing
  a record. Clients that sent misspelled labels and relied on fallback values
  must correct the value or omit the optional field.
- MCP checks every tool request against its published schema. Unknown fields
  and invalid types return an invalid-parameters error. Bounded CLI result
  limits follow the same 1–10,000 range as REST and MCP.
- The release workflow signs the source and binary manifest with Sigstore.
  See [release verification](RELEASING.md#verify-a-signed-release).

## [0.4.2]

- Update bundled SQLite for CVE-2026-119375, refresh affected dependencies and enforce the confirmation-key minimum during verification. See the [0.4.2 upgrade and security notes](docs/releases/v0.4.2.md).

## [0.4.1] - 2026-10-29

- Report the package version consistently through MCP and CLI.
- Package release binaries with license terms and checksums; add official MCP SDK compatibility checks.

### Coding evidence and reliability

- Add shared capability-scoped CLI/REST/MCP diagnostics with governed optional content, source/lineage metadata, telemetry and context freshness.
- Add paired executable coding fixtures, a local-only pinned Ollama adapter, and explicit competitor-adapter protocol; distinguish deterministic harness checks from model results.
- Add bounded recovery/scale and disposable-filesystem exhaustion runners; fix concurrent memory insertion by publishing memory, metadata and primary evidence atomically.
- Add offline SQLite retention inventory and content-bound whole-store purge with legal-hold/lock checks and explicit external-copy limits.
- Replace divergent installers with preserved settings, idempotent hook merging, atomic file replacement/rollback and verified pre-upgrade SQLite backup.
- Add isolated `--config` loading/saving, newcomer MCP/restore rehearsal and CI coverage. No live service upgrade or default experiment enablement.

### Included work since 0.4.0

### Added — Structured temporal assertions

- Opt-in structured claims with scoped identities, immutable hash-linked events, expected-version writes, valid/recorded time, explicit supersession and retraction. Current/as-of queries abstain on conflicts and enforce today's evidence restrictions.
- Shared CLI `assertion`, MCP `memory_assertion`, and REST `/assertions` contracts with explicit remote read/write capabilities. Appends include atomic governance receipts; successful delivery uses existing access telemetry.
- Full/incremental snapshots and independent exports preserve assertion history, validate event chains and reject divergent histories. Legacy v5 checkpoints remain compatible; older restores cannot erase newer immutable claims.
- Deterministic temporal, governance, concurrency, recovery and public-surface fixtures; PostgreSQL CI now covers foundations, telemetry and assertions. README documents all memory-density upgrades and their rollout gates.

### Fixed — Recovery and portability

- Snapshot restoration uses registered generated-file hashes before removing context, preserving user-edited and unrelated `IRONMEM.md` files.
- Configured SQLite paths reuse the existing Windows/Unix URL normalizer, keeping CLI database access consistent with direct database opens.

### Added — Delivery telemetry and optional working sets

- Compact recall/expansion counters, bounded retry receipts, transactional metadata-row mutation counts, and local `access-stats` diagnostics. Injection totals reuse existing history.
- Opt-in coding/planning/debug/generic context selection with decaying temperature, exact byte budgets, live policy revision checks, and invalidation of registered generated files after memory changes.
- Reproducible synthetic metadata-interning profiling. Production schema normalization remains deferred until representative net savings justify it. Access counters are operational state and start a new observation window on project restore.

### Added — Semantic Foundation

- **Hybrid retrieval** — keyword (FTS) and semantic (vector) search are fused with Reciprocal Rank Fusion. `search`, `search-global`, and `get_context` now return semantically relevant memories that pure keyword search would miss. Pass `semantic: false` to force keyword-only.
- **Local-first embeddings** — pluggable `embedding.provider`: `auto` (default, prefers local Ollama → in-process ONNX → keyword-only), `ollama`, `onnx` (build with `--features local-onnx`), `openai`, `google`, or `none`. **No data egress** unless you explicitly select an API provider. A missing/unreachable embedder never hard-fails a command — search degrades to keyword-only.
- **Real ANN indexing** — embeddings are stored and queried via [`sqlite-vec`](https://github.com/asg017/sqlite-vec) (cosine) on SQLite and pgvector on Postgres, with an exact brute-force fallback.
- **Relevance-ranked injection** — session-start injection ranks memories by a blend of **relevance** (semantic match to your current git context), **recency** (true half-life decay), and **importance** (an LLM-assigned 1–10 score per memory). Weights and half-life are configurable under `embedding.weights` / `embedding.recency_half_life_days`.
- **`ironmem embed`** — backfill command to embed pre-existing memories (`--project`, `--all`, `--force`); idempotent and batched.

### Changed

- Session compression now emits an `IMPORTANCE` score and embeds each new memory inline (best-effort). The three compression entry points (MCP, REST, CLI) were unified behind a single `compress::run` so behavior can't drift.

### Fixed

- **Offline compression wrote transcripts into IRONMEM.md** — `CompressionMode::Local` set a memory's `summary` to the session transcript truncated at 48 KB. `ironmem inject` writes summaries into IRONMEM.md, and `CLAUDE.md` imports that file, so every offline session added up to 48 KB of raw tool output to the top of every later session in the project. One project's file reached 166 KB, roughly 45k tokens loaded before any work began. The local summary is now a deterministic digest (observation count, tool histogram, extracted facts, capped at 2 KB); the verbatim transcript is unaffected and stays retrievable through CCR and `retrieve_original`, where it always was.
- **IRONMEM.md had no size ceiling** — the generated file now caps each memory's summary at 4 KB and the whole file at 24 KB, noting how many older memories were omitted and that `search_memories` still reaches them. This bounds the file regardless of what a provider returns, and shrinks existing bloated memories on the next write without touching stored data.
- **MCP stdio transport corrupted by log output** — `tracing` wrote to stdout, but in `ironmem mcp` stdout *is* the JSON-RPC stream, so a startup log line (e.g. `Embedder: none`) made clients reject the connection with `Unexpected token … is not valid JSON`. Logs now go to stderr with ANSI disabled.
- **Crash on multibyte tool output** — observation and prompt truncation sliced strings on raw byte offsets; a multibyte character on the cap boundary panicked, and under the release profile's `panic = "abort"` that took down the entire MCP process mid-session. All truncation now backs up to a UTF-8 char boundary via `strutil::safe_truncate`.
- `insert_memory` now reads the new rowid on the same pooled connection as the INSERT, fixing a latent bug where a 5-connection pool could return a wrong/zero id (previously harmless when the id was only logged; now load-bearing for embeddings + metadata).

### Security

- Patched 7 Dependabot advisories: **rmcp** 1.2 → 1.7 (GHSA-89vp-x53w-74fx, high), **rustls-webpki** 0.103.10 → 0.103.13 (GHSA-82j2-j2ch-gfr8 high, plus GHSA-965h-392x-2mh5 / GHSA-xgp8-3hg3-c2mh), and **rand** → 0.8.6 / 0.9.3 / 0.10.1 (GHSA-cq8v-f236-94qc).

### Added — Lossless Reversible Memory (CCR)

- **Content-addressed blob store** — a new `blobs` table inside the existing SQLite/Postgres DB stores tool outputs and the verbatim pre-LLM session transcript whole, deduplicated by the sha256 of the original bytes, and compressed by **byte-exact reversible codecs**. `load_blob` re-hashes on read and fails loudly on any mismatch, so the original is recoverable exactly or not at all.
- **Per-content-type compression** — content type is detected (json / code / log / diff / text / binary) and compressed with a zstd floor plus lazily-trained, content-addressed per-type **dictionaries** (`ccr_dicts` + `blobs.dict_hash`), so dictionaries can retrain without ever breaking an existing blob's round-trip. The dictionary is kept only when it beats the floor (never worse than the floor).
- **Lossless `record_event`** — when a tool output exceeds the inline preview cap it is preserved whole in the blob store; the inline `output` keeps only a UTF-8-safe preview for search. The full session transcript behind each compressed memory is likewise preserved.
- **`retrieve_original`** — new MCP tool + REST `POST /retrieve_original` to pull back the verbatim original behind any compressed memory, by `observation_id`, `memory_id`, or blob `hash`.
- **Refcount GC + stats** — `ironmem gc` reclaims unreferenced blobs; `get_status` now reports CCR storage stats (blob count, original vs. stored bytes, compression %, dedup factor, bytes saved).

### Added — Memory Model: Scoping, Types, Profile & Corrections

- **Scope + kind** — every memory carries a **scope** (`project` or `user`/cross-project) and a **kind** (`session`, `error_solution`, `preference`, `architecture`, `learned_pattern`, `project_config`, `profile`), stored as additive columns on `memory_meta` with constant defaults so existing rows keep working unchanged. Session-start injection ranks **project ∪ user** memories and applies a per-kind multiplier (configurable via `embedding.weights.kind_boosts`) that lifts durable kinds.
- **`remember`** — new MCP tool + REST `POST /remember` + `ironmem remember` CLI to store an explicit, typed memory (`scope`, `kind`, `text`, `tags`) in one call. User-scope facts surface in every project.
- **User profile** — cross-project (`scope=user`) memories are distilled into a single, always-injected `kind=profile` memory: an LLM summary when a provider is reachable, otherwise a deterministic local rollup (never blocks, never egresses). It auto-refreshes as user memories accumulate. Read/regenerate via `get_profile` / `refresh_profile` (MCP), `GET /profile` / `POST /refresh_profile` (REST), or `ironmem profile [--refresh]` (CLI).
- **Compression classifies kind** — session compression now emits a `KIND:` line that is clamped to the known set (default `session`) and recorded on the memory.
- **Correction miner** — compression scans the session for error→fix loops (a failing command, intervening edits, then the same command passing) and records each as a project-scoped `error_solution` memory; surfaced via `list_corrections` (MCP), `GET /corrections` (REST), and `ironmem corrections` (CLI).

### Changed (cont.)

- **Quick Start now recommends the `~/.ironmem/api_key` file over `export ANTHROPIC_API_KEY`.** Tools that read `ANTHROPIC_API_KEY` from the environment — including Claude Code — will bill against it (pay-as-you-go) instead of your subscription whenever it's set, so the key file keeps IronMem's key out of your shell environment.

### Fixed (cont.)

- **Flaky `mcp_stdio_clean` test on slow CI** — the stdout-is-pure-JSON regression test used a fixed sleep before checking for the `initialize` response, which raced on slow Windows runners. It now waits for the response by content (up to a generous deadline), eliminating the flake without weakening the assertion.

## [0.1.0] - 2026-03-20

### Added

- **Session memory capture** — automatically records tool calls and coding activity via Claude Code hooks (`session-start`, `post-tool-use`, `stop`, `session-end`)
- **AI-powered compression** — summarizes raw session logs into concise memory entries using the Claude API
- **IRONMEM.md injection** — generates a markdown file with recent memories that AI coding assistants read as project context
- **SQLite storage with FTS5** — full-text search across all session memories
- **CLI interface** — `ironmem server`, `status`, `list`, `search`, `inject`, `compress`, `wipe`, `config`
- **Multi-provider support** — output is plain markdown compatible with Claude Code, Cursor, Windsurf, GitHub Copilot, and any tool that reads project context files
- **One-line installer** — `curl | bash` install script that builds from source, installs the binary, and registers Claude Code hooks
- **Local-first architecture** — all data stays on your machine, server binds to `127.0.0.1` only
- **Zero-dependency runtime** — single compiled Rust binary, no external runtimes required

### Known Limitations

- Linux and macOS only (Windows support is planned)
- Requires Rust/Cargo for installation (pre-built binaries coming soon)
- Compression uses the Claude API, which requires an `ANTHROPIC_API_KEY`
- Memory rotation/aging is basic — oldest memories are dropped when the inject limit is reached

### Bounded injection follow-up

- Render actionable memory IDs, reserve expansion pointers, and enforce inclusive UTF-8 byte limits for summaries, tags and the entire generated context.
- Replace generated files atomically and report actual written IDs, bytes and omissions consistently across CLI/MCP. Record injection events transactionally after successful output; report telemetry failures separately.

### Memory density and storage foundations

- Escape generated memory data and add reproducible seven-budget LongMemEval/LoCoMo experiments plus local byte/storage measurements. Unscored accuracy remains unavailable.
- Add opt-in versioned FastCDC storage, verified reconstruction, transactional ownership, protected-root GC and resumable conversion.
- Replace project snapshots with complete atomic checkpoints, portable source-inclusive exports, verified row-set deltas, safe pruning and conservative preservation of live restrictions. Keep stable IDs and rebuild native indexes; block destructive incomplete legacy restores.
