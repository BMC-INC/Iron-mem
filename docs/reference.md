# IronMem reference

Detailed capabilities, client setup, configuration, and operating notes. Start with
the [project overview and quick start](../README.md) if you are new to IronMem.
Recorded benchmark results describe their stated configurations, not every build.

## Coding evidence, diagnostics, and reliable upgrades

- **Explain memory behavior:** `ironmem diagnose '<JSON>'`, REST `POST /diagnostics`, and MCP `memory_diagnose` share lexical candidate positions, real policy decisions, source availability, lineage metadata, access/temperature and generated-context freshness. Remote inspection requires `diagnostics:read`; content is opt-in and passes the existing gate. This is a fresh lexical preview, not a fabricated explanation of past or semantic ranking.
- **Executable coding evidence:** paired no-memory, bounded full-history and IronMem arms run isolated Python tasks covering architectural decisions, corrected assumptions, retry regressions and helper reuse. The included local Ollama adapter refuses cloud models and pins model digests. Harness checks are distinguished from scored model runs; no vendor superiority is inferred from four synthetic tasks.
- **Recovery and scale:** a bounded runner checks interrupted writes, page exhaustion, concurrent CLI writers, corrupted checkpoints and repeated full/delta restoration. It supports a separate disposable filesystem for real ENOSPC testing and records release-build latency and database/WAL size at increasing corpus sizes. The concurrency workload found and fixed a partial memory-publication race.
- **Explicit retention:** an offline SQLite inventory identifies active memory, immutable assertions, audit, sources and snapshots. Whole-store purge requires a reviewed content-bound plan, refuses current legal holds and active locks, and reports external copies it cannot erase. Normal `forget` is not advertised as complete physical erasure.
- **Safer installation and upgrades:** settings and unrelated hooks are preserved, identical reinstalls create no duplicates, changed installations retain previous files and a verified SQLite backup, and local extraction needs no API key. `--config PATH` isolates trial settings. A newcomer rehearsal verifies real MCP transport, save/search, export/import and recovery.

The [integrated validation](../docs/benchmarks/reliability/VALIDATION.md) records that run's unit-test result, 200 recovery cycles, release scale measurements, and a local-model canary that **did not establish a coding-accuracy advantage**. Failures are retained alongside successful checks. Current test results live in CI, not in a hard-coded count here.

See [coding and reliability methodology](../docs/benchmarks/reliability/README.md), [diagnostics and retention](../docs/architecture/diagnostics-and-retention.md), and [installation and recovery](../docs/installation-and-recovery.md). These tools do not change the installed runtime or turn experimental features on automatically.

## Memory density, recovery, and temporal history

The storage and context upgrades preserve existing memory IDs, exact originals, and governance controls:

- **Bounded, actionable context:** digests fit 2,000 bytes; serialized summaries fit 4,000 bytes; generated context fits 24,000 bytes including metadata and omission notices. Renderer-owned IDs and available original-retrieval handles survive truncation. Escaped memory data cannot alter document structure. This formatting is not a model prompt-injection guarantee. CLI/MCP reports and injection history count entries actually written after atomic replacement.
- **Memory Density Frontier:** reproducible synthetic storage measurements and seven context budgets (2/4/8/16/24/48/96 decimal KB), plus a full-context baseline. Manifests distinguish logical bytes, unique physical payload, overhead, latency and total delivered exposure. Unscored accuracy stays null; benchmark budgets above 24 KB do not raise the production ceiling.
- **Verified CCR deduplication:** optional content-defined chunks share near-duplicate large sources while preserving the original SHA-256 address. Every reconstructed source is verified. Legacy readers, resumable conversion with dry-run, ownership-aware garbage collection and snapshot dependency retention remain available. Chunked writes stay opt-in because synthetic storage savings carried a latency cost.
- **Complete atomic snapshots:** project checkpoints retain authoritative metadata, governance, evidence, graph/chunk state, sessions, observations and portable exact sources. Verified incremental row differences reuse unchanged state and bound replay chains. Export creates an independent recoverable checkpoint. Restore preserves current revocations, stable handles and immutable assertion history; it rebuilds derived indexes and invalidates registered generated context without removing user edits.
- **Access telemetry and working sets:** successful recall, expansion and injection are measured separately. `ironmem access-stats MEMORY_ID` exposes observation windows, counters and temperature. Optional generic/coding/planning/debug working sets use relevance and authorization before temperature, under the same 24,000-byte ceiling. Cold memories remain searchable. Project restore starts a fresh operational telemetry window.
- **Measured metadata interning:** a reproducible synthetic profiler compares net database size and join cost. No production schema conversion is enabled without representative evidence of material savings.
- **Structured temporal assertions:** opt-in immutable claims distinguish valid time from recorded time, detect concurrent updates, preserve explicit supersession/retraction and abstain on conflicts. Current/as-of/history queries are available through CLI, REST and MCP, with current evidence restrictions enforced. Full/delta snapshots preserve their ordered event history. Existing prose search remains compatible.

Working-set selection, chunked writes and structured assertion APIs are opt-in. Metadata interning remains gated by representative measurements; existing context limits and governed retrieval remain the baseline. No new model-based accuracy or production latency improvement is claimed. See [storage and benchmark methodology](../docs/benchmarks/memory-density/README.md), [telemetry and working sets](../docs/benchmarks/memory-density/ACCESS-WORKING-SETS.md), and [temporal assertion semantics and API](../docs/architecture/temporal-assertions.md).

```bash
ironmem density --out /new/path/density-results
ironmem snapshot create --project /workspace/example --incremental
ironmem snapshot export SNAPSHOT_ID /new/path/checkpoint.json
ironmem snapshot import /path/checkpoint.json --dry-run
ironmem access-stats MEMORY_ID --namespace local
```

To opt in, merge the desired fields into your local settings (do not replace the full file):

```json
{
  "working_set": {"enabled": true, "profile": "coding", "budget_bytes": 24000},
  "assertions": {"enabled": true}
}
```

Chunked writes use `IRONMEM_CCR_CHUNK_THRESHOLD_BYTES`, from 131072 through 536870912 bytes. Disabling chunked writes still allows reading existing chunked sources. New storage formats require a verified pre-upgrade backup for rollback to older binaries. Keep local memory databases, generated `IRONMEM.md`, source archives and private benchmark corpora out of public commits.

## Current v0.4.0 capabilities

> IronMem is now a full durable memory stack: reversible originals, typed memories,
> temporal graph recall, source-backed retrieval, adaptive skim/expand context,
> sleep-cycle compression, governed influence controls, and MCP tools.

- **CCR - losslessly reversible memory** (Headroom pattern) - every truncated tool
  output and the verbatim pre-LLM session transcript is preserved in a
  content-addressed, deduplicated, byte-exact compressed blob store inside the DB.
  **`retrieve_original`** pulls the exact original back by `observation_id`,
  `memory_id`, raw blob `hash`, or the `chunk_id` expansion handle.
- **Memory scoping & typed memories** (Supermemory patterns) - memories carry a
  **scope** (`project` vs. `user`/cross-project) and a **kind** (`session`, `fact`,
  `error_solution`, `preference`, `procedural`, `architecture`, `learned_pattern`,
  `project_config`, `profile`). Session-start injection ranks **project ∪ user**
  memories and boosts durable kinds.
- **Local-first typed extraction** - deterministic on-device extraction is the
  default and requires no cloud credential. It produces a searchable archive,
  typed facts, reusable procedures, chunks, and a lossless CCR transcript.
  Optional cloud enrichment is explicit opt-in and always falls back to the
  complete local path if the provider is unavailable.
- **Recoverable extraction** - receipt-backed, idempotent transcript backfill has
  dry-run, checkpoint/resume, source-hash verification, deny-safe deduplication,
  provenance-preserving child writes, yield/coverage metrics, and zero-yield
  streak alerts. Source archives are never rewritten or deleted.
- **Record-run retrieval stack** - hybrid FTS/vector/graph recall now includes
  routed weighted fusion, source-fact retention, temporal event boosts, multi-hop
  query expansion, deterministic query decomposition, entity alias expansion,
  temporal conflict handling, structured-evidence reranking, rerank re-anchoring,
  and optional cross-encoder reranking.
- **Adaptive working-memory skim** - every compressed or explicit memory gets
  durable `memory_chunks` with density, kind, title, token estimate, and optional
  exact transcript offsets. Agents can skim broadly with **`memory_skim`**, then
  expand exact evidence with **`retrieve_original(chunk_id=...)`**.
- **Governed recall** - memories carry namespace, source type, trust tier,
  writer/source provenance, classification, consent state, residency, retention
  metadata, legal hold, tombstone state, record hash, and an append-only ledger
  hash chain. Reads are namespace-scoped and active-only by default; PHI/PII
  writes fail closed unless consent is granted.
- **Governed influence and purpose-bound egress** - versioned per-memory policy
  can quarantine, block, restrict task types or action risk, require original
  evidence, require human confirmation, and cap derivation depth. One shared gate
  protects REST, MCP, CLI, Workbench, source expansion, and file injection;
  remote strict-mode purpose attestations and confirmations are scoped,
  expiring, and replay-protected, while audit receipts retain hashes instead of
  raw queries or intended actions.
- **Contradiction governance** - competing claims remain preserved in versioned
  project- or user-realm sets. Operators can inspect, prefer, resolve, or mark
  sets obsolete without deleting evidence; high-risk retrieval can fail closed
  on unresolved contradictions.
- **Closed-loop memory quality** - injection events and explicit feedback reinforce
  useful memories and decay repeatedly ignored or corrected memories without
  deleting provenance.
- **Sleep-cycle auto-compression** - `ironmem sweep` and `ironmem scheduler run`
  compact idle or high-volume sessions without manual `session_end`, with DB
  leases, dry-run mode, audit events, and slower dream/reflection passes.
- **GPU-ready cross-encoder reranking** - `rerank.backend = "cross_encoder"` uses
  the local ONNX reranker when available, with a `gpu` feature for CUDA-backed
  benchmark-scale runs and a safe fallback when the model is unavailable.
- **AST-bound Rust anchors** - `ironmem code-relink` uses Tree-sitter to hash Rust
  symbols and relink memories when code moves across files.
  Filesystem relinking is available through the local CLI only: REST
  `/code/relink` returns 403 for all callers with guidance to use the CLI. Scans
  skip symbolic links and stay within the canonical project root, with limits
  of 64 directory levels, 100,000 entries, 10,000 Rust files, 8 MiB per source
  file and 128 MiB total source. Exceeding a limit fails before anchor writes.
- **Reflection, snapshots, and sync** - dry-run-first consolidation proposals,
  CCR-backed project brain snapshots, and an idempotent Lamport-clock sync event
  log support long-lived and multi-agent memory workflows.
- **`remember` tool** - store an explicit, typed memory in one call (`scope`, `kind`,
  `text`, `tags`). User-scope facts follow you into every project and also enter
  the skim layer.
- **User profile** - cross-project memories are distilled into a single
  always-injected profile. Read/regenerate with **`get_profile`** /
  **`refresh_profile`**.
- **Correction miner** - error→fix loops are mined into `error_solution` memories
  and surfaced via **`list_corrections`**, so past fixes resurface when work recurs.
- **MCP tools** - including `memory_skim`, `retrieve_original`, `remember`,
  `get_memory_influence`, `set_memory_influence`, `manage_contradiction`,
  `get_profile`, `list_corrections`, `memory_graph`, and `dream_memory`.
- **Temporal recall + graph recall** - dated facts and `event_time` metadata power timestamp lookup, while `memory_edges` stores structured `source | relation | target` edges with valid-time filters and provenance. Temporal questions route toward date-bearing facts; relationship questions route toward graph edges.
- **Memory Graph Workbench** - the built-in local UI is now a temporal graph
  investigation surface with project/query/date/history filters, an interactive
  canvas, retrieval-trace highlighting, governed memory metadata, structured
  chunks, graph provenance, influence-policy state, contradiction sets,
  authorized influence receipts, read-only policy simulation, and one-click
  expansion to exact original source.
- **Benchmarked on LoCoMo:** 72.4% overall (Gemini 2.5 Pro answerer + Pro judge, 1,540 scored questions, 0 errors) using hybrid retrieval, pool 100, retrieve-limit 25, the v2 answer prompt, synthesis, and deterministic normalized-hint recall supplements. Full harness, result files, and reproduction: **[ironmem-locomo-benchmark](https://github.com/BMC-INC/ironmem-locomo-benchmark)**. See [Benchmarks](#benchmarks).
- **External storage adapters:** a `StorageBackend` trait with a HYBRID mode lets vector and graph layers run on real external backends (Qdrant over HTTP for vectors, Neo4j for the graph) instead of only the embedded SQLite store, while keeping the native path the default.
- **Retrieval + governance instrumentation:** governance-cost timings in `/status`, a temporal-trust trajectory signal, a compression coverage pass, and the path-to-70 retrieval batch (routed fusion, structured evidence, pool/context tuning, multi-hop decomposition, entity aliases, temporal conflict handling, and source-backed evidence chains).
- **Valid-time temporal recall:** `remember` accepts an optional `event_at` (an ISO `YYYY-MM-DD` date or a `YYYY-MM-DD..YYYY-MM-DD` range) for when an event actually occurred, distinct from the storage time (`created_at`). Valid-time dates are surfaced through an `event_times` side map on search, list, context, and skim results, powering time-aware retrieval.
- **Derived (inferred) memories:** reflection can derive new memories from existing ones, governed as `source_type=derived` / `kind=inference` with a `derives` provenance edge and a ledger entry per inference. Derived memories are quarantined from default retrieval until a caller explicitly asks for them, so inferences never silently pollute primary recall.
- **Opt-in auto-dream trigger:** a thin background watcher (`auto_dream.enabled`, default off, with a `gap_minutes` idle threshold) fires a consolidation and synthesis pass on projects that have gone idle. Every auto-triggered pass is recorded in the governance ledger with a `trigger_reason`, so it stays auditable instead of a black box.
- **Current verification:** `cargo test` on CI is the source of truth for the
  suite size. Do not treat a number in this file as the live count. MCP stdio
  cleanliness, strict clippy, and the embedded Workbench JavaScript syntax
  check are part of the same bar.
- **Local-first.** No product-analytics client. See [PRIVACY.md](../PRIVACY.md).

<details>
<summary>v0.3.0</summary>

- **Multi-provider compression** - use OpenAI, Google Gemini, or Anthropic as your LLM. Set `"provider": "openai"` in settings.
- **Neovim plugin** - native Lua plugin with auto session lifecycle, `:IronMemSearch`, `:IronMemStatus`
- **Windows support** - `install.ps1`, platform-aware messages, robust home directory detection
- **Web UI** - browse, search, and delete memories at `http://localhost:37778/ui`
- **Discovery tools** - list known projects, search across all projects, and inspect per-project session history
- **Local-first.** Data stays on the machine unless you opt into a provider.
</details>

<details>
<summary>v0.2.0</summary>

- **Initial 13 MCP tools** - session_start, session_end, record_event,
  compress_session, get_context, get_status, list_memories, search_memories,
  search_global, list_projects, list_sessions, inject_context, wipe_project
- **Dual database** - SQLite (local, FTS5 full-text search) + Postgres (self-hosted, tsvector) via `DATABASE_URL`
- **Every MCP client** - Claude Desktop, Claude Code, Cursor, Windsurf, ChatGPT Desktop, Zed, and more
- **Docker deployment** - `docker-compose up` for remote/team setups with Postgres
- **`ironmem mcp`** - new subcommand for direct MCP stdio transport (Claude Desktop/Code)
- **REST server still works** - existing hooks and curl-based workflows unaffected
</details>

---

IronMem gives AI coding tools persistent memory across sessions.
It silently records what happened during your session, compresses it into concise memory, and injects that context into your next session automatically.

No copy-pasting.
No rebuilding context from scratch.
No "remember when we refactored auth yesterday?"

**Works with every major AI coding tool** - Claude Code, Claude Desktop, Cursor, Windsurf, ChatGPT Desktop, GitHub Copilot, Zed, VS Code, and any MCP-compatible client.

**Optional enrichment with the LLM you already pay for** - Anthropic Claude,
OpenAI GPT-4o, Google Gemini, or Vertex AI Gemini. Local extraction remains the
default, and enabling enrichment takes one configuration change.

**Free and open source.** Runs locally or on your own infrastructure. No product
analytics. No required cloud dependency. No subscription. SQLite or Postgres
storage. Single Rust binary. See [PRIVACY.md](../PRIVACY.md) for optional egress.

<p align="center">
  <img src="../assets/demo.gif" alt="IronMem in action" width="640"/>
</p>

## Why this exists

AI coding tools are great inside a session and terrible across sessions.
They help you ship faster, but every fresh session forgets your architecture decisions, debugging trail, and what changed yesterday.

IronMem fixes the handoff.

## Before vs after

Without IronMem:

> "We already changed the auth middleware, switched to JWT, updated the migration, and fixed the failing tests in billing. Let me explain the whole thing again."

With IronMem:

> Open a new session. Your assistant already has the recent project context.

---

## Quick Start

1. **Install IronMem**:
   ```bash
   curl -fsSL https://raw.githubusercontent.com/BMC-INC/Iron-mem/main/install.sh | bash
   ```
2. **Start coding.** Local extraction works offline with no API key.
3. **Optional: enable cloud enrichment** by adding a provider key:
   ```bash
   echo "your-key-here" > ~/.ironmem/api_key && chmod 600 ~/.ironmem/api_key
   ```
   > **Prefer the key file over `export ANTHROPIC_API_KEY`.** Claude Code and
   > some other tools bill against `ANTHROPIC_API_KEY` whenever it is set in your
   > shell. The key file keeps IronMem's key out of your environment so it cannot
   > change how other tools bill. IronMem still honors the env var if you prefer it.
   Then set `compression.mode` to `"cloud_with_local_fallback"`. Provider or
   network failure still completes the session with local extraction.

---

## Table of Contents

- [Quick Start](#quick-start)
- [The Problem](#the-problem)
- [The Fix](#the-fix)
- [Who Should Use This?](#who-should-use-this)
- [How It Works](#how-it-works)
- [Current Memory Stack](#current-memory-stack)
- [Benchmarks](#benchmarks)
- [Install](#install)
- [CLI](#cli)
- [Multi-Provider Support](#multi-provider-support)
- [MCP Setup](#mcp-setup)
- [MCP Tools](#mcp-tools)
- [Memory Graph Workbench](#memory-graph-workbench)
- [Governed Memory](#governed-memory)
- [Configuration](#configuration)
- [Testing Status](#testing-status)
- [Troubleshooting](#troubleshooting)
- [Architecture](#architecture)
- [Why Rust?](#why-rust)
- [Design Principles](#design-principles)
- [Why not just use CLAUDE.md?](#why-not-just-use-claudemd)
- [Contributing](#contributing)
- [Support](#-support)
- [License](#license)

---

## The Problem

Every time you start a new session with Claude Code, Cursor, Copilot, or any AI
coding assistant, it starts from zero. It does not know what you built yesterday,
what broke, or what you decided.

**You end up re-explaining context every single session.**

## The Fix

IronMem silently records what happens during your coding session, extracts
durable facts and procedures on-device, and injects relevant context into your
next session automatically. Cloud enrichment is optional.

No setup per session. No copy-pasting. No "remember when we..."

<p align="center">
  <img src="../assets/demo.gif" alt="IronMem in action" width="640"/>
</p>

> **Without IronMem:** _"Hey Claude, remember yesterday we refactored the auth middleware and switched to JWT? And the database migration for the users table? And..."_
>
> **With IronMem:** You open a new session. It already knows.

---

## Who Should Use This?

IronMem is designed for:
- **Developers frustrated with re-explaining context** to AI tools every single session.
- **Teams working on large, multi-session projects** where context gets easily lost.
- **Developers frequently switching** between multiple AI tools like Copilot, Claude Code, Windsurf, or Cursor.
- **Solo developers** who want to maintain flow and continuity without manual effort.

---

## How It Works

```mermaid
flowchart LR
    A["🟢 Session Start"] -->|inject memories| B["📄 IRONMEM.md"]
    B --> C["🤖 AI reads context"]
    C --> D["🔧 You code"]
    D -->|every tool call| E["🗄️ SQLite"]
    D --> F["🔴 Session End"]
    F -->|extract locally| G["🧠 Memory"]
    G -->|next session| A

    style A fill:#22c55e,color:#fff,stroke:none
    style F fill:#ef4444,color:#fff,stroke:none
    style G fill:#8b5cf6,color:#fff,stroke:none
    style E fill:#0ea5e9,color:#fff,stroke:none
```

The default deployment runs locally. Your data stays on your machine. The
optional authenticated remote gateway described below provides a network path
to that local store; it does not move the store into Cloudflare.

---

## Current Memory Stack

IronMem now stores memory in several cooperating layers rather than one flat
summary:

- **Session transcript CCR:** verbatim pre-LLM transcripts and large/truncated
  tool outputs in content-addressed compressed blobs.
- **Narrative memories:** concise session summaries in the `memories` FTS table.
- **Typed facts:** separate `kind=fact` memories extracted from compression, so
  dates, names, quantities, and direct answers survive summarization.
- **Procedural memories:** reusable workflow rules as `kind=procedural`.
- **Error solutions:** mined fail→edit→pass loops as `kind=error_solution`.
- **User profile:** global `scope=user`, `kind=profile` memory injected across
  projects.
- **Temporal graph:** `source | relation | target` edges with valid-time fields,
  confidence, and memory provenance.
- **Adaptive skim chunks:** `memory_chunks` rows with `chunk_id`, density, kind,
  title, token estimate, and optional exact transcript byte offsets.
- **Observation logs (opt-in):** the Observer pass emits an append-only,
  timestamped, priority-tagged log beside the narrative - each line its own
  governed `kind=observation` memory with the event's own date and lineage back
  to its session - so specifics survive that summarization would generalize away.
- **Maturity tiers:** memories graduate `draft → stable → core` via the dream
  sweep as they earn injections and positive feedback, feeding the optional
  activation ranking lever.

Retrieval is routed by query shape:

- **Temporal lookup queries** prioritize date-bearing `kind=fact` memories and
  suppress graph-only hits that would otherwise promote relationship memories
  over timestamp answers.
- **Relationship queries** keep graph fusion enabled and rank edges by relation/source/target overlap.
- **General project recall** blends FTS, vectors when available, event-time boosts, graph signals, kind boosts, importance, and recency.
- **Skim/expand workflows** use `memory_skim` or `/skim` first, then `retrieve_original` with a `chunk_id` for exact transcript evidence.

This is intentionally model-agnostic. The durable store is hard-token,
structured, and auditable, so Claude, Codex, Operator OS, desktop clients, and
remote MCP clients can share the same backing memory.

---

## Benchmarks

IronMem is evaluated on [LoCoMo](https://github.com/snap-research/locomo) (Maharana et al., ACL 2024), a long-term conversational memory benchmark. The full harness, result files, and reproduction steps live in a dedicated repo: **[ironmem-locomo-benchmark](https://github.com/BMC-INC/ironmem-locomo-benchmark)**.

Headline (Gemini 2.5 Pro answerer + Pro judge, hybrid retrieval, pool 100, retrieve-limit 25, v2 answer prompt with synthesis and deterministic normalized-hint recall supplements, 1,986 questions of which 1,540 are scored, 0 errors):

| Configuration | Overall | single_hop | multi_hop | temporal | open_domain |
|---|---|---|---|---|---|
| **normhints9 (headline)** | **72.4%** | 77.2% | 58.2% | 77.0% | 57.3% |

The **72.4%** result is recorded in `results/full_gpu_p100_k25_v2agg_normhints9_20260701T233607Z.json` in the benchmark repository. It improves the prior 65.9% Pro-judged headline by 6.5 percentage points. The benchmark repo contains the full per-question result file, configuration, methodology, and reproduction steps.

### LongMemEval

An in-repo harness runs [LongMemEval](https://github.com/xiaowu0162/LongMemEval) (Wu et al., ICLR 2025) against the live write + retrieval pipeline with per-ability breakdowns (information extraction, multi-session reasoning, temporal reasoning, knowledge updates, abstention):

```bash
ironmem bench longmemeval --data longmemeval_s.json               # scored run (needs an LLM API key)
ironmem bench longmemeval --data longmemeval_s.json --full-context # the published baseline column
ironmem bench longmemeval --data longmemeval_s.json --dry-run      # pipeline smoke test, no API key
ironmem bench longmemeval --data longmemeval_s.json \
  --stratified-per-ability 2 --min-accuracy 0.50                    # representative paid gate
```

Every report records the answer model, judge model, embedder, and retrieval depth so runs are comparable - scores are only published next to a same-model full-context baseline. Deterministic retrieval-quality regression checks (42 cases across multi-hop, temporal, open-domain, knowledge-update, abstention, governance-parity, entity, and chunk clusters) run via `ironmem eval` and gate CI on every change.

LongMemEval writes each completed question to an atomic checkpoint inside the
`--out` directory before advancing. Restart the same command with the same
dataset, commit, models, embedder, and options to resume without repeating paid
answer or judge calls. A mismatched configuration is rejected; use a new
`--out` directory for a fresh run.

The harness indexes one lossless memory per timestamped session and presents
retrieved sessions chronologically, matching LongMemEval's official
session-granularity generation contract. This keeps complete dialogue rounds
together and prevents the retrieval budget from being consumed by isolated
turns from the same session. The answer prompt extracts relevant information
before reasoning, and the judge uses LongMemEval's ability-specific rubrics.
Raw judge verdicts are stored with every checkpoint; anything other than
exactly `yes` or `no` is a visible harness error rather than a silent incorrect
score.

For long scored runs, `scripts/run_longmemeval.sh` wraps the harness in a
durable launcher: preflight (dataset SHA-256, clean tree, disk, battery,
ADC), a release `local-onnx` build, a no-credit stratified dry canary
(`canary`), and a 12-question paid stratified gate
(`scored-canary --authorized`). A full run (`full --authorized`) is refused
unless that exact release binary has passed the scored gate. Paid jobs are
one-shot macOS `launchd` services (`KeepAlive=false`) wrapped by `caffeinate`,
with a durable console log, recorded PID/label, atomic `exit.status`, and a
unique checkpointed `--out`.

---

## Install

```bash
curl -fsSL https://raw.githubusercontent.com/BMC-INC/Iron-mem/main/install.sh | bash
```

Or clone and build manually:

```bash
git clone https://github.com/BMC-INC/Iron-mem.git
cd Iron-mem
chmod +x install.sh
./install.sh
```

**Windows:**

```powershell
git clone https://github.com/BMC-INC/Iron-mem.git
cd Iron-mem
powershell -ExecutionPolicy Bypass -File install.ps1
```

The installer copies the binary to `~/.ironmem/bin` and does **not** put that
directory on `PATH`. It prints the exact line to add. On macOS and Linux:

```bash
export PATH="$HOME/.ironmem/bin:$PATH"          # in ~/.zshrc / ~/.bashrc
```

On Windows the installer prints a `PowerShell` command for the user `Path`.
Optional: `./install.sh --add-to-path` symlinks `ironmem` into `~/.local/bin`
when that directory is already on `PATH`. It does not edit shell startup files.

Cursor often does not expand `~` and, when launched from a desktop icon, may
not see your shell `PATH`. Use the absolute path the installer writes to
`~/.ironmem/mcp.json`, or the command `ironmem` only after `PATH` is visible
to Cursor. Details: [Cursor MCP setup](#cursor-mcp-setup).

On macOS and Linux the installer also registers Claude Code hooks. Cursor does
not use them. Pass `--no-hooks` to skip that step. The default is unchanged.

No API key is required for offline extraction. If you opt into cloud enrichment,
write the provider key to `~/.ironmem/api_key` instead of exporting it globally:

```bash
echo "your-key-here" > ~/.ironmem/api_key && chmod 600 ~/.ironmem/api_key
```

> A global
> `ANTHROPIC_API_KEY` can change how other tools bill. IronMem reads
> `~/.ironmem/api_key` automatically.

Restart your terminal, then restart the coding assistant you use. That's it.

**Requirements:** Rust/Cargo (the installer will tell you if it's missing).
Prebuilt release archives are not attached until a maintainer pushes a version
tag. [RELEASING.md](../RELEASING.md) describes that workflow. This repository
does not publish those binaries by itself.

---

## CLI

```bash
ironmem server              # REST on 127.0.0.1; MCP SSE on 127.0.0.1 when transport is sse
ironmem server --mcp-sse-bind 0.0.0.0  # SSE on all interfaces (warns if no auth token)
ironmem mcp                 # Start MCP stdio server (for Claude Desktop/Code and Codex)
ironmem serve               # Start Streamable HTTP server with bearer token auth
ironmem serve --public      # Same + Cloudflare Tunnel for remote MCP clients
ironmem serve --public --no-auth  # Unsafe temporary authless tunnel; troubleshooting only
ironmem status              # Health check + DB stats
ironmem projects            # All projects with stored memories
ironmem list                # Recent memories for current project
ironmem search "auth middleware"  # Hybrid (keyword + semantic) search across memories
ironmem search-global "auth middleware"  # Search across all projects
ironmem sessions            # Session history for current project
ironmem inject              # Manually rebuild IRONMEM.md (relevance-ranked)
ironmem remember "..."      # Store an explicit memory (--scope user, --kind preference, --tags)
ironmem remember "..." --classification pii --consent-state granted --namespace tenant-a
ironmem forget <memory-id> --reason "user requested erasure"
ironmem profile             # Show the user profile (--refresh to regenerate it)
ironmem corrections         # List mined error→fix memories (--all for every project)
ironmem graph "Operator OS" # Query temporal graph edges (--history includes superseded edges, --at filters valid time)
ironmem graph-delete <edge-id> # Mark a bad graph edge user_deleted
ironmem graph-update <edge-id> --source A --relation owns --target B # Human-curate a graph edge
ironmem reconcile --dry-run # Preview duplicate/current-state graph reconciliation
ironmem graph-backfill --limit 50 # Extract graph relations from older memories
ironmem extraction-status   # Local extraction yield, receipts, failures, and remaining recovery candidates
ironmem extraction-backfill --dry-run # Preview idempotent fact/procedure recovery from preserved transcripts
ironmem influence get <memory-id> # Read a memory's effective influence policy
ironmem influence set <memory-id> --expected-version 1 --reason "review" --state quarantined
ironmem influence confirm --request-id <id> --project . --task-type coding --actor human --output receipt.json
ironmem contradiction create --claim-key runtime --members 41,42 --reason "competing evidence"
ironmem contradiction show <set-id> # Inspect every preserved competing claim
ironmem feedback <memory-id> --signal used --weight 1 # Reinforce or decay a memory
ironmem reflect --dry-run # Propose durable-memory consolidation
ironmem code-relink --dry-run # Tree-sitter Rust AST anchoring/relinking
ironmem snapshot create --label before-refactor # Complete project checkpoint
ironmem snapshot create --incremental # Verified delta when smaller
ironmem assertion '{"op":"query","scope":{"namespace":"local","project":"/workspace/example","subject":"toolchain:rust","predicate":"version"}}' # Requires opt-in
ironmem sync publish --node ci --op error_solution --payload '{"memory_id":1}' # Multi-agent event log
ironmem eval                # Run deterministic memory-quality evals into docs/evals
ironmem bench longmemeval --data longmemeval_s.json # LongMemEval harness (--full-context baseline, --dry-run keyless smoke)
ironmem compliance-report   # EU AI Act Art. 12/13 report: ledger chain verification, governance inventory, snapshots
ironmem ledger-migrate      # Export deterministic fork evidence; add --apply to begin a repaired forward-only epoch
ironmem lineage <memory-id> # Memory→action lineage: writer, ledger trail, every injection into an agent context
ironmem compress <id>       # Manually compress a session
ironmem sweep --compress-idle 30m --min-observations 50 --dry-run # Preview auto-compression
ironmem sweep --dream-due --apply # Run due sleep/dream consolidation
ironmem scheduler run       # Long-lived unattended sleep-cycle worker
ironmem scheduler install-launchd # Install/start the macOS sleep-cycle agent
ironmem embed               # Backfill semantic embeddings for existing memories
ironmem gc                  # Reclaim unreferenced CCR blobs (after wipes)
ironmem wipe                # Delete all memories for current project
ironmem config              # Print current settings
```

<p align="center">
  <img src="../assets/demo-list.png" alt="ironmem list" width="600"/>
</p>
<p align="center">
  <img src="../assets/demo-search.png" alt="ironmem search" width="600"/>
</p>

---

## Multi-Provider Support

IronMem works as an **MCP server** (native integration) or via **IRONMEM.md** (plain markdown, universal):

| Platform | MCP Native | IRONMEM.md | Setup |
| -------- | :--------: | :--------: | ----- |
| **Claude Code** | **Yes** | Yes | [Setup →](#claude-code-mcp-setup) |
| **Claude Desktop** | **Yes** | Yes | [Setup →](#claude-desktop-mcp-setup) |
| **Codex** | **Yes** | Yes | [Setup →](#codex-mcp-setup) |
| **claude.ai** | **Yes** | Yes | [Setup →](#claudeai-web) |
| **Cursor** | **Yes** | Yes | [Setup →](#cursor-mcp-setup) |
| **Windsurf** | **Yes** | Yes | [Setup →](#windsurf-mcp-setup) |
| **ChatGPT Desktop** | **Yes** | - | [Setup →](#other-mcp-clients) |
| **Zed** | **Yes** | - | [Setup →](#other-mcp-clients) |
| **VS Code (Copilot/Continue/Cline)** | **Yes** | Yes | [Setup →](#other-mcp-clients) |
| **Any MCP Client** | **Yes** | - | stdio or SSE transport |
| **Any AI Tool** | - | Yes | Read `IRONMEM.md` as project context |

---

## MCP Setup

IronMem supports two MCP transports:

- **stdio** - for local clients that launch the server themselves (Claude Code, Claude Desktop, Codex, Cursor)
- **Streamable HTTP** - for remote/cloud clients that connect over HTTP. The
  native transport supports bearer-token auth for clients that accept static
  tokens. OAuth-only clients can use the fail-closed Cloudflare gateway below.

Once connected over MCP, clients can record sessions, retrieve memories, inspect graph state, scan adaptive skims, and expand exact originals directly.

### Claude Code MCP Setup

Claude Code connects via **stdio** - it launches `ironmem mcp` directly.

**Option A: CLI (recommended)**

```bash
claude mcp add ironmem -- ~/.ironmem/bin/ironmem mcp
```

**Option B: Project `.mcp.json`** (share with your team)

Create `.mcp.json` in your project root:

```json
{
  "mcpServers": {
    "ironmem": {
      "command": "/absolute/path/to/.ironmem/bin/ironmem",
      "args": ["mcp"],
      "env": {
        "ANTHROPIC_API_KEY": "your-key-here"
      }
    }
  }
}
```

> **Note:** Claude Code hooks and MCP can coexist. Hooks use the REST API for
> automatic observation recording; MCP gives you direct tool access. Replace
> the command above with the absolute path from `~/.ironmem/mcp.json`. A `~`
> prefix in JSON is not expanded by every client.

### Cursor MCP setup

Cursor launches `ironmem mcp` over stdio. Two config locations work:

- Cursor Settings, then MCP, then Add Server
- `~/.cursor/mcp.json` (Windows: `%USERPROFILE%\.cursor\mcp.json`)

Prefer the absolute path written by the installer (`~/.ironmem/mcp.json` on
the machine that ran it). Example shape:

```json
{
  "mcpServers": {
    "ironmem": {
      "command": "/Users/YOU/.ironmem/bin/ironmem",
      "args": ["mcp"]
    }
  }
}
```

Replace `/Users/YOU/.ironmem/bin/ironmem` with the `command` value from
`~/.ironmem/mcp.json`. On Windows that value is an absolute path to
`ironmem.exe`, with backslashes escaped in JSON.

If `ironmem` is on the `PATH` that Cursor actually uses, this also works:

```json
{
  "mcpServers": {
    "ironmem": {
      "command": "ironmem",
      "args": ["mcp"]
    }
  }
}
```

Do not set `"command": "~/.ironmem/bin/ironmem"`. Cursor does not expand `~`
in that field. A copy of Cursor started from the Dock or Start menu often
does not inherit the `PATH` you exported in `~/.zshrc` or `~/.bashrc`. The
absolute path avoids both problems.

Claude Code hooks are unrelated to this setup. The installer still adds them
on macOS and Linux unless you pass `--no-hooks`.

A Cursor Marketplace plugin is not required for the config above. Listing
that plugin is a separate step and is not part of installing the binary.

### Windsurf MCP setup

Windsurf uses the same stdio command. Put an absolute path in
`"command"`, or `ironmem` when Windsurf can see it on `PATH`. Do not rely on
`~` inside the JSON file.

### Claude Desktop MCP Setup

Claude Desktop also connects via **stdio**.

Add to your `claude_desktop_config.json`:

**macOS:** `~/Library/Application Support/Claude/claude_desktop_config.json`
**Windows:** `%APPDATA%\Claude\claude_desktop_config.json`

```json
{
  "mcpServers": {
    "ironmem": {
      "command": "/Users/YOU/.ironmem/bin/ironmem",
      "args": ["mcp"],
      "env": {
        "ANTHROPIC_API_KEY": "your-key-here"
      }
    }
  }
}
```

Replace `/Users/YOU` with your actual home directory path. Restart Claude Desktop after saving.

### Codex MCP Setup

Codex connects locally through **stdio**:

```bash
codex mcp add ironmem -- ~/.ironmem/bin/ironmem mcp
codex mcp get ironmem
```

Open a new Codex task after adding the server. MCP tools are loaded when a task
starts, so an already-open task will not hot-load the new tool list.

For automatic tool capture on macOS or Linux, install the Codex hook from this checkout:

```bash
mkdir -p ~/.codex/hooks
install -m 700 hooks/codex/ironmem-hook.py ~/.codex/hooks/ironmem-hook.py
```

In `~/.codex/hooks.json`, register `"$HOME/.codex/hooks/ironmem-hook.py"` as a
command for `SessionStart`, `PostToolUse`, `Stop`, and `PreCompact`. Codex
versions with `SessionEnd` can also use that event to finalize an interrupted
turn. Replace any older IronMem entries for the same events to avoid double
capture. Review and enable the commands in Codex's hooks settings.

Session start injects project context. The first tool call opens an IronMem
recording keyed by the chat and, when supplied by Codex, the turn ID.
`Stop` and `PreCompact` finalize that recording for extraction. The next
tool call opens a fresh recording. Parallel chats in one repository keep
separate observation histories while sharing project-scoped recall.

Run the lifecycle and recall regression against an installed binary:

```bash
python3 scripts/test_codex_hooks.py --binary ~/.ironmem/bin/ironmem
```

### claude.ai (Web)

claude.ai runs in the cloud, so it **cannot** reach `localhost`.

IronMem is a local-first tool. The recommended setup for full MCP access is
**Claude Code**, **Claude Desktop**, or **Codex** using stdio.

Anthropic's current `claude.ai` custom connector UI supports **authless** and
**OAuth-based** remote MCP servers, but not a manual static bearer-token field.
The recommended web setup is a **stable HTTPS endpoint protected by OAuth**.
Keep IronMem and its database local, expose only the loopback MCP origin through
a named tunnel or hardened reverse proxy, and enforce authentication before any
request reaches `/mcp`.

#### Where the memories live

Cloudflare does **not** become the IronMem database in this architecture. With
the default SQLite configuration, the only durable memory store remains:

```text
~/.ironmem/mem.db
```

The authenticated request path is:

```mermaid
flowchart LR
    A["claude.ai"] -->|"HTTPS + OAuth"| B["Cloudflare Access"]
    B --> C["Fail-closed Worker"]
    C --> D["Workers VPC"]
    D --> E["Named tunnel"]
    E --> F["IronMem on 127.0.0.1:37779"]
    F --> G[("Local ~/.ironmem/mem.db")]
```

Cloudflare processes the encrypted MCP connection and the Worker proxies the
request and response, but the IronMem gateway does not write memory payloads to
Workers KV, D1, R2, Durable Objects, or any other Cloudflare database. Cloudflare
may retain authentication, security, and request metadata according to the
account's logging settings. No cloud backup of `mem.db` is created.

The Mac, the local IronMem service, and the named tunnel must be running for a
web client to reach the store. If any of them is offline, remote MCP access is
unavailable; the memories remain on the Mac.

Two supported Cloudflare deployment shapes are:

- **No Cloudflare-managed domain:** deploy the fail-closed Worker in
  [`deploy/cloudflare-gateway`](../deploy/cloudflare-gateway/README.md). Workers
  VPC carries requests from its stable `workers.dev` URL through a named tunnel
  to the loopback-only IronMem origin.
- **Cloudflare-managed domain:** route a hostname through a named tunnel to the
  loopback origin.

Both shapes require a Cloudflare Access application with Managed OAuth:

1. Start the loopback-only MCP HTTP origin with `ironmem serve --no-auth`.
2. Route only `http://127.0.0.1:37779` through Workers VPC or a named tunnel.
   Do not publish the REST port `37778`.
3. Protect the Worker or hostname with a Cloudflare Access allow policy and
   enable Managed OAuth. Restrict the policy to the intended user identity.
4. Install both IronMem and the named tunnel as operating-system services so
   they restart after a reboot.
5. Add the stable HTTPS URL ending in `/mcp` as the claude.ai custom connector
   and complete the OAuth login.
6. Verify that a request without OAuth returns `401` before doing a live
   `get_status`, `remember`, and `search_memories` round trip.

In either topology, `--no-auth` applies only to the loopback origin. Cloudflare
Access is the public authentication boundary. The Worker also fails closed when
Access identity context is absent, strips edge credentials before proxying, and
exposes only `/mcp`. Never expose the origin directly or create a route that
bypasses Access.

IronMem's first-class OAuth 2.1 remote transport is tracked in
[issue #44](https://github.com/BMC-INC/Iron-mem/issues/44). Until it ships,
Access Managed OAuth is the recommended authenticated bridge for claude.ai.

#### Temporary authless troubleshooting only

If you explicitly accept unauthenticated internet exposure for a short-lived
diagnostic session, IronMem can still create an ephemeral Quick Tunnel:

```bash
ironmem serve --public --no-auth
```

That command does three things:
1. Starts the SSE server with **no auth**
2. Launches a **Cloudflare Tunnel** (free, no account needed) to expose it publicly
3. Prints the public URL

```
━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
  IronMem SSE Server
━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
  Local:  http://127.0.0.1:37779/mcp
  Auth:   Disabled (--no-auth)
━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
  Public URL: https://xxx-yyy-zzz.trycloudflare.com
  Remote MCP setup:
    URL:   https://xxx-yyy-zzz.trycloudflare.com/mcp
    Auth:  None
━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
```

In claude.ai:

1. Open `Settings`
2. Open `Integrations`
3. Choose `Add custom connector`
4. Set `Name` to `IronMem`
5. Paste the printed `https://...trycloudflare.com/mcp` URL into `Remote MCP server URL`
6. Leave the OAuth fields blank

The `trycloudflare.com` URL is ephemeral and changes whenever you restart the public tunnel, so update your connector URL each time you relaunch `ironmem serve --public --no-auth`.

**This is no longer local-only.** The tunnel exposes your MCP endpoint over the internet for as long as it is running.

The random URL is not an authentication control. Anyone who obtains it can call
the exposed tools. Do not use this mode with real memories or as a persistent
claude.ai connector.

**Without `--no-auth`:** `ironmem serve` and `ironmem serve --public` use bearer-token auth for clients that support static bearer tokens.

**Requirements:** Install
[cloudflared](https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/downloads/)
for best results. IronMem falls back to `npx cloudflared` if it is not installed.

The HTTP transport accepts loopback Host values by default. IronMem's managed
public tunnel rewrites its upstream Host to `localhost`. For another reverse
proxy, either preserve that rewrite or set `IRONMEM_MCP_ALLOWED_HOSTS` to a
comma-separated list such as `memory.example.com:443,localhost`. Entries with a
port match that port exactly; a hostname without a port permits any port. A
custom list replaces the defaults, so retain `localhost` when using the managed
tunnel. Wildcards and malformed or empty entries stop startup.

Native MCP clients normally omit Origin. Browser clients must have their exact
origin listed in `IRONMEM_MCP_ALLOWED_ORIGINS`, for example
`https://assistant.example.com`. Omitted HTTP/HTTPS ports mean 80/443, not any
port. Credentials, URL paths and wildcards are rejected. The default rejects
requests carrying Origin; it continues to accept native requests without Origin.
These settings affect HTTP transport only; stdio configuration is unchanged.

### Other MCP Clients

Any MCP client that supports **stdio** transport can use IronMem. Use an
absolute path, or `ironmem` when the client process can see it on `PATH`:

```json
{
  "command": "/absolute/path/to/.ironmem/bin/ironmem",
  "args": ["mcp"]
}
```

For clients that support **Streamable HTTP**, start the server and point the client at `http://localhost:37779/mcp`:

```bash
ironmem serve
```

## MCP Tools

IronMem currently exposes **MCP tools**:

| Tool | Purpose |
| ---- | ------- |
| `session_start` | Start a new project session and return a `session_id` |
| `record_event` | Record a tool call observation |
| `session_end` | End a session and trigger compression |
| `compress_session` | Manually compress a session |
| `get_context` | Retrieve project memories; results include expansion chunks with `chunk_id` handles |
| `memory_skim` | Return project or global compressed skim chunks for broad working-memory scan |
| `retrieve_original` | Expand exact original text by `chunk_id`, `observation_id`, `memory_id`, or blob `hash` |
| `get_status` | Return DB stats, CCR stats, graph edge count, and memory chunk count |
| `list_memories` | List recent memories for a project |
| `search_memories` | Hybrid search inside one project |
| `search_global` | Hybrid search across every project |
| `list_projects` | List known projects with stored memories |
| `list_sessions` | List session history for a project |
| `inject_context` | Write `IRONMEM.md` into a project root |
| `remember` | Store an explicit typed/scoped memory |
| `memory_diagnose` | Explain lexical candidates, policy, sources, access and context freshness; content is opt-in |
| `memory_assertion` | Append or query opt-in structured claims with temporal history and conflict checks |
| `get_memory_influence` | Read a memory's effective versioned influence policy |
| `set_memory_influence` | Apply a version-checked policy update with an atomic ledger receipt |
| `manage_contradiction` | Create, inspect, prefer, resolve, or obsolete a preserved competing-claim set |
| `get_profile` | Return the current cross-project user profile |
| `refresh_profile` | Regenerate the user profile |
| `list_corrections` | List mined `error_solution` memories |
| `memory_graph` | Query temporal graph edges for an entity, with optional valid-time filtering |
| `reconcile_memory_graph` | Dry-run or apply duplicate/current-state graph reconciliation |
| `dream_memory` | Preview or apply a governed sleep-cycle consolidation pass |
| `wipe_project` | Delete all memories for one project. `confirm: false` previews the count and deletes nothing. Omitting `confirm` still deletes so existing clients keep working. |

The intended agent loop is:

1. Call `get_context` for focused recall or `memory_skim` for a broader scan.
2. Inspect returned `chunk_id` values.
3. Call `retrieve_original` with the chosen `chunk_id` when exact evidence is needed.

### Neovim Plugin

IronMem includes a native Neovim plugin that communicates via MCP stdio.

**Install with lazy.nvim:**

```lua
{
  "BMC-INC/Iron-mem",
  config = function()
    require("ironmem").setup({
      -- binary = "~/.ironmem/bin/ironmem",  -- default
      -- auto_start = true,   -- session_start on VimEnter
      -- auto_end = true,     -- session_end on VimLeavePre
      -- record_events = true, -- record buffer writes
    })
  end,
}
```

**Commands:**

| Command | Description |
|---------|-------------|
| `:IronMemStart` | Manually start a session |
| `:IronMemEnd` | End session and compress |
| `:IronMemStatus` | Show database stats |
| `:IronMemSearch <query>` | Search memories in a split buffer |

---

## Memory Graph Workbench

When the REST server is running, the built-in workbench is available at:

```
http://localhost:37778/ui
```

The Graph view explores a bounded temporal relationship window across one project
or the full local store. Filter by entity/relation text, valid date, superseded
history, and graph size; then select any node or relationship to inspect the
backing memory, governance metadata, structured chunks, graph edges, influence
policy, competing claims, authorized influence receipts, and exact CCR source.
The inspector can simulate an intended use without mutating policy or recording
a release. Retrieval Trace runs the configured retrieval stack for a project and
highlights the evidence chains it would return to an agent. Memories, Sessions,
and Maintenance remain available as dedicated views.

### REST API

The REST server runs on `http://localhost:37778` by default. Current high-signal endpoints:

| Endpoint | Purpose |
| -------- | ------- |
| `POST /session/start` | Start a session |
| `POST /event` | Record an observation |
| `POST /session/end` | End and compress a session |
| `POST /compress` | Manually compress a session |
| `GET /context?project=&query=&namespace=&limit=&rerank=` | Retrieve project memories plus expansion chunks in one governance namespace |
| `GET /skim?project=&namespace=&limit=` | Return adaptive project skim chunks in one governance namespace |
| `GET /skim?global=true&namespace=&limit=` | Return adaptive global skim chunks in one governance namespace |
| `POST /retrieve_original` | Expand by `chunk_id`, `observation_id`, `memory_id`, or `hash` |
| `POST /remember` | Store an explicit typed/scoped memory |
| `GET /profile` / `POST /refresh_profile` | Read or regenerate the user profile |
| `GET /corrections` | List mined error-solution memories |
| `GET /graph?entity=&project=&history=&at=&limit=` | Query temporal graph edges |
| `GET /api/graph/window?project=&query=&history=&at=&limit=` | Browse a bounded workbench graph window |
| `GET /api/memories/{id}/evidence` | Inspect memory metadata, chunks, and graph provenance |
| `POST /api/memories/{id}/influence/simulate` | Simulate a governed use without releasing content or mutating policy |
| `GET /memory/{id}/influence` / `PUT /memory/{id}/influence` | Read or version-update a memory's influence policy |
| `GET /memory/{id}/influence-events` | Inspect authorized, metadata-safe influence receipts |
| `POST /contradictions` / `GET or PUT /contradictions/{id}` | Create, inspect, and resolve preserved competing-claim sets |
| `GET /memory/{id}/lineage` | Memory→action lineage: writer, governance, ledger trail, every injection with session/rank/query |
| `GET /compliance/report` | EU AI Act Art. 12/13 report: hash-chain verification per namespace, governance inventory, snapshots |
| `POST /feedback` | Reinforce or decay a memory's ranking |
| `POST /diagnostics` | Capability-scoped memory explanation with optional governed content |
| `POST /assertions` | Opt-in structured assertion writes and current/as-of/history queries |
| `GET /snapshots` / `POST /snapshots` | List or create CCR-backed brain snapshots |
| `GET /status` | Health, DB stats, CCR stats, governance op timings, and retrieval tier metrics |

With `agent_keys` configured (see [Governed Memory](#governed-memory)), every
REST request must present a listed bearer token; the resolved agent is confined
to its namespace allowlist and writes are ledger-attributed `agent:<id>`.

### Client SDKs

Thin zero-dependency typed clients over the REST API live in-repo:

- **Python** (`sdk/python`): `pip install ./sdk/python` → `from ironmem import IronMem`
- **TypeScript** (`sdk/typescript`): Node 18+/browsers/Deno/Bun via global `fetch`

Both cover session lifecycle, governed `remember`, ranked `context`, feedback,
`lineage`, and `compliance_report` (typed responses), with bearer/agent-key auth.

---

## Governed Memory

IronMem is still independent of SovereignClaw, but it now has its own governance
envelope for durable recall. The default namespace is `local`, so existing
single-user installs continue to work without new flags. Multi-tenant or
control-plane callers can set `namespace` to isolate reads, search, skim, list,
context injection, and explicit memory writes.

Governance fields accepted by CLI, REST `/remember`, and MCP `remember` include:

| Field | Purpose |
| ----- | ------- |
| `namespace` | Tenant/realm boundary. Defaults to `local`. |
| `source_type` | `user_input`, `tool_output`, `agent_generated`, `derived`, `external`, or `sync_peer`. |
| `trust_tier` | `high`, `medium`, `low`, or `untrusted`. |
| `writer_identity` / `source_ref` | Provenance for who/what wrote the memory. |
| `parent_memory_id` | Lineage for derived facts and compression children. |
| `classification` | `public`, `internal`, `confidential`, `restricted`, `pii`, or `phi`. |
| `consent_state` | `required`, `granted`, `denied`, or `withdrawn`; `pii` and `phi` require `granted`. |
| `residency`, `retention_policy_id`, `expires_at` | Policy metadata; `expires_at` is enforced by active recall filters. |
| `legal_hold` | Prevents governed deletion while true. |

Every governed write stores a canonical record hash and appends to
`memory_ledger`, linking each entry to the previous namespace hash. Deletion uses
`ironmem forget` or the existing project wipe paths, which now call governed
deletion per memory: legal holds block deletion, active recall is tombstoned
first, the ledger records the forget event, vectors are purged, and CCR blobs are
garbage-collected when no references remain.

Example:

```bash
ironmem remember "Customer asked to retain audit exports for 7 years" \
  --namespace tenant-a \
  --classification confidential \
  --consent-state granted \
  --writer ops-agent \
  --residency us \
  --retention-policy-id audit-7y

ironmem search "audit exports" --namespace tenant-a
ironmem forget 42 --actor privacy-admin --reason "retention window expired"
```

### Governed influence

Influence policy controls whether a stored memory may affect a downstream task;
it does not change whether the memory remains locally stored. Policy states are
`eligible`, `quarantined`, `reasoning_only`, `action_restricted`, `blocked`, and
`superseded`, with optional task allow/deny lists, maximum action risk, original
source and human-confirmation requirements, and a derivation-depth cap.

Policy updates use optimistic versions and append an atomic ledger receipt. The
shared egress gate evaluates every content-bearing REST, MCP, CLI, Workbench,
source-expansion, and file-injection path. Local operation remains available;
strict remote use additionally requires trusted, scope-bound purpose evidence.
Raw recall queries and intended actions are represented by hashes in receipts.

Contradiction sets preserve all competing memories and their provenance. They
can be project- or user-scoped, carry cardinality semantics, and be preferred,
resolved, or made obsolete through versioned operations. In strict high-risk
mode, unresolved competing claims can deny influence until reviewed.

### Compliance product

The governance envelope is auditable end-to-end, mapped to the EU AI Act's
record-keeping (Art. 12) and transparency (Art. 13) obligations - see
[`docs/compliance/eu-ai-act-mapping.md`](../docs/compliance/eu-ai-act-mapping.md):

- **`ironmem compliance-report`** (also `GET /compliance/report`) walks every
  namespace's ledger and **re-derives every SHA-256 entry hash** - any edit,
  deletion, or reordering of history is detected and the first broken entry
  named. It also emits a governance inventory (namespace × classification ×
  consent with legal-hold/tombstone/expiry/retention counts) and snapshot
  versions, as Art. 12/13-mapped markdown + JSON. Exits non-zero on a broken
  chain, so it can gate a deploy.
- **`ironmem ledger-migrate --namespace <name> --out <dir>`** exports the full
  immutable ledger plus its fork map as deterministic JSON and prints the
  SHA-256 commitment. It is export-only by default. `--apply` atomically appends
  a `migration_genesis` receipt and records a new verification epoch; it never
  edits or deletes historical entries. SQLite appends use `BEGIN IMMEDIATE`,
  while PostgreSQL uses a namespace-scoped transaction advisory lock, preventing
  concurrent processes from selecting the same predecessor. Evidence files are
  written owner-only on Unix; retain them as audit records because a namespace
  may be migrated only once.
- **`ironmem lineage <id>`** (also `GET /memory/{id}/lineage`) answers "who
  wrote this, from what, and every agent context it influenced": writer
  identity, trust tier, consent, parent derivation chain, full ledger trail,
  and every injection with session, rank, and triggering query.
- **Per-agent access keys** (`agent_keys` in settings): each REST bearer token
  resolves to an agent identity confined to a namespace allowlist; writes are
  ledger-attributed `agent:<id>`, so writer identity cannot be spoofed.

---

## Configuration

`~/.ironmem/settings.json`:

```json
{
  "port": 37778,
  "provider": "anthropic",
  "model": "claude-sonnet-4-6",
  "compression": {
    "mode": "local"
  },
  "inject_limit": 5,
  "max_observation_bytes": 2048,
  "db_path": "/Users/you/.ironmem/mem.db",
  "database_url": null,
  "mcp_transport": "stdio",
  "mcp_sse_port": 37779,
  "auth_token": null,
  "embedding": {
    "provider": "auto",
    "model": null,
    "ollama_url": "http://localhost:11434",
    "weights": {
      "relevance": 0.5,
      "recency": 0.3,
      "importance": 0.2,
      "kind_boosts": {}
    },
    "recency_half_life_days": 30
  },
  "rerank": {
    "enabled": false,
    "model": "",
    "pool": 20,
    "backend": "llm",
    "cross_encoder_model": "bge-reranker-v2-m3",
    "cross_encoder_max_candidates": 64
  },
  "auto_compress": {
    "enabled": false,
    "idle_minutes": 30,
    "min_observations": 50,
    "limit": 20,
    "provider_backoff_minutes": 30,
    "lease_minutes": 30
  },
  "scheduler": {
    "enabled": false,
    "sweep_interval_minutes": 15,
    "dream_interval_hours": 24,
    "launchd_label": "com.execlayer.ironmem.sleep"
  },
  "influence": {
    "enabled": false,
    "mode": "advisory",
    "require_purpose": false,
    "require_trusted_attestation": false,
    "contradiction_high_risk_mode": "annotate"
  }
}
```

Without a gateway or [credential file](#credential-files-and-rotation), the first authenticated `ironmem serve` generates and saves `auth_token`.
The `embedding` block is optional; omit it and IronMem behaves exactly as before.
The `rerank` block is off by default because it adds rerank work per query.
The `auto_compress`/`scheduler` blocks are inert until you run `ironmem sweep`,
`ironmem scheduler run`, or install the launchd agent. See
[Sleep Cycle Auto-Compression](../docs/sleep-cycle-autocompress.md).

Newer optional sections (all default to pre-existing behavior when absent):

- **`ranking`** - Phase 1 retrieval levers: `chunk_fusion_weight` (chunk-level
  recall for open-domain queries, default on), `graph_chain_depth`,
  `stale_demotion_weight`, `activation_weight` / `activation_halflife_days`,
  `abstention_min_overlap`, `tier_early_exit`. Each is env-overridable at
  deploy (`IRONMEM_CHUNK_FUSION_WEIGHT`, `IRONMEM_GRAPH_CHAIN_DEPTH`,
  `IRONMEM_STALE_DEMOTION_WEIGHT`, `IRONMEM_ACTIVATION_WEIGHT`,
  `IRONMEM_ABSTENTION_MIN_OVERLAP`, `IRONMEM_TIER_EARLY_EXIT`); resolved
  weights are logged at startup and tier exit rates published on `/status`.
- **`rerank.escalate_margin`** - T2→T3 escalation: when the cross-encoder's
  top-two score margin is below this, the LLM reranker runs instead
  (0.0 = cross-encoder results are final).
- **`observer`** - `{enabled, model, max_lines}`: the append-only observation
  log emitted beside narrative compression (one extra LLM call per
  compression; set a cheap `model` to control cost).
- **`storage`** - external engines: `vector_backend: "qdrant"` (+
  `qdrant_url/collection/dim`) and/or `graph_backend: "neo4j"` (+
  `neo4j_url/database/user/pass`). Down engines degrade to native with a
  warning; recall never breaks.
- **`agent_keys`** - `[{token, agent_id, namespaces}]` per-agent REST access
  with namespace allowlists and ledger-attributed writes.
- **`influence`** - governed downstream-use controls. It is disabled and
  advisory by default for compatibility. Strict mode requires verified purpose,
  trusted remote attestations, and fail-closed policy evaluation; unresolved
  high-risk contradictions can be annotated or denied according to policy.

### Semantic Search & Embeddings

IronMem can blend **keyword (FTS)** and **semantic (vector)** retrieval using
[Reciprocal Rank Fusion](https://en.wikipedia.org/wiki/Reciprocal_rank_fusion),
and rank session-start injection by **relevance + recency + importance**.
Embeddings are stored locally in SQLite via
[`sqlite-vec`](https://github.com/asg017/sqlite-vec) or pgvector on Postgres.
An API embedder is used only when you set `embedding.provider` to `openai`
or `google`, or when `auto` is allowed to fall back (below). Choose `onnx`,
`ollama` at a loopback URL, or `none` for on-device embeddings. These settings
govern embeddings; profile refresh, LLM reranking, Observer extraction, and
fact synthesis have independent cloud-call triggers described in
[PRIVACY.md](../PRIVACY.md).

**Privacy posture:** the default is **local-first**. `auto` uses Ollama at
`embedding.ollama_url` (localhost by default) if it is reachable, then the built-in ONNX model when this binary was compiled with
`local-onnx`, then keyword search. It does **not** call OpenAI just because
`OPENAI_API_KEY` is set. IronMem logs a warning if a key is present and cloud
fallback is off, and a warning when a cloud embedder is actually selected.
See [PRIVACY.md](../PRIVACY.md).

Opt in to the OpenAI fallback with either of these:

- `"embedding": { "allow_cloud_fallback": true }` in `~/.ironmem/settings.json`
- `IRONMEM_EMBED_ALLOW_CLOUD=1`

Google embeddings are never selected by that fallback. Set
`"embedding.provider": "google"` to use them.

| `embedding.provider` | Behavior | Embedding data egress |
|----------------------|----------|-------------|
| `"auto"` *(default)* | Ollama at the configured URL if reachable, else ONNX if this binary includes it, else keyword search. OpenAI only when cloud fallback is enabled and `OPENAI_API_KEY` is set | **None** with the default localhost URL and fallback off; remote Ollama or OpenAI fallback sends text |
| `"ollama"` | [Ollama](https://ollama.com) embeddings at `embedding.ollama_url` | **None** at the default localhost URL; a custom remote URL sends text to that server |
| `"onnx"` | In-process ONNX model (requires `--features local-onnx` build) | **None** for memory text. The first run may download model weights into `~/.ironmem/fastembed_cache` |
| `"openai"` | OpenAI embeddings API | Sends memory text to OpenAI |
| `"google"` | Google embeddings API | Sends memory text to Google |
| `"none"` | Keyword-only FTS + recency injection (legacy behavior) | **None** |

**Recommended local embedding setup:**

```bash
# Install Ollama, then pull an embedding model:
ollama pull nomic-embed-text
# IronMem's "auto" provider will detect and use it automatically.
```

**Built-in ONNX:** compile with the optional feature so embeddings run fully in-process. The first load may download model weights:

```bash
cargo install --path . --features local-onnx
```

**Blend weights** (`embedding.weights`) control session-start injection ranking:
`relevance` (semantic match to current git context), `recency` (true half-life
decay set by `recency_half_life_days`), and `importance` (an LLM-assigned 1–10
score per memory). They need not sum to 1.

**Reranking** (`rerank.enabled`) is optional and disabled by default. When enabled,
IronMem pulls a wider candidate pool and re-anchors results so strong base
temporal/source-fact answers are not lost. `rerank.backend = "llm"` asks the
configured model to reorder compact snippets. `rerank.backend = "cross_encoder"`
uses the local ONNX cross-encoder when the binary is built with `local-onnx`
(and can use CUDA with the `gpu` feature). Per-request REST callers can override
with `?rerank=true` or `?rerank=false`.

**Source-fact retention and multi-hop expansion** are part of the base retrieval
stack. Exact source facts can be retained through fusion so route weights do not
bury direct evidence, and multi-hop-looking questions get bridge queries instead
of relying on one flat search.

### Sleep Cycle Auto-Compression

`ironmem sweep` compacts idle or high-volume sessions without waiting for a client
to call `session_end`. `ironmem scheduler run` loops that sweep on a conservative
cadence and runs dream/reflection less often. Both paths use DB leases and audit
events, and provider failures leave sessions uncompressed for retry.

Cloud deployments should prefer attached service accounts for Vertex AI. Local
macOS unattended mode can use `GOOGLE_APPLICATION_CREDENTIALS` explicitly, stored
outside the repo. Full setup details:
[Sleep Cycle Auto-Compression](../docs/sleep-cycle-autocompress.md).

**Backfill existing memories** - after enabling embeddings, index memories created before:

```bash
ironmem embed              # embed memories missing a vector (all projects)
ironmem embed --project .  # scope to one project
ironmem embed --force      # rebuild the whole index from scratch
```

### Compression and Provider

Session graduation defaults to `"compression": {"mode": "local"}`. It writes a
deterministic searchable session archive, locally extracted typed facts and
procedures, chunks/embeddings, and a lossless CCR transcript without contacting
a provider.

Set the mode to `"cloud_with_local_fallback"` to enrich sessions with an LLM.
The provider is optional: authentication, quota, or network failure falls back
to local compression and cannot leave an ended session uncompressed.

Four enrichment providers are supported:

| Provider | `provider` value | Default model | API key env var |
|----------|-----------------|---------------|-----------------|
| **Anthropic** | `"anthropic"` | `claude-sonnet-4-6` | `ANTHROPIC_API_KEY` |
| **OpenAI** | `"openai"` | `gpt-4o` | `OPENAI_API_KEY` |
| **Google Gemini** | `"google"` | `gemini-2.0-flash` | `GOOGLE_API_KEY` |
| **Vertex AI Gemini** | `"vertex"` | `gemini-2.5-flash` | ADC / attached service account |

To switch enrichment providers, set `"provider"` and `model` in
`~/.ironmem/settings.json`. Provider credentials are never required in local
mode.

### Environment Variables

| Variable | Default | Description |
|:---------|:--------|:------------|
| `DATABASE_URL` | _(none)_ | Postgres URL. Overrides `db_path` when set. |
| `IRONMEM_MCP_TRANSPORT` | `stdio` | MCP transport: `stdio` or `sse` |
| `IRONMEM_MCP_SSE_BIND` | `127.0.0.1` | Host for `ironmem server` MCP SSE. `--mcp-sse-bind` overrides it. Non-loopback without `auth_token` logs a warning |
| `IRONMEM_MCP_ALLOWED_HOSTS` | Loopback hosts | HTTP Host allowlist; comma-separated exact hosts or host:port entries. A custom list replaces the defaults. |
| `IRONMEM_MCP_ALLOWED_ORIGINS` | No browser origins | Exact HTTP(S) origins allowed on HTTP transport; native requests without Origin are accepted. |
| `IRONMEM_EMBED_ALLOW_CLOUD` | off | `1` / `true` lets `auto` send memory text to OpenAI when no local embedder is available and `OPENAI_API_KEY` is set |
| `ANTHROPIC_API_KEY` | _(none)_ | Optional; used when cloud enrichment selects Anthropic |
| `OPENAI_API_KEY` | _(none)_ | Optional; used when cloud enrichment selects OpenAI |
| `GOOGLE_API_KEY` | _(none)_ | Optional; used when cloud enrichment selects Google |
| `IRONMEM_VERTEX_PROJECT` | _(none)_ | Vertex AI project when provider is `vertex` and settings omit `vertex_project` |
| `IRONMEM_VERTEX_LOCATION` | `global` | Vertex AI region/location override |
| `GOOGLE_APPLICATION_CREDENTIALS` | _(ADC)_ | Optional local service-account key path for Vertex; prefer attached service accounts in cloud |
| `IRONMEM_RERANK_BACKEND` | settings value | Runtime override for `llm` vs `cross_encoder` reranking |

### API Key

IronMem does not need an LLM API key for local extraction. Provider credentials
are used by optional features, including cloud enrichment, explicit
profile refresh, LLM reranking, Observer extraction, fact synthesis, and cloud
embeddings. Local compression and disabled embeddings do not disable those
other features. See [PRIVACY.md](../PRIVACY.md) for each trigger.

**Recommended (Anthropic):** write the key to `~/.ironmem/api_key`:

```bash
echo "your-key" > ~/.ironmem/api_key
chmod 600 ~/.ironmem/api_key
```

Keeping it in this file rather than a global `ANTHROPIC_API_KEY` export avoids
changing how other tools bill. Claude Code, for instance, charges pay-as-you-go
API credit whenever `ANTHROPIC_API_KEY` is set in the environment instead of
using your subscription. IronMem reads the file automatically.

IronMem still honors per-provider environment variables if you prefer them:
`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `GOOGLE_API_KEY`, or Vertex ADC.

---

## Testing Status

The integrated memory-density upgrade pass uses:

```bash
cargo build
cargo test
cargo clippy --all-targets -- -D warnings
cargo run --quiet -- eval --out target/eval-reports
# Supply an isolated IRONMEM_TEST_POSTGRES_URL for these opt-in tests:
cargo test --bin ironmem -- postgres_foundations access_postgres assertions_postgres --ignored --test-threads=1
```

That local pass is recorded in [final validation](../docs/benchmarks/memory-density/FINAL-VALIDATION.md), including the unit-test inventory from 2026-09-07, the MCP stdio integration test, three PostgreSQL integration tests, and 72/72 deterministic evaluation cases. Both LongMemEval and LoCoMo smoke suites exercise seven byte budgets plus a full-context baseline without model calls. The optional dictionary timing benchmark is separate from correctness validation. Default-feature build, all-target Clippy and formatting are checked; this batch does not retest optional ONNX/GPU backends. The live suite size is whatever CI reports for `cargo test`. Do not copy a count back into this file.

Coverage includes exact byte limits, adversarial context data, verified source reconstruction and GC, atomic/full/incremental snapshots, independent recovery, delivery telemetry, generated-file invalidation, working-set budgets, scoped temporal assertions, concurrent writes, evidence restrictions, and all existing retrieval/governance regressions. See [final validation evidence and remaining measurement gates](../docs/benchmarks/memory-density/FINAL-VALIDATION.md). Local results and remote CI are recorded separately; neither changes the installed service.

---

## Troubleshooting

**Server not starting:**

```bash
ironmem status                           # Check if server responds
cat ~/.ironmem/server.log                # Check server logs
~/.ironmem/bin/ironmem server            # Run manually to see errors
```

**Observations not being recorded:**

```bash
ironmem status                           # Check observation count
sqlite3 ~/.ironmem/mem.db "SELECT count(*) FROM observations;"
```

If count stays at 0, your hooks may not be installed. Re-run `./install.sh` or check that `~/.claude/hooks/post-tool-use.sh` exists and is executable.

**Compression or extraction failing:**

```bash
# Inspect local extraction receipts, yield, failures, and zero-yield streak
ironmem extraction-status

# Try manual compression
ironmem compress <session-id>            # Get session ID from server.log

# Only if cloud enrichment is enabled, verify its optional provider key
cat ~/.ironmem/api_key
```

A completed extraction can yield zero facts and procedures. The local extractor keeps routine tool activity in the session archive and promotes explicit markers or qualifying statements from supported message and task inputs. The post-tool hook records tool calls. Ordinary chat replies are outside that input. For example, a captured message containing `The team decided to retain the signed manifest.` can produce a fact.

On macOS, injection into projects under Documents, Desktop or Downloads creates an `IRONMEM.md` symlink to a private file under `~/.ironmem/generated-context/`. A background memory change can revoke the generated bytes there even when macOS restricts access to the project directory. The link resolves again on the next successful injection. Cleanup preserves edited files and keeps failed entries queued for retry.

**Hooks not firing:**
Check that `~/.claude/settings.json` has the hooks registered under the `"hooks"` key. Re-running `./install.sh` will fix this.

---

## Architecture

```text
~/.ironmem/
├── bin/ironmem          # Single compiled binary
├── mem.db               # SQLite DB: FTS memories, metadata, vectors, graph edges, chunks, CCR blobs
├── settings.json        # Configuration
├── api_key              # Optional cloud-enrichment key (chmod 600; kept out of your shell env)
├── claude_sessions/     # Per-Claude-session IronMem mappings (ephemeral)
└── server.log           # Worker logs

~/.claude/hooks/         # Auto-installed Claude Code hooks
├── lib.sh               # Concurrency-safe session state helpers
├── session-start.sh     # Injects memories on session start
├── post-tool-use.sh     # Records every tool call
├── stop.sh              # Graduates one response batch and rotates
├── session-end.sh       # Rotates safely across PreCompact
└── session-close.sh     # Closes the mapping on Claude SessionEnd
```

Written in Rust. MCP-native. SQLite or Postgres. Lossless, reversible
memory. Temporal graph. Adaptive skim/expand chunks. Governed influence. One
binary. No external runtimes.

---

## Why Rust?

Rust was chosen for IronMem to deliver:
- **Maximum Performance:** Minimal overhead and lightning-fast execution, essential for a tool that hooks into every single CLI command.
- **Zero Dependencies:** Compiles down to a single binary. No need to install Python, Node.js, or complex runtime environments.
- **Memory Safety & Reliability:** Guaranteed safety without a garbage collector ensures the background worker remains rock-solid and leak-free.

---

## Design Principles

- **Zero friction** - hooks run silently, never interrupt your workflow
- **Local-first** - runs on your machine by default, your data stays yours
- **MCP-native** - speaks the protocol every major AI client is adopting
- **Provider-agnostic** - MCP for native integration, plain markdown for everything else
- **Self-hostable** - Docker + Postgres for team deployments, still zero cloud dependencies
- **Fail-safe** - if IronMem crashes, your coding session is unaffected

---

## Who this is for

IronMem is for developers who use AI coding tools heavily and want continuity across sessions.

It is especially useful if you:
- switch between Claude Code, Cursor, Copilot, or Windsurf
- work on projects that span many sessions
- are tired of re-explaining architecture, bugs, and recent changes
- want local-first memory instead of a hosted service

## Who this is not for

IronMem is not trying to be:
- a generic memory platform for every kind of agent
- a cloud sync product
- a team knowledge base
- a dashboard-heavy workflow tool

It solves one narrow problem well: session memory for AI coding workflows.

---

## Why not just use CLAUDE.md?

`CLAUDE.md` is great for static project context like "use tabs not spaces" or
"we use Axum for routing." But it is manual, and it does not know what happened
last session.

IronMem is **automatic and session-aware:**

|   | CLAUDE.md | IronMem |
| - | --------- | ------- |
| **Updates** | You write it manually | Auto-generated from session activity |
| **Scope** | Static project rules | Dynamic session history |
| **Rotation** | You manage it | Old memories age out automatically |
| **Search** | Ctrl+F | Full-text search across all sessions |
| **Effort** | Manual updates | Hooks automate supported session flows |

They work together. `CLAUDE.md` holds your project rules. IronMem holds what happened.

---

## Docker Deployment

Run IronMem with Postgres for team/remote setups:

```bash
ANTHROPIC_API_KEY=your-key docker-compose up --build
```

This starts IronMem with Streamable HTTP on `http://localhost:37779/mcp` and Postgres 16, plus the REST server on `http://localhost:37778`.

---

## Contributing

Contributions are welcome. Please read [CONTRIBUTING.md](../CONTRIBUTING.md) before opening a PR.

**TL;DR:** Open an issue first. Bug fixes and provider compatibility improvements are always welcome. We don't accept changes that add runtime dependencies or complexity.

---

## ⭐ Support

If you find IronMem useful, please consider giving it a star! 🌟
This helps others discover the project and motivates further development.
Contributions, issues, and feature requests are also highly welcome.

---

## License

Apache-2.0 © 2026 ExecLayer Inc

**Maintainer:** [James Benton](https://github.com/BMC-INC)

## Result limits

For REST requests and MCP tool calls, omit `limit` to use the operation's
default. An explicit result count must be an integer between 1 and 10,000
inclusive. The same range applies to the REST reranking `pool`. Individual
operations may return fewer rows. For example, the graph window caps results
at 500. REST rejects invalid query parameters with HTTP 400 and invalid JSON
field values with HTTP 422. An omitted optional REST value or JSON null uses
the default. MCP returns an invalid-parameters error for invalid counts,
including explicit null and numeric strings. The separate MCP
`max_summary_bytes` setting still permits zero to disable summary clipping.

## Credential files and rotation

The optional `credentials_file` setting points to a private JSON file. Relative
paths resolve beside the settings file. Use a file owned by the service account
with mode 0600 on Unix, or an equivalent account-only ACL on Windows. Do not
commit that file. It can contain the following fields.

| Field | Purpose |
| --- | --- |
| `auth_token` | Shared MCP bearer token |
| `database_url` | PostgreSQL URL, including credentials when needed |
| `neo4j_pass` | Password for the configured graph account |
| `agent_tokens` | Object keyed by existing REST agent IDs, with one distinct secret per ID |

Keep namespaces, agent identities and capabilities in settings. To move REST
tokens out of settings, set each agent's inline `token` to an empty string and
supply the complete `agent_tokens` map. Remove other corresponding inline
secrets before enabling the file. Conflicting or missing agent mappings,
unknown fields, unreadable files and overbroad Unix file permissions stop
startup. DATABASE_URL still takes precedence. Provision a shared `auth_token`
before running authenticated `serve` in file mode. Without a credential file,
the first authenticated launch generates a token and saves it to the selected
settings file. Read the token directly from private storage. Neither the
server banner nor `ironmem config` prints it.

Rotate values by replacing the private file atomically and restarting affected
processes. Retire previous credentials at their issuer. The purpose attestation
and confirmation keys retain separate key-file settings. Use your process
manager's secret injection for hosted model credentials.

## PostgreSQL transport

For a remote database URL with no explicit SSL mode, IronMem now adds
`sslmode=verify-full`. Deploy a trusted CA and use the certificate hostname
before upgrading. A server that previously depended on implicit plaintext
fallback will fail to connect. Explicit URL modes are honored, including
less secure choices. Use them only in an isolated test environment.
Loopback hosts and local socket connections retain driver defaults.
