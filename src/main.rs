mod access;
mod access_mutations;
mod activity;
mod assertions;
mod auto_dream;
mod bench;
mod ccr;
mod checkpoint;
mod code_anchor;
mod compliance;
mod compress;
mod config;
mod context;
mod contradiction;
mod corrections;
mod db;
mod density;
mod diagnostics;
#[cfg(test)]
mod e2e;
mod egress;
mod embedder;
mod embedding_codec;
mod eval;
mod expansion;
mod governance;
mod hooks;
mod influence;
mod local_extractor;
mod mcp;
mod mcp_access;
mod metrics;
mod observer;
mod profile;
mod provider;
mod purpose;
mod recovery;
mod reflection;
mod reliability;
mod reranker;
mod retrieval;
mod server;
mod snapshot;
mod sqlx;
mod storage;
mod strutil;
mod sweep;
mod sync;
mod vectorstore;
mod working_set;

use anyhow::Result;
use chrono::{Local, TimeZone};
use clap::{Args, Parser, Subcommand};

#[derive(Debug, Clone, Args, Default)]
struct RecallPurposeArgs {
    /// Purpose task type (normalized to lowercase snake case)
    #[arg(long)]
    task_type: Option<String>,
    /// Intended downstream action, if this recall may authorize an action
    #[arg(long)]
    intended_action: Option<String>,
    /// none|low|medium|high|critical
    #[arg(long, default_value = "none")]
    action_risk: String,
    /// Require exact source backing before content is released
    #[arg(long)]
    require_source: bool,
    /// Read an opaque purpose attestation from a protected file
    #[arg(long)]
    purpose_attestation_file: Option<String>,
    /// Read an opaque human-confirmation receipt from a protected file
    #[arg(long)]
    confirmation_receipt_file: Option<String>,
}

impl RecallPurposeArgs {
    fn build(
        &self,
        namespace: &str,
        project: &str,
    ) -> Result<Option<crate::purpose::RecallPurpose>> {
        let Some(task_type) = &self.task_type else {
            return Ok(None);
        };
        Ok(Some(crate::purpose::RecallPurpose {
            request_id: uuid::Uuid::new_v4().to_string(),
            namespace: namespace.to_string(),
            project: project.to_string(),
            task_type: task_type.clone(),
            intended_action: self.intended_action.clone(),
            action_risk: self.action_risk.parse().map_err(anyhow::Error::new)?,
            require_source_backing: self.require_source,
            purpose_attestation: self
                .purpose_attestation_file
                .as_deref()
                .map(std::fs::read_to_string)
                .transpose()?
                .map(|value| value.trim().to_string()),
            confirmation_receipt: self
                .confirmation_receipt_file
                .as_deref()
                .map(std::fs::read_to_string)
                .transpose()?
                .map(|value| value.trim().to_string()),
        }))
    }
}

#[derive(Parser)]
#[command(
    name = "ironmem",
    about = "Persistent session memory for AI coding assistants",
    version = env!("CARGO_PKG_VERSION")
)]
struct Cli {
    /// Use an explicit settings file without touching ~/.ironmem/settings.json
    #[arg(long, global = true)]
    config: Option<std::path::PathBuf>,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum SnapshotCommands {
    /// Create a CCR-backed brain snapshot
    Create {
        /// Optional human label
        #[arg(short, long)]
        label: Option<String>,
        /// Project root path (defaults to current directory)
        #[arg(short, long)]
        project: Option<String>,
        /// Store a verified delta when smaller than a full checkpoint
        #[arg(long)]
        incremental: bool,
    },
    Delete {
        snapshot_id: String,
    },
    Export {
        snapshot_id: String,
        path: String,
    },
    Import {
        path: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// List brain snapshots
    List {
        #[arg(short, long, default_value = "20", value_parser = clap::value_parser!(i64).range(1..=10_000))]
        limit: i64,
    },
    /// Restore a project brain snapshot
    Restore {
        snapshot_id: String,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
enum SyncCommands {
    /// Publish an immutable sync event
    Publish {
        #[arg(long)]
        node: String,
        #[arg(short, long)]
        project: Option<String>,
        #[arg(long)]
        op: String,
        #[arg(long)]
        payload: String,
    },
    /// Export sync events as JSON
    Export {
        #[arg(short, long)]
        project: Option<String>,
        #[arg(long, default_value = "0")]
        after_lamport: i64,
        #[arg(short, long, default_value = "100", value_parser = clap::value_parser!(i64).range(1..=10_000))]
        limit: i64,
    },
}

#[derive(Subcommand)]
enum SchedulerCommands {
    /// Run the long-lived sleep-cycle scheduler loop
    Run,
    /// Install and start the macOS launchd sleep-cycle agent
    InstallLaunchd,
    /// Stop and remove the macOS launchd sleep-cycle agent
    UninstallLaunchd,
}

#[derive(Subcommand)]
enum InfluenceCommands {
    /// Read the effective versioned influence policy for a memory
    Get {
        memory_id: i64,
        #[arg(long, default_value = "local")]
        namespace: String,
    },
    /// Apply a version-checked policy patch and ledger the transition
    Set {
        memory_id: i64,
        #[arg(long)]
        expected_version: u64,
        #[arg(long)]
        reason: String,
        #[arg(long)]
        request_id: Option<String>,
        #[arg(long, default_value = "local")]
        namespace: String,
        #[arg(long, default_value = "ironmem:cli")]
        actor: String,
        #[arg(long)]
        state: Option<String>,
        #[arg(long = "allow-task")]
        allowed_task_types: Vec<String>,
        #[arg(long = "deny-task")]
        denied_task_types: Vec<String>,
        #[arg(long)]
        clear_allowed_tasks: bool,
        #[arg(long)]
        clear_denied_tasks: bool,
        #[arg(long = "max-risk", alias = "maximum-action-risk")]
        maximum_action_risk: Option<String>,
        #[arg(
            long = "require-source",
            alias = "requires-original-source",
            num_args = 0..=1,
            default_missing_value = "true",
            require_equals = true
        )]
        requires_original_source: Option<bool>,
        #[arg(
            long = "require-confirmation",
            alias = "requires-human-confirmation",
            num_args = 0..=1,
            default_missing_value = "true",
            require_equals = true
        )]
        requires_human_confirmation: Option<bool>,
        #[arg(long)]
        maximum_derivation_depth: Option<u32>,
        #[arg(long)]
        clear_maximum_derivation_depth: bool,
    },
    /// Mint a scoped, expiring, single-use local confirmation receipt
    Confirm {
        #[arg(long)]
        request_id: String,
        #[arg(long)]
        project: String,
        #[arg(long, default_value = "local")]
        namespace: String,
        #[arg(long)]
        task_type: String,
        #[arg(long)]
        intended_action: Option<String>,
        #[arg(long, default_value = "none")]
        action_risk: String,
        #[arg(long)]
        require_source: bool,
        #[arg(long)]
        actor: String,
        #[arg(long, default_value = "300")]
        ttl_seconds: i64,
        /// Protected output file; the receipt is never printed or placed in argv
        #[arg(long)]
        output: String,
    },
}

#[derive(Subcommand)]
enum ContradictionCommands {
    /// Create an unresolved contradiction set without deleting either claim
    Create {
        #[arg(long)]
        claim_key: String,
        /// Comma-separated memory ids
        #[arg(long, value_delimiter = ',', num_args = 2..)]
        members: Vec<i64>,
        #[arg(long, default_value = "single")]
        cardinality: String,
        #[arg(long, default_value = "project")]
        realm: String,
        #[arg(long)]
        project: Option<String>,
        #[arg(long, default_value = "local")]
        namespace: String,
        #[arg(long)]
        reason: String,
    },
    /// Show a contradiction set and every competing member
    Show {
        id: String,
        #[arg(long, default_value = "local")]
        namespace: String,
    },
    /// Mark one member preferred while preserving all competing evidence
    Prefer {
        id: String,
        #[arg(long)]
        memory: i64,
        #[arg(long)]
        expected_version: u64,
        #[arg(long)]
        basis: String,
        #[arg(long, default_value = "local")]
        namespace: String,
    },
    /// Resolve a contradiction in favor of one preserved member
    Resolve {
        id: String,
        #[arg(long)]
        memory: i64,
        #[arg(long)]
        expected_version: u64,
        #[arg(long)]
        basis: String,
        #[arg(long, default_value = "local")]
        namespace: String,
    },
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)]
enum Commands {
    /// Archive approved stdin in the current workspace and local namespace
    CaptureNote {
        #[arg(long)]
        event_id: String,
    },
    /// Preview or restore missing SQLite overviews from verified originals
    RepairSkims {
        #[arg(long)]
        apply: bool,
    },
    /// Report capture and indexing health without migrating the database
    Doctor {
        #[arg(long)]
        json: bool,
    },
    /// Count eligible transcripts. Use --apply to create or resume the local index
    IndexSources {
        #[arg(long, conflicts_with = "apply")]
        retire: bool,
        #[arg(long)]
        apply: bool,
    },
    /// Explain retrieval, governance, source availability, access and context freshness
    Diagnose { request: String },

    /// Start the ironmem worker server
    Server {
        /// Interface for the MCP SSE listener when transport is `sse`.
        /// Defaults to 127.0.0.1. Overrides `IRONMEM_MCP_SSE_BIND`.
        #[arg(long, value_name = "HOST")]
        mcp_sse_bind: Option<String>,
    },

    /// Show database stats and worker status
    Status,

    /// Search memories for a project
    Search {
        /// Search query
        query: String,
        /// Project root path (defaults to current directory)
        #[arg(short, long)]
        project: Option<String>,
        /// Max results
        #[arg(short, long, default_value = "10", value_parser = clap::value_parser!(i64).range(1..=10_000))]
        limit: i64,
        /// Governance namespace/realm boundary
        #[arg(long, default_value = "local")]
        namespace: String,
        #[command(flatten)]
        purpose: RecallPurposeArgs,
    },

    /// Search memories across all projects
    SearchGlobal {
        /// Search query
        query: String,
        /// Max results
        #[arg(short, long, default_value = "10", value_parser = clap::value_parser!(i64).range(1..=10_000))]
        limit: i64,
        /// Governance namespace/realm boundary
        #[arg(long, default_value = "local")]
        namespace: String,
        #[command(flatten)]
        purpose: RecallPurposeArgs,
    },

    /// List recent memories for a project
    List {
        /// Project root path (defaults to current directory)
        #[arg(short, long)]
        project: Option<String>,
        /// Max results
        #[arg(short, long, default_value = "5", value_parser = clap::value_parser!(i64).range(1..=10_000))]
        limit: i64,
        /// Governance namespace/realm boundary
        #[arg(long, default_value = "local")]
        namespace: String,
        #[command(flatten)]
        purpose: RecallPurposeArgs,
    },

    /// List projects with stored memories
    Projects {
        /// Max results
        #[arg(short, long, default_value = "50", value_parser = clap::value_parser!(i64).range(1..=10_000))]
        limit: i64,
    },

    /// List session history for a project
    Sessions {
        /// Project root path (defaults to current directory)
        #[arg(short, long)]
        project: Option<String>,
        /// Max results
        #[arg(short, long, default_value = "20", value_parser = clap::value_parser!(i64).range(1..=10_000))]
        limit: i64,
    },

    /// Delete all memories for a project
    Wipe {
        /// Project root path (defaults to current directory)
        #[arg(short, long)]
        project: Option<String>,
        /// Skip confirmation prompt
        #[arg(short, long)]
        force: bool,
    },

    /// Inject context into project files (IRONMEM.md + CLAUDE.md)
    /// Called by session-start hook
    Inject {
        /// Project root path (defaults to current directory)
        #[arg(short, long)]
        project: Option<String>,
        /// Max memories to inject
        #[arg(short, long, default_value = "5", value_parser = clap::value_parser!(i64).range(1..=10_000))]
        limit: i64,
        #[command(flatten)]
        purpose: RecallPurposeArgs,
    },

    /// Store an explicit memory (use --scope user for cross-project facts)
    Remember {
        /// The memory text to store
        text: String,
        /// Project root path (defaults to current directory)
        #[arg(short, long)]
        project: Option<String>,
        /// Scope: project (default) or user (cross-project)
        #[arg(short, long, default_value = "project")]
        scope: String,
        /// Kind: session|error_solution|preference|architecture|learned_pattern|project_config|profile
        #[arg(short, long, default_value = "preference")]
        kind: String,
        /// Optional space-separated tags
        #[arg(short, long)]
        tags: Option<String>,
        /// Governance namespace/realm boundary (default: local)
        #[arg(long, default_value = "local")]
        namespace: String,
        /// Provenance source: user_input|tool_output|agent_generated|derived|external|sync_peer
        #[arg(long, default_value = "user_input")]
        source_type: String,
        /// Trust tier: high|medium|low|untrusted
        #[arg(long, default_value = "high")]
        trust_tier: String,
        /// Writer identity recorded in the tamper-evident ledger
        #[arg(long)]
        writer: Option<String>,
        /// Classification: public|internal|confidential|restricted|phi|pii
        #[arg(long, default_value = "internal")]
        classification: String,
        /// Consent state: required|granted|denied|withdrawn. PHI/PII require granted.
        #[arg(long)]
        consent_state: Option<String>,
        /// Residency tag such as us-east-1 or eu-west-1
        #[arg(long)]
        residency: Option<String>,
        /// Retention policy identifier
        #[arg(long)]
        retention_policy_id: Option<String>,
        /// Expiration timestamp as Unix seconds
        #[arg(long)]
        expires_at: Option<i64>,
        /// Prevent governed forget until legal hold is cleared
        #[arg(long, default_value_t = false)]
        legal_hold: bool,
        /// External source reference, receipt id, URL, or tool event id
        #[arg(long)]
        source_ref: Option<String>,
    },

    /// Governed delete for one memory: ledger entry + CCR release + vector/meta purge
    Forget {
        /// Memory id to forget
        memory_id: i64,
        /// Actor written into the memory ledger
        #[arg(long, default_value = "ironmem:cli")]
        actor: String,
        /// Human-readable reason written into the memory ledger
        #[arg(long)]
        reason: Option<String>,
    },

    /// Read or change a memory's governed influence policy
    Influence {
        #[command(subcommand)]
        action: InfluenceCommands,
    },

    /// Create, inspect, prefer, or resolve competing memory claims
    Contradiction {
        #[command(subcommand)]
        action: ContradictionCommands,
    },

    /// Show the user profile (durable cross-project facts + recent activity)
    Profile {
        /// Regenerate the profile from user memories before showing it
        #[arg(short, long)]
        refresh: bool,
    },

    /// List mined error→fix corrections (kind=error_solution)
    Corrections {
        /// Project root path (defaults to current directory; use --all for every project)
        #[arg(short, long)]
        project: Option<String>,
        /// List corrections across every project
        #[arg(short, long)]
        all: bool,
        /// Max results
        #[arg(short, long, default_value = "10", value_parser = clap::value_parser!(i64).range(1..=10_000))]
        limit: i64,
    },

    /// Query the temporal memory graph for an entity
    Graph {
        /// Entity to query (person, project, organization, concept)
        entity: String,
        /// Project root path (defaults to current directory; use --all for every project)
        #[arg(short, long)]
        project: Option<String>,
        /// Query graph edges across every project
        #[arg(short, long)]
        all: bool,
        /// Include superseded/duplicate historical edges
        #[arg(long)]
        history: bool,
        /// Query graph edges valid at a YYYY-MM-DD date
        #[arg(long)]
        at: Option<String>,
        /// Max graph edges
        #[arg(short, long, default_value = "20", value_parser = clap::value_parser!(i64).range(1..=10_000))]
        limit: i64,
    },

    /// Delete a graph edge by marking it user-deleted
    GraphDelete { edge_id: i64 },

    /// Update a graph edge after human curation
    GraphUpdate {
        edge_id: i64,
        #[arg(long)]
        source: String,
        #[arg(long)]
        relation: String,
        #[arg(long)]
        target: String,
        #[arg(long)]
        valid_from: Option<String>,
        #[arg(long)]
        valid_until: Option<String>,
        #[arg(long, default_value = "1.0")]
        confidence: f64,
    },

    /// Reconcile duplicate/superseded temporal graph edges
    Reconcile {
        /// Project root path (defaults to current directory; use --all for every project)
        #[arg(short, long)]
        project: Option<String>,
        /// Reconcile graph edges across every project
        #[arg(short, long)]
        all: bool,
        /// Report what would change without mutating graph history
        #[arg(long)]
        dry_run: bool,
    },

    /// Backfill temporal graph relations for memories created before RELATIONS extraction
    GraphBackfill {
        /// Project root path (defaults to current directory; use --all for every project)
        #[arg(short, long)]
        project: Option<String>,
        /// Backfill across every project
        #[arg(short, long)]
        all: bool,
        /// Max memories to inspect
        #[arg(short, long, default_value = "50", value_parser = clap::value_parser!(i64).range(1..=10_000))]
        limit: i64,
        /// Report extracted relation counts without writing edges
        #[arg(long)]
        dry_run: bool,
    },

    /// Manually compress a session
    Compress {
        /// Session ID to compress
        session_id: String,
    },

    /// Recover locally extracted facts/procedures from preserved session transcripts
    ExtractionBackfill {
        /// Report candidates and extraction yield without writing anything
        #[arg(long)]
        dry_run: bool,
        /// Resume strictly after this parent memory id
        #[arg(long, default_value_t = 0)]
        after_memory_id: i64,
        /// Only include sessions started at or after this Unix timestamp
        #[arg(long, default_value_t = 0)]
        since_timestamp: i64,
        /// Process at most this many archived or uncompressed sessions
        #[arg(short, long, default_value_t = 5, value_parser = clap::value_parser!(i64).range(1..=10_000))]
        limit: i64,
        /// Require at least this many observations (useful for a long-session canary)
        #[arg(long, default_value_t = 1)]
        min_observations: i64,
        /// Restrict recovery to one project
        #[arg(short, long)]
        project: Option<String>,
    },

    /// Show extraction yield, zero-yield streak, failures, and recovery progress
    ExtractionStatus,

    /// Sweep idle/large sessions into memories or run due dream consolidation
    Sweep {
        /// Idle age before a session is compressible. Supports s/m/h/d suffixes.
        #[arg(long, default_value = "30m")]
        compress_idle: String,
        /// Compress sessions with at least this many observations even if not idle
        #[arg(long, default_value_t = 50)]
        min_observations: i64,
        /// Max sessions/projects to sweep in one run
        #[arg(short, long, default_value_t = 20, value_parser = clap::value_parser!(i64).range(1..=10_000))]
        limit: i64,
        /// Report candidates without mutating the database
        #[arg(long)]
        dry_run: bool,
        /// Run due dream/reflection work instead of compression
        #[arg(long)]
        dream_due: bool,
        /// Apply dream synthesis/consolidation. Without this, dream is proposal-first.
        #[arg(long)]
        apply: bool,
    },

    /// Manage the unattended sleep-cycle scheduler
    Scheduler {
        #[command(subcommand)]
        action: SchedulerCommands,
    },

    /// Garbage-collect unreferenced CCR blobs (reclaim space after wipes)
    Gc,

    /// Backfill semantic embeddings for existing memories
    Embed {
        /// Project root path (defaults to all projects)
        #[arg(short, long)]
        project: Option<String>,
        /// Embed across every project (ignore --project)
        #[arg(short, long)]
        all: bool,
        /// Rebuild the index from scratch, re-embedding every memory
        #[arg(short, long)]
        force: bool,
    },

    /// Run deterministic memory-quality evaluation suites
    Eval {
        /// Directory for markdown eval reports
        #[arg(long, default_value = "docs/evals")]
        out: String,
    },

    /// Inventory or convert legacy CCR objects (backup before --apply)
    CcrConvert {
        #[arg(long, default_value_t = 262_144)]
        threshold_bytes: usize,
        #[arg(long)]
        apply: bool,
    },

    /// Measure local context/storage density on a deterministic isolated corpus
    Density {
        #[arg(long, default_value = "target/density")]
        out: String,
    },

    /// Run long-term memory benchmarks against the live pipeline
    Bench {
        /// Benchmark suite (currently only: longmemeval)
        suite: String,
        /// Path to the benchmark dataset JSON (e.g. longmemeval_s.json)
        #[arg(long)]
        data: String,
        /// Directory for reports (markdown summary + per-question JSONL)
        #[arg(long, default_value = "docs/evals")]
        out: String,
        /// Only score the first N questions (cheap iteration runs)
        #[arg(long)]
        limit: Option<usize>,
        /// Select up to N questions from every ability (representative canary)
        #[arg(long)]
        stratified_per_ability: Option<usize>,
        /// Exit non-zero after reporting if accuracy is below this 0.0–1.0 gate
        #[arg(long)]
        min_accuracy: Option<f64>,
        /// Memories retrieved per question
        #[arg(long, default_value = "10")]
        retrieve_k: usize,
        /// Model that answers questions (defaults to the configured model)
        #[arg(long)]
        answer_model: Option<String>,
        /// Model that judges answers (defaults to the configured model)
        #[arg(long)]
        judge_model: Option<String>,
        /// Skip memory entirely and stuff the haystack into the prompt (the
        /// published full-context baseline column)
        #[arg(long)]
        full_context: bool,
        /// Character budget for --full-context prompts
        #[arg(long, default_value = "400000")]
        context_chars: usize,
        /// Experimental serialized injection budget; production remains 24,000 bytes
        #[arg(long)]
        injection_budget_bytes: Option<usize>,
        /// Ingest and retrieve but skip LLM answer/judge calls (pipeline
        /// smoke test; needs no API key and scores nothing)
        #[arg(long)]
        dry_run: bool,
    },

    /// Generate an auditable compliance report (ledger chain verification,
    /// governance inventory, snapshots) mapped to EU AI Act Art. 12/13
    ComplianceReport {
        /// Directory for the markdown + JSON report
        #[arg(long, default_value = "docs/compliance/reports")]
        out: String,
    },

    /// Export historical ledger evidence and optionally begin a repaired epoch
    LedgerMigrate {
        /// Governance namespace to export and migrate
        #[arg(long, default_value = "local")]
        namespace: String,
        /// Directory for the deterministic evidence bundle
        #[arg(long, default_value = "docs/compliance/ledger-migrations")]
        out: String,
        /// Append the migration genesis and epoch record after exporting evidence
        #[arg(long)]
        apply: bool,
        /// Actor recorded on the migration genesis receipt
        #[arg(long, default_value = "ironmem:ledger-migrate")]
        actor: String,
    },

    /// Append or query opt-in structured assertions using a JSON request
    Assertion {
        /// JSON request (op=write or query); see docs/architecture/temporal-assertions.md
        request: String,
    },

    /// Inspect local delivery counters and temperature without recording a recall
    AccessStats {
        memory_id: i64,
        #[arg(long, default_value = "local")]
        namespace: String,
        #[command(flatten)]
        purpose: RecallPurposeArgs,
    },

    /// Show the full memory→action lineage (ledger + injections) for a memory
    Lineage {
        memory_id: i64,
        #[arg(long, default_value = "local")]
        namespace: String,
        #[command(flatten)]
        purpose: RecallPurposeArgs,
    },

    /// Record usage feedback for a memory
    Feedback {
        memory_id: i64,
        #[arg(short, long)]
        project: Option<String>,
        #[arg(long)]
        signal: String,
        #[arg(long, default_value = "1.0")]
        weight: f64,
        #[arg(long)]
        detail: Option<String>,
    },

    /// Run a reflection/consolidation pass
    Reflect {
        #[arg(short, long)]
        project: Option<String>,
        #[arg(short, long)]
        all: bool,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        apply: bool,
        #[arg(short, long, default_value = "200", value_parser = clap::value_parser!(i64).range(1..=10_000))]
        limit: i64,
        #[arg(long)]
        list: bool,
    },

    /// Run a dream/sleep consolidation pass (safe proposal store by default)
    Dream {
        #[arg(short, long)]
        project: Option<String>,
        #[arg(short, long)]
        all: bool,
        /// Show proposed consolidations without writing proposals
        #[arg(long)]
        dry_run: bool,
        /// Promote accepted proposals into consolidated memories
        #[arg(long)]
        apply: bool,
        #[arg(short, long, default_value = "200", value_parser = clap::value_parser!(i64).range(1..=10_000))]
        limit: i64,
        /// List existing dream/reflection proposals
        #[arg(long)]
        list: bool,
    },

    /// Anchor/relink memories to Rust AST symbols
    CodeRelink {
        #[arg(short, long)]
        project: Option<String>,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        anchor_only: bool,
        #[arg(long)]
        relink_only: bool,
    },

    /// Brain-state snapshots
    Snapshot {
        #[command(subcommand)]
        action: SnapshotCommands,
    },

    /// Multi-agent sync event log
    Sync {
        #[command(subcommand)]
        action: SyncCommands,
    },

    /// Start the MCP server (stdio transport, for Claude Desktop/Code)
    Mcp,

    /// Start the Streamable HTTP server for remote MCP clients
    Serve {
        /// Expose via Cloudflare Tunnel for remote access
        #[arg(long)]
        public: bool,
        /// Disable origin bearer auth. Use only on loopback behind an authenticated
        /// gateway or for a short-lived troubleshooting session.
        #[arg(long)]
        no_auth: bool,
    },

    /// Print current configuration
    Config,
}

#[cfg(windows)]
fn main() -> Result<()> {
    // Windows' default main-thread stack is small enough for the debug MCP
    // startup path to overflow before stdio can answer `initialize`.
    std::thread::Builder::new()
        .name("ironmem-main".to_string())
        .stack_size(8 * 1024 * 1024)
        .spawn(async_main)?
        .join()
        .map_err(|panic| {
            if let Some(message) = panic.downcast_ref::<&str>() {
                anyhow::anyhow!("ironmem main thread panicked: {message}")
            } else if let Some(message) = panic.downcast_ref::<String>() {
                anyhow::anyhow!("ironmem main thread panicked: {message}")
            } else {
                anyhow::anyhow!("ironmem main thread panicked")
            }
        })?
}

#[cfg(not(windows))]
fn main() -> Result<()> {
    async_main()
}

#[tokio::main]
async fn async_main() -> Result<()> {
    // Logs MUST go to stderr, never stdout: in `ironmem mcp` (stdio transport)
    // stdout carries the JSON-RPC stream, so a single log line there corrupts it
    // — the MCP client sees the `2026-…` timestamp and rejects the message
    // ("Unexpected token … is not valid JSON"). ANSI off so captured logs
    // (server.log via launchd) stay free of escape codes too.
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive("ironmem=info".parse().unwrap()),
        )
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();

    let cli = Cli::parse();
    if matches!(
        cli.command,
        Commands::RepairSkims { .. }
            | Commands::IndexSources { .. }
            | Commands::Doctor { .. }
            | Commands::CaptureNote { .. }
    ) {
        let config = cli
            .config
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Provide --config with an explicit local db_path"))?;
        let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(config)?)?;
        let path = std::path::Path::new(raw["db_path"].as_str().unwrap_or(""));
        anyhow::ensure!(
            path.is_absolute()
                && path.is_file()
                && path.canonicalize()? == path
                && !path.to_string_lossy().contains(['?', '#'])
                && raw["database_url"].is_null()
                && std::env::var_os("DATABASE_URL").is_none(),
            "Expected existing, unaliased local db_path"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            anyhow::ensure!(
                path.metadata()?.nlink() == 1,
                "Refusing hard-linked database"
            );
        }
    }
    let cfg = match cli.config {
        Some(path) => config::load_from(&path)?,
        None => config::load()?,
    };
    // Install the storage backend selection once for the process (default:
    // native engine, unchanged behavior). Every retrieval path — CLI, REST,
    // MCP — sees the same selection.
    storage::set_storage_selection(storage::StorageSelection::from_config(&cfg));

    if matches!(cli.command, Commands::Bench { .. })
        || (matches!(
            cli.command,
            Commands::Search { .. } | Commands::SearchGlobal { .. }
        ) && std::env::var("IRONMEM_INCLUDE_BENCHMARKS").as_deref() == Ok("1"))
    {
        reliability::research_mode();
    }
    match cli.command {
        Commands::CaptureNote { event_id } => {
            use std::io::Read;
            let mut note = String::new();
            std::io::stdin().take(65537).read_to_string(&mut note)?;
            anyhow::ensure!(
                cfg.database_url.is_none()
                    && std::env::var_os("DATABASE_URL").is_none()
                    && std::path::Path::new(&cfg.db_path).is_file(),
                "Expected existing local db_path"
            );
            let db = db::Database::new(&cfg.db_path).await?;
            println!(
                "{}",
                reliability::capture(&db, &std::env::current_dir()?, &event_id, &note).await?
            );
        }
        Commands::RepairSkims { apply } => {
            let database = db::Database::new(&cfg.db_path).await?;
            reliability::repair_skims(&database, apply).await?;
        }
        Commands::Doctor { json } => {
            let url = cfg.db_path.clone();
            anyhow::ensure!(
                cfg.database_url.is_none() && std::env::var_os("DATABASE_URL").is_none(),
                "Use explicit local db_path only"
            );
            anyhow::ensure!(
                !url.contains("://") && std::path::Path::new(&url).is_file(),
                "Doctor requires an existing local db_path"
            );
            let db = db::Database::new(
                &db::sqlite_file_url(std::path::Path::new(&url)).replace("?mode=rwc", "?mode=ro"),
            )
            .await?;
            reliability::doctor(&db, json).await?;
        }
        Commands::IndexSources { apply, retire } => {
            let url = cfg.db_path.clone();
            anyhow::ensure!(
                cfg.database_url.is_none() && std::env::var_os("DATABASE_URL").is_none(),
                "Use explicit local db_path only"
            );
            anyhow::ensure!(
                !url.contains("://") && std::path::Path::new(&url).is_file(),
                "Index requires an existing local db_path"
            );
            let db = db::Database::new(&url).await?;
            if retire {
                reliability::retire(&db).await?;
            } else {
                reliability::backfill(&db, apply).await?;
            }
        }
        Commands::Diagnose { request } => {
            let database = db::Database::new(&cfg.effective_database_url()).await?;
            database.migrate().await?;
            let report = diagnostics::handle(
                &database,
                &cfg,
                &influence::PolicyPrincipal::local_operator("ironmem:cli"),
                serde_json::from_str(&request)?,
            )
            .await?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }

        Commands::Server { mcp_sse_bind } => run_server(cfg, mcp_sse_bind).await?,
        Commands::Mcp => run_mcp(cfg).await?,
        Commands::Serve { public, no_auth } => run_serve(cfg, public, no_auth).await?,
        Commands::Status => run_status(&cfg).await?,
        Commands::Search {
            query,
            project,
            limit,
            namespace,
            purpose,
        } => {
            run_search(
                &cfg,
                &query,
                project.as_deref(),
                limit,
                &namespace,
                &purpose,
            )
            .await?
        }
        Commands::SearchGlobal {
            query,
            limit,
            namespace,
            purpose,
        } => run_search_global(&cfg, &query, limit, &namespace, &purpose).await?,
        Commands::List {
            project,
            limit,
            namespace,
            purpose,
        } => run_list(&cfg, project.as_deref(), limit, &namespace, &purpose).await?,
        Commands::Projects { limit } => run_projects(&cfg, limit).await?,
        Commands::Sessions { project, limit } => {
            run_sessions(&cfg, project.as_deref(), limit).await?
        }
        Commands::Wipe { project, force } => run_wipe(&cfg, project.as_deref(), force).await?,
        Commands::Inject {
            project,
            limit,
            purpose,
        } => run_inject(&cfg, project.as_deref(), limit, &purpose).await?,
        Commands::Remember {
            text,
            project,
            scope,
            kind,
            tags,
            namespace,
            source_type,
            trust_tier,
            writer,
            classification,
            consent_state,
            residency,
            retention_policy_id,
            expires_at,
            legal_hold,
            source_ref,
        } => {
            let governance = build_cli_governance(
                &namespace,
                &source_type,
                &trust_tier,
                writer,
                &classification,
                consent_state.as_deref(),
                residency,
                retention_policy_id,
                expires_at,
                legal_hold,
                source_ref,
            )?;
            run_remember(
                &cfg,
                &text,
                project.as_deref(),
                &scope,
                &kind,
                tags.as_deref(),
                governance,
            )
            .await?
        }
        Commands::Forget {
            memory_id,
            actor,
            reason,
        } => run_forget(&cfg, memory_id, &actor, reason.as_deref()).await?,
        Commands::Influence { action } => run_influence(&cfg, action).await?,
        Commands::Contradiction { action } => run_contradiction(&cfg, action).await?,
        Commands::Profile { refresh } => run_profile(&cfg, refresh).await?,
        Commands::Corrections {
            project,
            all,
            limit,
        } => run_corrections(&cfg, project.as_deref(), all, limit).await?,
        Commands::Graph {
            entity,
            project,
            all,
            history,
            at,
            limit,
        } => {
            run_graph(
                &cfg,
                &entity,
                project.as_deref(),
                all,
                history,
                at.as_deref(),
                limit,
            )
            .await?
        }
        Commands::GraphDelete { edge_id } => run_graph_delete(&cfg, edge_id).await?,
        Commands::GraphUpdate {
            edge_id,
            source,
            relation,
            target,
            valid_from,
            valid_until,
            confidence,
        } => {
            run_graph_update(
                &cfg,
                edge_id,
                &source,
                &relation,
                &target,
                valid_from.as_deref(),
                valid_until.as_deref(),
                confidence,
            )
            .await?
        }
        Commands::Reconcile {
            project,
            all,
            dry_run,
        } => run_reconcile(&cfg, project.as_deref(), all, dry_run).await?,
        Commands::GraphBackfill {
            project,
            all,
            limit,
            dry_run,
        } => run_graph_backfill(&cfg, project.as_deref(), all, limit, dry_run).await?,
        Commands::Compress { session_id } => run_compress_cmd(&cfg, &session_id).await?,
        Commands::ExtractionBackfill {
            dry_run,
            after_memory_id,
            since_timestamp,
            limit,
            min_observations,
            project,
        } => {
            let database = db::Database::new(&cfg.effective_database_url()).await?;
            database.migrate().await?;
            let (embedder, store): (
                Option<std::sync::Arc<dyn embedder::Embedder>>,
                std::sync::Arc<dyn vectorstore::VectorStore>,
            ) = if dry_run || !matches!(cfg.embedding.provider.as_str(), "ollama" | "onnx") {
                (None, std::sync::Arc::new(vectorstore::BruteForceStore))
            } else {
                vectorstore::build_semantic(&database, &cfg).await
            };
            let report = recovery::backfill(
                &database,
                embedder.as_deref(),
                store.as_ref(),
                &cfg,
                &recovery::BackfillOptions {
                    dry_run,
                    after_memory_id: after_memory_id.max(0),
                    since_timestamp: since_timestamp.max(0),
                    limit: limit.max(1),
                    min_observations: min_observations.max(1),
                    project,
                },
            )
            .await?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Commands::ExtractionStatus => {
            let database = db::Database::new(&cfg.effective_database_url()).await?;
            database.migrate().await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&recovery::status(&database).await?)?
            );
        }
        Commands::Sweep {
            compress_idle,
            min_observations,
            limit,
            dry_run,
            dream_due,
            apply,
        } => {
            run_sweep_cmd(
                &cfg,
                &compress_idle,
                min_observations,
                limit,
                dry_run,
                dream_due,
                apply,
            )
            .await?
        }
        Commands::Scheduler { action } => run_scheduler_cmd(cfg, action).await?,
        Commands::Gc => run_gc(&cfg).await?,
        Commands::Embed {
            project,
            all,
            force,
        } => run_embed(&cfg, project.as_deref(), all, force).await?,
        Commands::Eval { out } => run_eval(&cfg, &out).await?,
        Commands::CcrConvert {
            threshold_bytes,
            apply,
        } => {
            let database = db::Database::new(&cfg.effective_database_url()).await?;
            database.migrate().await?;
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &ccr::chunked::convert(&database, threshold_bytes, apply).await?
                )?
            );
        }
        Commands::Density { out } => density::run(std::path::Path::new(&out)).await?,
        Commands::Bench {
            suite,
            data,
            out,
            limit,
            stratified_per_ability,
            min_accuracy,
            retrieve_k,
            answer_model,
            judge_model,
            full_context,
            context_chars,
            injection_budget_bytes,
            dry_run,
        } => {
            run_bench(
                &cfg,
                &suite,
                bench::BenchOptions {
                    suite: suite.clone(),
                    data: std::path::PathBuf::from(data),
                    out_dir: std::path::PathBuf::from(out),
                    limit,
                    stratified_per_ability,
                    min_accuracy,
                    retrieve_k,
                    answer_model,
                    judge_model,
                    full_context,
                    context_chars,
                    injection_budget_bytes,
                    dry_run,
                },
            )
            .await?
        }
        Commands::ComplianceReport { out } => run_compliance_report(&cfg, &out).await?,
        Commands::LedgerMigrate {
            namespace,
            out,
            apply,
            actor,
        } => run_ledger_migrate(&cfg, &namespace, &out, apply, &actor).await?,
        Commands::Assertion { request } => {
            let response = run_assertion(&cfg, &request).await?;
            println!("{}", serde_json::to_string_pretty(&response)?);
        }
        Commands::AccessStats {
            memory_id,
            namespace,
            purpose,
        } => {
            let database = db::Database::new(&cfg.effective_database_url()).await?;
            database.migrate().await?;
            let memory = db::get_memory_by_id_in_namespace(&database, memory_id, &namespace)
                .await?
                .ok_or_else(|| anyhow::anyhow!("memory not found"))?;
            let project = memory.project.clone();
            let purpose = purpose.build(&namespace, &project)?;
            let gate = egress::gate_memories(
                &database,
                vec![memory],
                &namespace,
                &project,
                purpose.as_ref(),
                egress::PurposeChannel::LocalOperator("ironmem:cli".into()),
                egress::ConsumerCapabilities {
                    reasoning_only_channel: true,
                    ..Default::default()
                },
                &cfg.influence,
            )
            .await?;
            anyhow::ensure!(
                !access::gate_ids(&gate).is_empty(),
                "memory influence denied"
            );
            let stats = access::stats(&database, &[memory_id])
                .await?
                .remove(&memory_id)
                .ok_or_else(|| anyhow::anyhow!("memory metadata missing"))?;
            let temperature = working_set::temperature(&stats, chrono::Utc::now().timestamp());
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &serde_json::json!({"stats":stats,"temperature":temperature,"history_complete":false})
                )?
            );
        }
        Commands::Lineage {
            memory_id,
            namespace,
            purpose,
        } => run_lineage(&cfg, memory_id, &namespace, &purpose).await?,
        Commands::Feedback {
            memory_id,
            project,
            signal,
            weight,
            detail,
        } => {
            run_feedback(
                &cfg,
                memory_id,
                project.as_deref(),
                &signal,
                weight,
                detail.as_deref(),
            )
            .await?
        }
        Commands::Reflect {
            project,
            all,
            dry_run,
            apply,
            limit,
            list,
        } => run_reflect(&cfg, project.as_deref(), all, dry_run, apply, limit, list).await?,
        Commands::Dream {
            project,
            all,
            dry_run,
            apply,
            limit,
            list,
        } => run_reflect(&cfg, project.as_deref(), all, dry_run, apply, limit, list).await?,
        Commands::CodeRelink {
            project,
            dry_run,
            anchor_only,
            relink_only,
        } => run_code_relink(&cfg, project.as_deref(), dry_run, anchor_only, relink_only).await?,
        Commands::Snapshot { action } => run_snapshot(&cfg, action).await?,
        Commands::Sync { action } => run_sync(&cfg, action).await?,
        Commands::Config => {
            println!("{}", cfg.display_settings()?);
        }
    }

    Ok(())
}

async fn run_server(mut cfg: config::Config, mcp_sse_bind: Option<String>) -> Result<()> {
    // (Wave 4) Env overrides let the cross-encoder rerank backend be selected
    // without editing settings.json (e.g. for an A/B against the LLM reranker).
    if let Ok(b) = std::env::var("IRONMEM_RERANK_BACKEND") {
        cfg.rerank.backend = b;
    }
    if let Ok(m) = std::env::var("IRONMEM_RERANK_CROSS_ENCODER_MODEL") {
        cfg.rerank.cross_encoder_model = m;
    }
    let db_url = cfg.effective_database_url();
    let database = db::Database::new(&db_url).await?;
    database.migrate().await?;
    let db = std::sync::Arc::new(database);

    // Start REST server
    let rest_db = db.clone();
    let rest_cfg = cfg.clone();
    let addr = format!("127.0.0.1:{}", cfg.port);
    tracing::info!("ironmem REST server listening on http://{}", addr);

    let (embedder, store) = vectorstore::build_semantic(&rest_db, &rest_cfg).await;
    // (Wave 4) Load the cross-encoder reranker once at startup if selected. The
    // load is blocking (model download + ONNX init); on failure the rerank path
    // falls back to the LLM reranker.
    if rest_cfg.rerank.enabled
        && rest_cfg
            .rerank
            .backend
            .eq_ignore_ascii_case("cross_encoder")
    {
        let model = rest_cfg.rerank.cross_encoder_model.clone();
        let _ = tokio::task::spawn_blocking(move || crate::reranker::init(&model)).await;
    }
    // (#3) Clone handles for the auto-dream watcher before embedder/store move
    // into AppState (cheap Arc clones; only when the feature is enabled).
    let auto_dream_handles = if cfg.auto_dream.enabled {
        Some((
            (*rest_db).clone(),
            cfg.clone(),
            embedder.clone(),
            store.clone(),
        ))
    } else {
        None
    };
    let state = server::AppState {
        db: (*rest_db).clone(),
        config: rest_cfg,
        embedder,
        store,
    };
    let app = server::router(state);
    let listener = tokio::net::TcpListener::bind(&addr).await?;

    let mcp_transport = cfg.effective_mcp_transport();
    if mcp_transport == "sse" {
        let env_bind = std::env::var("IRONMEM_MCP_SSE_BIND").ok();
        let sse_addr = resolve_server_sse_bind(
            cfg.mcp_sse_port,
            mcp_sse_bind.as_deref(),
            env_bind.as_deref(),
        )?;
        warn_exposed_sse_without_token(sse_addr, cfg.auth_token.as_deref());
        let sse_db = db.clone();
        let sse_cfg = cfg.clone();
        tokio::spawn(async move {
            if let Err(e) = mcp::run_streamable_http(sse_db, sse_cfg, sse_addr).await {
                tracing::error!("MCP Streamable HTTP server error: {}", e);
            }
        });
    }

    // (#3) Heuristic auto-dream watcher (opt-in via auto_dream.enabled).
    if let Some((dream_db, dream_cfg, dream_embedder, dream_store)) = auto_dream_handles {
        tokio::spawn(async move {
            auto_dream::watch(dream_db, dream_cfg, dream_embedder, dream_store).await;
        });
    }

    axum::serve(listener, app).await?;
    Ok(())
}

async fn run_eval(cfg: &config::Config, out: &str) -> Result<()> {
    let report = eval::run(cfg, std::path::Path::new(out)).await?;
    if let Some(path) = &report.output_path {
        println!(
            "IronMem eval: {}/{} passed; report={}",
            report.passed(),
            report.cases.len(),
            path.display()
        );
    } else {
        println!(
            "IronMem eval: {}/{} passed",
            report.passed(),
            report.cases.len()
        );
    }
    eval::ensure_passed(&report)?;
    Ok(())
}

async fn run_bench(cfg: &config::Config, suite: &str, opts: bench::BenchOptions) -> Result<()> {
    if suite != "longmemeval" && suite != "locomo" {
        anyhow::bail!("unknown bench suite '{suite}' (supported: longmemeval, locomo)");
    }
    let report = bench::run(cfg, &opts).await?;
    if opts.dry_run {
        println!(
            "IronMem {suite}: {} unscored pipeline questions; no accuracy measurements",
            report.total
        );
        return Ok(());
    }
    println!(
        "IronMem {suite}: {}/{} = {:.1}% ({})",
        report.correct,
        report.total,
        report.accuracy() * 100.0,
        report.mode
    );
    for (ability, score) in &report.per_ability {
        println!(
            "  {ability}: {}/{} = {:.1}%",
            score.correct,
            score.total,
            score.accuracy() * 100.0
        );
    }
    Ok(())
}

async fn run_compliance_report(cfg: &config::Config, out: &str) -> Result<()> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;
    let report = compliance::generate(&database).await?;

    std::fs::create_dir_all(out)?;
    let stamp = report.generated_at.replace([':', '.'], "-");
    let md_path = std::path::Path::new(out).join(format!("{stamp}-compliance.md"));
    std::fs::write(&md_path, report.to_markdown())?;
    let json_path = std::path::Path::new(out).join(format!("{stamp}-compliance.json"));
    std::fs::write(&json_path, serde_json::to_string_pretty(&report)?)?;

    println!(
        "IronMem compliance: {} namespace chain(s), integrity: {}; {} inventory row(s), {} snapshot(s)",
        report.chains.len(),
        if report.all_chains_valid() {
            "ALL VALID"
        } else {
            "FAILED"
        },
        report.inventory.len(),
        report.snapshots.len()
    );
    println!("Report: {}", md_path.display());
    if !report.all_chains_valid() {
        anyhow::bail!("ledger chain verification failed — see report");
    }
    Ok(())
}

async fn run_ledger_migrate(
    cfg: &config::Config,
    namespace: &str,
    out: &str,
    apply: bool,
    actor: &str,
) -> Result<()> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;
    let evidence = compliance::build_ledger_evidence(&database, namespace).await?;
    anyhow::ensure!(
        !evidence.evidence.entries.is_empty(),
        "namespace '{namespace}' has no ledger entries"
    );
    std::fs::create_dir_all(out)?;
    let safe_namespace: String = namespace
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let evidence_path = std::path::Path::new(out).join(format!(
        "ledger-{}-{}.json",
        safe_namespace,
        &evidence.evidence_sha256[..16]
    ));
    std::fs::write(&evidence_path, serde_json::to_vec_pretty(&evidence)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&evidence_path, std::fs::Permissions::from_mode(0o600))?;
    }
    println!(
        "Ledger evidence: namespace={} entries={} forks={} sha256={}",
        evidence.evidence.namespace,
        evidence.evidence.entries.len(),
        evidence.evidence.forks.len(),
        evidence.evidence_sha256
    );
    println!("Evidence: {}", evidence_path.display());
    if apply {
        let migration = compliance::apply_ledger_migration(&database, &evidence, actor).await?;
        println!(
            "Migration applied: epoch={} start_entry_id={} evidence_sha256={}",
            migration.epoch.epoch, migration.epoch.start_entry_id, migration.evidence_sha256
        );
    } else {
        println!("Dry run only; pass --apply to append the migration genesis receipt.");
    }
    Ok(())
}

async fn run_lineage(
    cfg: &config::Config,
    memory_id: i64,
    namespace: &str,
    purpose_args: &RecallPurposeArgs,
) -> Result<()> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;
    let memory = db::get_memory_by_id_in_namespace(&database, memory_id, namespace).await?;
    let mut content_allowed = false;
    if let Some(memory) = memory {
        let project = memory.project.clone();
        let purpose = purpose_args.build(namespace, &project)?;
        let gate = egress::gate_memories(
            &database,
            vec![memory],
            namespace,
            &project,
            purpose.as_ref(),
            egress::PurposeChannel::LocalOperator("ironmem:cli".into()),
            egress::ConsumerCapabilities {
                reasoning_only_channel: true,
                exact_source_expansion: false,
                denial_diagnostics: true,
            },
            &cfg.influence,
        )
        .await?;
        content_allowed = !gate.authorized.is_empty() || !gate.advisory.is_empty();
    }
    let mut lineage = compliance::memory_lineage(&database, memory_id).await?;
    if cfg.influence.enabled && !content_allowed {
        lineage.summary = None;
    }
    println!("{}", serde_json::to_string_pretty(&lineage)?);
    Ok(())
}

async fn run_influence(cfg: &config::Config, action: InfluenceCommands) -> Result<()> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;
    match action {
        InfluenceCommands::Get {
            memory_id,
            namespace,
        } => {
            let principal = influence::PolicyPrincipal::local_operator("ironmem:cli");
            let record = influence::get_memory_policy(&database, &principal, memory_id, &namespace)
                .await
                .map_err(cli_policy_error)?;
            println!("{}", serde_json::to_string_pretty(&record)?);
        }
        InfluenceCommands::Set {
            memory_id,
            expected_version,
            reason,
            request_id,
            namespace,
            actor,
            state,
            allowed_task_types,
            denied_task_types,
            clear_allowed_tasks,
            clear_denied_tasks,
            maximum_action_risk,
            requires_original_source,
            requires_human_confirmation,
            maximum_derivation_depth,
            clear_maximum_derivation_depth,
        } => {
            anyhow::ensure!(
                !clear_allowed_tasks || allowed_task_types.is_empty(),
                "--clear-allowed-tasks cannot be combined with --allow-task"
            );
            anyhow::ensure!(
                !clear_denied_tasks || denied_task_types.is_empty(),
                "--clear-denied-tasks cannot be combined with --deny-task"
            );
            anyhow::ensure!(
                !(clear_maximum_derivation_depth && maximum_derivation_depth.is_some()),
                "--clear-maximum-derivation-depth cannot be combined with --maximum-derivation-depth"
            );
            let allowed_task_types = if clear_allowed_tasks {
                Some(Vec::new())
            } else if allowed_task_types.is_empty() {
                None
            } else {
                Some(allowed_task_types)
            };
            let denied_task_types = if clear_denied_tasks {
                Some(Vec::new())
            } else if denied_task_types.is_empty() {
                None
            } else {
                Some(denied_task_types)
            };
            let state = state
                .as_deref()
                .map(str::parse)
                .transpose()
                .map_err(anyhow::Error::new)?;
            let maximum_action_risk = maximum_action_risk
                .as_deref()
                .map(str::parse)
                .transpose()
                .map_err(anyhow::Error::new)?;
            let principal = influence::PolicyPrincipal::local_operator(actor);
            let request = influence::PolicyMutationRequest {
                expected_version,
                patch: influence::MemoryInfluencePolicyPatch {
                    state,
                    allowed_task_types,
                    denied_task_types,
                    maximum_action_risk,
                    requires_original_source,
                    requires_human_confirmation,
                    maximum_derivation_depth: if clear_maximum_derivation_depth {
                        Some(None)
                    } else {
                        maximum_derivation_depth.map(Some)
                    },
                },
                reason,
                request_id: request_id
                    .unwrap_or_else(|| format!("cli-policy-{}", uuid::Uuid::new_v4())),
            };
            let record = influence::update_memory_policy(
                &database, &principal, memory_id, &namespace, &request,
            )
            .await
            .map_err(cli_policy_error)?;
            println!("{}", serde_json::to_string_pretty(&record)?);
        }
        InfluenceCommands::Confirm {
            request_id,
            project,
            namespace,
            task_type,
            intended_action,
            action_risk,
            require_source,
            actor,
            ttl_seconds,
            output,
        } => {
            anyhow::ensure!(
                (1..=3600).contains(&ttl_seconds),
                "ttl must be 1..=3600 seconds"
            );
            let key_path = cfg
                .influence
                .confirmation_key_file
                .as_deref()
                .ok_or_else(|| {
                    anyhow::anyhow!("influence.confirmation_key_file is not configured")
                })?;
            let key = std::fs::read(key_path)?;
            let risk: influence::ActionRisk = action_risk.parse().map_err(anyhow::Error::new)?;
            let wire = purpose::RecallPurpose {
                request_id,
                namespace,
                project,
                task_type,
                intended_action,
                action_risk: risk,
                require_source_backing: require_source,
                purpose_attestation: None,
                confirmation_receipt: None,
            };
            let now = chrono::Utc::now().timestamp();
            let token = purpose::mint_confirmation_token(
                &wire,
                &key,
                "ironmem:local-operator",
                &actor,
                risk,
                now,
                now + ttl_seconds,
            )?;
            let output = std::path::Path::new(&output);
            if let Some(parent) = output.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(output, token)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(output, std::fs::Permissions::from_mode(0o600))?;
            }
            println!(
                "Confirmation receipt written to {} (expires in {}s)",
                output.display(),
                ttl_seconds
            );
        }
    }
    Ok(())
}

async fn run_contradiction(cfg: &config::Config, action: ContradictionCommands) -> Result<()> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;
    let principal = influence::PolicyPrincipal::local_operator("ironmem:cli");
    let set = match action {
        ContradictionCommands::Create {
            claim_key,
            members,
            cardinality,
            realm,
            project,
            namespace,
            reason,
        } => {
            let request = contradiction::CreateContradictionRequest {
                namespace,
                realm,
                project,
                claim_key,
                cardinality: cardinality.parse()?,
                members: members
                    .into_iter()
                    .map(|memory_id| contradiction::ContradictionMember {
                        memory_id,
                        stance: contradiction::MemberStance::Competing,
                    })
                    .collect(),
                reason,
            };
            contradiction::create(&database, &principal, &request).await?
        }
        ContradictionCommands::Show { id, namespace } => {
            contradiction::get(&database, &principal, &id, &namespace).await?
        }
        ContradictionCommands::Prefer {
            id,
            memory,
            expected_version,
            basis,
            namespace,
        } => {
            contradiction::update(
                &database,
                &principal,
                &id,
                &namespace,
                &contradiction::UpdateContradictionRequest {
                    expected_version,
                    status: contradiction::ContradictionStatus::Preferred,
                    preferred_memory_id: Some(memory),
                    basis,
                },
            )
            .await?
        }
        ContradictionCommands::Resolve {
            id,
            memory,
            expected_version,
            basis,
            namespace,
        } => {
            contradiction::update(
                &database,
                &principal,
                &id,
                &namespace,
                &contradiction::UpdateContradictionRequest {
                    expected_version,
                    status: contradiction::ContradictionStatus::Resolved,
                    preferred_memory_id: Some(memory),
                    basis,
                },
            )
            .await?
        }
    };
    println!("{}", serde_json::to_string_pretty(&set)?);
    Ok(())
}

fn cli_policy_error(error: anyhow::Error) -> anyhow::Error {
    match influence::policy_error(&error) {
        Some(policy_error) => anyhow::anyhow!("{}: {}", policy_error.code(), policy_error),
        None => error,
    }
}

async fn run_mcp(cfg: config::Config) -> Result<()> {
    // MCP stdio mode — tracing to stderr only (stdout is the MCP transport)
    let db_url = cfg.effective_database_url();
    let database = db::Database::new(&db_url).await?;
    database.migrate().await?;
    let db = std::sync::Arc::new(database);
    mcp::run_stdio(db, cfg).await?;
    Ok(())
}

async fn run_serve(mut cfg: config::Config, public: bool, no_auth: bool) -> Result<()> {
    let gateway = cfg.mcp_gateway.is_some();
    anyhow::ensure!(
        !gateway || !(public || no_auth),
        "MCP gateway authentication cannot be combined with --public or --no-auth"
    );
    let db_url = cfg.effective_database_url();
    let database = db::Database::new(&db_url).await?;
    database.migrate().await?;
    let db = std::sync::Arc::new(database);

    let sse_port = cfg.mcp_sse_port;
    let bind = serve_bind_addr(sse_port);
    let auth_token = if gateway || no_auth {
        cfg.auth_token = None;
        None
    } else {
        Some(cfg.ensure_auth_token()?)
    };

    println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
    println!("  IronMem MCP Server");
    println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
    println!("  Local:  http://127.0.0.1:{}/mcp", sse_port);
    match auth_token.as_deref() {
        Some(_) => println!("  Auth:   Bearer (read your configured token file or settings)"),
        None if gateway => println!("  Auth:   Cloudflare Access assertion"),
        None => println!("  Auth:   Disabled (--no-auth)"),
    }
    println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");

    if public {
        // Launch Cloudflare tunnel in background
        let tunnel_port = sse_port;
        let tunnel_auth_token = auth_token.clone();
        tokio::spawn(async move {
            // Give the SSE server a moment to bind
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            run_cloudflare_tunnel(tunnel_port, tunnel_auth_token).await;
        });
    }

    let serve_cfg = cfg.clone();
    mcp::run_streamable_http(db, serve_cfg, bind).await?;

    Ok(())
}

fn serve_bind_addr(port: u16) -> std::net::SocketAddr {
    format!("127.0.0.1:{port}").parse().unwrap()
}

/// Bind host for `ironmem server` MCP SSE. `flag` wins over `env`. Both
/// default to loopback. A value may be a host (`0.0.0.0`) or `host:port`.
fn resolve_server_sse_bind(
    port: u16,
    flag: Option<&str>,
    env: Option<&str>,
) -> Result<std::net::SocketAddr> {
    let host = flag.or(env).unwrap_or("127.0.0.1");
    parse_bind_host(host, port)
}

fn parse_bind_host(host: &str, port: u16) -> Result<std::net::SocketAddr> {
    let host = host.trim();
    if host.is_empty() {
        anyhow::bail!("MCP SSE bind host is empty");
    }
    if let Ok(addr) = host.parse::<std::net::SocketAddr>() {
        return Ok(addr);
    }
    let candidate = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    candidate
        .parse()
        .map_err(|err| anyhow::anyhow!("invalid MCP SSE bind '{host}': {err}"))
}

fn sse_bind_lacks_token(addr: std::net::SocketAddr, token: Option<&str>) -> bool {
    !addr.ip().is_loopback() && token.map(str::trim).unwrap_or("").is_empty()
}

fn warn_exposed_sse_without_token(addr: std::net::SocketAddr, token: Option<&str>) {
    if sse_bind_lacks_token(addr, token) {
        let message = format!(
            "MCP SSE is listening on {addr} without an auth token. Set auth_token in settings before exposing this port off localhost."
        );
        tracing::warn!("{message}");
        eprintln!("warning: {message}");
    }
}

async fn run_cloudflare_tunnel(port: u16, auth_token: Option<String>) {
    // Try cloudflared first (installed binary), then npx fallback
    let url = format!("http://localhost:{}", port);

    // Check for cloudflared binary
    let cloudflared = tokio::process::Command::new("cloudflared")
        .arg("--version")
        .output()
        .await;

    if cloudflared.is_ok() {
        println!("\n  Starting Cloudflare Tunnel (cloudflared)...\n");
        let mut child = match tokio::process::Command::new("cloudflared")
            .args(["tunnel", "--url", &url, "--http-host-header", "localhost"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                eprintln!("  Failed to start cloudflared: {}", e);
                return;
            }
        };

        // Read stderr for the tunnel URL
        if let Some(stderr) = child.stderr.take() {
            let reader = tokio::io::BufReader::new(stderr);
            use tokio::io::AsyncBufReadExt;
            let mut lines = reader.lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if line.contains("https://") && line.contains(".trycloudflare.com") {
                    if let Some(url) = line.split_whitespace().find(|s| s.starts_with("https://")) {
                        println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
                        println!("  Public URL: {}", url);
                        println!();
                        println!("  Remote MCP setup:");
                        println!("    URL:   {}/mcp", url);
                        match auth_token.as_deref() {
                            Some(_) => println!(
                                "    Auth:  Bearer (read your configured token file or settings)"
                            ),
                            None => println!("    Auth:  None"),
                        }
                        println!(
                            "    Note:  trycloudflare URLs are ephemeral and change on restart."
                        );
                        println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
                    }
                }
                tracing::debug!("cloudflared: {}", line);
            }
        }

        let _ = child.wait().await;
    } else {
        // Fallback: try npx with cloudflared
        println!("\n  cloudflared not found. Install it for best results:");
        #[cfg(target_os = "macos")]
        println!("    brew install cloudflared");
        #[cfg(target_os = "windows")]
        println!("    winget install Cloudflare.cloudflared");
        #[cfg(target_os = "linux")]
        println!("    See https://pkg.cloudflare.com/ for your distro");
        println!("    # or: https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/downloads/\n");
        println!("  Trying npx fallback...\n");

        let mut child = match tokio::process::Command::new("npx")
            .args([
                "-y",
                "cloudflared",
                "tunnel",
                "--url",
                &url,
                "--http-host-header",
                "localhost",
            ])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                eprintln!("  Failed to start tunnel: {}", e);
                #[cfg(target_os = "macos")]
                eprintln!("  Install cloudflared manually: brew install cloudflared");
                #[cfg(target_os = "windows")]
                eprintln!("  Install cloudflared manually: winget install Cloudflare.cloudflared");
                #[cfg(target_os = "linux")]
                eprintln!("  Install cloudflared manually: see https://pkg.cloudflare.com/");
                return;
            }
        };

        if let Some(stderr) = child.stderr.take() {
            let reader = tokio::io::BufReader::new(stderr);
            use tokio::io::AsyncBufReadExt;
            let mut lines = reader.lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if line.contains("https://") && line.contains(".trycloudflare.com") {
                    if let Some(url) = line.split_whitespace().find(|s| s.starts_with("https://")) {
                        println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
                        println!("  Public URL: {}", url);
                        println!();
                        println!("  Remote MCP setup:");
                        println!("    URL:   {}/mcp", url);
                        match auth_token.as_deref() {
                            Some(_) => println!(
                                "    Auth:  Bearer (read your configured token file or settings)"
                            ),
                            None => println!("    Auth:  None"),
                        }
                        println!(
                            "    Note:  trycloudflare URLs are ephemeral and change on restart."
                        );
                        println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
                    }
                }
                tracing::debug!("cloudflared: {}", line);
            }
        }

        let _ = child.wait().await;
    }
}

async fn run_gc(cfg: &config::Config) -> Result<()> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;
    let (count, bytes) = db::gc_blobs(&database).await?;
    println!("🧹 CCR gc: removed {count} unreferenced blob(s), freed {bytes} compressed bytes");
    Ok(())
}

async fn run_feedback(
    cfg: &config::Config,
    memory_id: i64,
    project: Option<&str>,
    signal: &str,
    weight: f64,
    detail: Option<&str>,
) -> Result<()> {
    let project = resolve_project(project)?;
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;
    let id =
        db::record_memory_feedback(&database, memory_id, &project, signal, weight, detail).await?;
    println!(
        "Recorded feedback #{id} for memory {memory_id}: signal={signal}, weight={:.2}",
        weight
    );
    Ok(())
}

async fn run_reflect(
    cfg: &config::Config,
    project: Option<&str>,
    all: bool,
    dry_run: bool,
    apply: bool,
    limit: i64,
    list: bool,
) -> Result<()> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;
    let filter = if all {
        None
    } else {
        Some(resolve_project(project)?)
    };
    if list {
        let proposals = reflection::list(&database, filter.as_deref(), None, limit.max(1)).await?;
        println!("{} reflection proposal(s):", proposals.len());
        for p in proposals {
            println!(
                "\n#{} [{}:{}] {} source(s)\n{}",
                p.id,
                p.status,
                p.kind,
                p.source_memory_ids.len(),
                p.proposed_summary
            );
        }
        return Ok(());
    }

    let (embedder, store) = vectorstore::build_semantic(&database, cfg).await;
    let report = reflection::run(
        &database,
        embedder.as_deref(),
        store.as_ref(),
        filter.as_deref(),
        dry_run,
        apply,
        limit.max(1),
    )
    .await?;
    println!(
        "Reflection{}: scanned={}, proposals={}, written={}, applied={}",
        if report.dry_run { " dry-run" } else { "" },
        report.scanned,
        report.proposals,
        report.proposals_written.len(),
        report.applied
    );
    Ok(())
}

async fn run_code_relink(
    cfg: &config::Config,
    project: Option<&str>,
    dry_run: bool,
    anchor_only: bool,
    relink_only: bool,
) -> Result<()> {
    let project = resolve_project(project)?;
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;

    let mut created = 0;
    let mut relinked = 0;
    let mut scanned = 0;
    if !relink_only {
        let r = code_anchor::anchor_project(&database, &project, dry_run).await?;
        created += r.anchors_created;
        scanned = scanned.max(r.scanned_symbols);
    }
    if !anchor_only {
        let r = code_anchor::relink_project(&database, &project, dry_run).await?;
        relinked += r.anchors_relinked;
        scanned = scanned.max(r.scanned_symbols);
    }
    println!(
        "Code relink{}: scanned_symbols={}, anchors_created={}, anchors_relinked={}",
        if dry_run { " dry-run" } else { "" },
        scanned,
        created,
        relinked
    );
    Ok(())
}

async fn run_assertion(cfg: &config::Config, request: &str) -> Result<serde_json::Value> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;
    assertions::handle(
        &database,
        cfg,
        &influence::PolicyPrincipal::local_operator("ironmem:cli"),
        serde_json::from_str(request)?,
    )
    .await
}

async fn run_snapshot(cfg: &config::Config, action: SnapshotCommands) -> Result<()> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;
    match action {
        SnapshotCommands::Create {
            label,
            project,
            incremental,
        } => {
            let project = match project {
                Some(p) => Some(resolve_project(Some(&p))?),
                None => Some(resolve_project(None)?),
            };
            let snap = if incremental {
                checkpoint::create(
                    &database,
                    label.as_deref(),
                    project
                        .as_deref()
                        .ok_or_else(|| anyhow::anyhow!("project required"))?,
                    true,
                )
                .await?
            } else {
                snapshot::create(&database, label.as_deref(), project.as_deref()).await?
            };
            println!(
                "Created snapshot {} (memories={}, edges={}, blob={})",
                snap.id, snap.memory_count, snap.edge_count, snap.blob_hash
            );
        }
        SnapshotCommands::Delete { snapshot_id } => {
            checkpoint::delete(&database, &snapshot_id).await?
        }
        SnapshotCommands::Export { snapshot_id, path } => {
            checkpoint::export(&database, &snapshot_id, std::path::Path::new(&path)).await?
        }
        SnapshotCommands::Import { path, dry_run } => {
            checkpoint::ensure_native_restore(cfg, dry_run)?;
            println!(
                "{}",
                checkpoint::import(&database, std::path::Path::new(&path), dry_run).await?
            );
        }
        SnapshotCommands::List { limit } => {
            let snaps = db::list_brain_snapshots(&database, limit.max(1)).await?;
            println!("{} snapshot(s):", snaps.len());
            for s in snaps {
                println!(
                    "\n{} | {:?} | project={:?} | memories={} edges={} | {}",
                    s.id, s.label, s.project, s.memory_count, s.edge_count, s.blob_hash
                );
            }
        }
        SnapshotCommands::Restore {
            snapshot_id,
            dry_run,
        } => {
            checkpoint::ensure_native_restore(cfg, dry_run)?;
            let report = snapshot::restore(&database, &snapshot_id, dry_run).await?;
            println!(
                "Snapshot restore{} {}: memories_in_snapshot={}, edges_in_snapshot={}, restored_memories={}, restored_edges={}",
                if report.dry_run { " dry-run" } else { "" },
                report.snapshot_id,
                report.memories_in_snapshot,
                report.edges_in_snapshot,
                report.restored_memories,
                report.restored_edges
            );
        }
    }
    Ok(())
}

async fn run_sync(cfg: &config::Config, action: SyncCommands) -> Result<()> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;
    match action {
        SyncCommands::Publish {
            node,
            project,
            op,
            payload,
        } => {
            let parsed: serde_json::Value = serde_json::from_str(&payload)
                .unwrap_or_else(|_| serde_json::json!({ "text": payload }));
            let sync_payload = sync::SyncPayload::from_body(&node, &op, parsed)?;
            let result =
                sync::publish(&database, &node, project.as_deref(), &op, &sync_payload).await?;
            println!(
                "Published sync event {} lamport={} inserted={}",
                result.event_id, result.lamport, result.inserted
            );
        }
        SyncCommands::Export {
            project,
            after_lamport,
            limit,
        } => {
            let events =
                sync::export_events(&database, project.as_deref(), after_lamport, limit.max(1))
                    .await?;
            println!("{}", serde_json::to_string_pretty(&events)?);
        }
    }
    Ok(())
}

// Only the health flag is required. Older and newer servers expose different metrics.
#[derive(serde::Deserialize, serde::Serialize)]
struct CliStatus {
    ok: bool,
    #[serde(flatten)]
    metrics: std::collections::BTreeMap<String, serde_json::Value>,
}

async fn read_status(mut response: reqwest::Response) -> Result<CliStatus> {
    const MAX_STATUS_BYTES: usize = 1024 * 1024;
    anyhow::ensure!(
        response.status().is_success(),
        "Status endpoint returned {}",
        response.status()
    );
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        anyhow::ensure!(
            chunk.len() <= MAX_STATUS_BYTES - body.len(),
            "Status response exceeds 1 MiB"
        );
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|_| anyhow::anyhow!("Invalid status document"))
}

async fn run_status(cfg: &config::Config) -> Result<()> {
    let url = format!("http://127.0.0.1:{}/status", cfg.port);
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(10))
        .build()?;
    match client.get(&url).send().await {
        Ok(response) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&read_status(response).await?)?
            );
        }
        Err(_) => {
            println!("❌ ironmem server is not running (port {})", cfg.port);
            println!("   Start with: ironmem server");
        }
    }
    Ok(())
}

async fn run_search(
    cfg: &config::Config,
    query: &str,
    project: Option<&str>,
    limit: i64,
    namespace: &str,
    purpose_args: &RecallPurposeArgs,
) -> Result<()> {
    let project = resolve_project(project)?;
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;
    let memories =
        db::search_memories_in_namespace(&database, namespace, &project, query, limit).await?;
    let purpose = purpose_args.build(namespace, &project)?;
    let gate = egress::gate_memories_with_query(
        &database,
        memories,
        namespace,
        &project,
        purpose.as_ref(),
        egress::PurposeChannel::LocalOperator("ironmem:cli".into()),
        egress::ConsumerCapabilities {
            reasoning_only_channel: true,
            exact_source_expansion: false,
            denial_diagnostics: true,
        },
        &cfg.influence,
        Some(query),
    )
    .await?;
    let delivered_ids = access::gate_ids(&gate);
    let egress::GateResult {
        authorized: memories,
        advisory,
        ..
    } = gate;

    if memories.is_empty() && advisory.is_empty() {
        println!("No memories found for query: {}", query);
        return Ok(());
    }

    println!("Found {} memories:\n", memories.len() + advisory.len());
    for m in memories {
        println!("─────────────────────────────────");
        println!("ID: {}", m.id);
        println!("{}", m.summary);
        if let Some(tags) = m.tags {
            println!("Tags: {}", tags);
        }
        println!();
    }
    for m in advisory {
        println!("─────────────────────────────────");
        println!("ID: {} | advisory reasoning only", m.id);
        println!("{}", m.summary);
        println!();
    }
    access::delivered(&database, access::Delivery::Recall, &delivered_ids, None).await;
    Ok(())
}

async fn run_search_global(
    cfg: &config::Config,
    query: &str,
    limit: i64,
    namespace: &str,
    purpose_args: &RecallPurposeArgs,
) -> Result<()> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;
    let memories = db::search_all_memories_in_namespace(&database, namespace, query, limit).await?;
    let purpose = purpose_args.build(namespace, "*")?;
    let gate = egress::gate_memories_with_query(
        &database,
        memories,
        namespace,
        "*",
        purpose.as_ref(),
        egress::PurposeChannel::LocalOperator("ironmem:cli".into()),
        egress::ConsumerCapabilities {
            reasoning_only_channel: true,
            exact_source_expansion: false,
            denial_diagnostics: true,
        },
        &cfg.influence,
        Some(query),
    )
    .await?;
    let delivered_ids = access::gate_ids(&gate);
    let egress::GateResult {
        authorized: memories,
        advisory,
        ..
    } = gate;

    if memories.is_empty() && advisory.is_empty() {
        println!("No memories found across any project for query: {}", query);
        return Ok(());
    }

    println!(
        "Found {} memories across all projects:\n",
        memories.len() + advisory.len()
    );
    for m in memories {
        println!("─────────────────────────────────");
        println!("Project: {}", m.project);
        println!("ID: {}", m.id);
        println!("{}", m.summary);
        if let Some(tags) = m.tags {
            println!("Tags: {}", tags);
        }
        println!();
    }
    for m in advisory {
        println!("─────────────────────────────────");
        println!("Project: {}", m.project);
        println!("ID: {} | advisory reasoning only", m.id);
        println!("{}", m.summary);
        println!();
    }
    access::delivered(&database, access::Delivery::Recall, &delivered_ids, None).await;
    Ok(())
}

async fn run_list(
    cfg: &config::Config,
    project: Option<&str>,
    limit: i64,
    namespace: &str,
    purpose_args: &RecallPurposeArgs,
) -> Result<()> {
    let project = resolve_project(project)?;
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;
    let memories =
        db::get_recent_memories_in_namespace(&database, namespace, &project, limit).await?;
    let purpose = purpose_args.build(namespace, &project)?;
    let gate = egress::gate_memories(
        &database,
        memories,
        namespace,
        &project,
        purpose.as_ref(),
        egress::PurposeChannel::LocalOperator("ironmem:cli".into()),
        egress::ConsumerCapabilities {
            reasoning_only_channel: true,
            exact_source_expansion: false,
            denial_diagnostics: true,
        },
        &cfg.influence,
    )
    .await?;
    let delivered_ids = access::gate_ids(&gate);
    let egress::GateResult {
        authorized: memories,
        advisory,
        ..
    } = gate;

    if memories.is_empty() && advisory.is_empty() {
        println!("No memories for project: {}", project);
        return Ok(());
    }

    println!("Recent memories for {}:\n", project);
    for m in memories {
        println!("─────────────────────────────────");
        println!("ID: {}", m.id);
        println!("{}", m.summary);
        if let Some(tags) = m.tags {
            println!("Tags: {}", tags);
        }
        println!();
    }
    for m in advisory {
        println!("─────────────────────────────────");
        println!("ID: {} | advisory reasoning only", m.id);
        println!("{}", m.summary);
        println!();
    }
    access::delivered(&database, access::Delivery::Recall, &delivered_ids, None).await;
    Ok(())
}

async fn run_projects(cfg: &config::Config, limit: i64) -> Result<()> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;
    let projects = db::list_projects(&database, limit).await?;

    if projects.is_empty() {
        println!("No projects with stored memories yet.");
        return Ok(());
    }

    println!("Projects with stored memories:\n");
    for project in projects {
        println!("─────────────────────────────────");
        println!("Project: {}", project.project);
        println!("Memories: {}", project.memory_count);
        println!("Last activity: {}", format_timestamp(project.last_activity));
        println!();
    }
    Ok(())
}

async fn run_sessions(cfg: &config::Config, project: Option<&str>, limit: i64) -> Result<()> {
    let project = resolve_project(project)?;
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;
    let sessions = db::list_session_history(&database, &project, limit).await?;

    if sessions.is_empty() {
        println!("No sessions for project: {}", project);
        return Ok(());
    }

    println!("Session history for {}:\n", project);
    for session in sessions {
        println!("─────────────────────────────────");
        println!("Session: {}", session.id);
        println!("Started: {}", format_timestamp(session.started_at));
        match session.ended_at {
            Some(ended_at) => println!("Ended: {}", format_timestamp(ended_at)),
            None => println!("Ended: still running"),
        }
        println!("Compressed: {}", session.compressed);
        println!("Observations: {}", session.observation_count);
        if let Some(tags) = session.tags {
            println!("Tags: {}", tags);
        }
        println!();
    }
    Ok(())
}

async fn run_wipe(cfg: &config::Config, project: Option<&str>, force: bool) -> Result<()> {
    let project = resolve_project(project)?;

    if !force {
        print!(
            "Delete all memories for {}? This cannot be undone. [y/N] ",
            project
        );
        use std::io::Write;
        std::io::stdout().flush()?;
        let mut input = String::new();
        std::io::stdin().read_line(&mut input)?;
        if !input.trim().eq_ignore_ascii_case("y") {
            println!("Aborted.");
            return Ok(());
        }
    }

    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;

    let (_embedder, store) = vectorstore::build_semantic(&database, cfg).await;
    let ids = db::memory_ids_for_project(&database, &project).await?;
    let mut count = 0_u64;
    for id in ids {
        match db::governed_delete_memory(&database, id, Some("ironmem:wipe"), Some("project wipe"))
            .await
        {
            Ok(true) => {
                count += 1;
                if let Err(e) = vectorstore::purge_memory(&database, store.as_ref(), id).await {
                    tracing::warn!("vector/meta cleanup failed for memory {id}: {e}");
                }
            }
            Ok(false) => {}
            Err(e) => tracing::warn!("governed wipe failed for memory {id}: {e}"),
        }
    }

    // Clean up IRONMEM.md and CLAUDE.md import
    let _ = std::fs::remove_file(std::path::Path::new(&project).join("IRONMEM.md"));
    let _ = hooks::remove_claude_md_import(&project);

    println!("Wiped {} memories for {}", count, project);
    Ok(())
}

async fn run_inject(
    cfg: &config::Config,
    project: Option<&str>,
    limit: i64,
    purpose_args: &RecallPurposeArgs,
) -> Result<()> {
    let project = resolve_project(project)?;
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;

    let (embedder, store) = vectorstore::build_semantic(&database, cfg).await;
    let revision = hooks::context_revision(&database).await?;
    let memories = retrieval::rank_for_injection(
        &database,
        embedder.as_deref(),
        store.as_ref(),
        &project,
        &cfg.embedding.weights,
        cfg.embedding.recency_half_life_days,
        cfg.working_set.candidate_limit(limit.max(0) as usize),
    )
    .await?;
    let purpose = purpose_args.build(crate::governance::DEFAULT_NAMESPACE, &project)?;
    let gate = egress::gate_memories(
        &database,
        memories,
        crate::governance::DEFAULT_NAMESPACE,
        &project,
        purpose.as_ref(),
        egress::PurposeChannel::LocalOperator("ironmem:cli".into()),
        egress::ConsumerCapabilities {
            reasoning_only_channel: false,
            exact_source_expansion: false,
            denial_diagnostics: true,
        },
        &cfg.influence,
    )
    .await?;
    let candidates = gate.authorized;
    let memories = crate::working_set::select(
        &database,
        &candidates,
        &cfg.working_set,
        limit.max(0) as usize,
        chrono::Utc::now().timestamp(),
    )
    .await?;

    let mut report = hooks::inject_with_budget(
        &database,
        &project,
        &memories,
        if cfg.working_set.enabled {
            cfg.working_set.budget_bytes
        } else {
            24_000
        },
        Some(revision),
    )
    .await?;
    report.selection_omitted = candidates.len().saturating_sub(memories.len());
    println!(
        "Injected {} memories into IRONMEM.md for {} ({} bytes; {} omitted)",
        report.written_ids.len(),
        project,
        report.bytes,
        report.omitted + report.selection_omitted
    );
    if !report.telemetry_recorded {
        eprintln!("Context was written, but injection telemetry was not recorded.");
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn build_cli_governance(
    namespace: &str,
    source_type: &str,
    trust_tier: &str,
    writer: Option<String>,
    classification: &str,
    consent_state: Option<&str>,
    residency: Option<String>,
    retention_policy_id: Option<String>,
    expires_at: Option<i64>,
    legal_hold: bool,
    source_ref: Option<String>,
) -> Result<governance::MemoryGovernance> {
    Ok(governance::MemoryGovernance {
        namespace: governance::normalize_namespace(namespace),
        source_type: governance::parse_source_type(source_type)?,
        trust_tier: governance::parse_trust_tier(trust_tier)?,
        writer_identity: writer.or_else(|| Some("ironmem:cli".to_string())),
        source_ref,
        parent_memory_id: None,
        classification: governance::parse_classification(classification)?,
        consent_state: consent_state
            .map(governance::parse_consent_state)
            .transpose()?
            .flatten(),
        residency,
        retention_policy_id,
        expires_at,
        legal_hold,
    })
}

async fn run_forget(
    cfg: &config::Config,
    memory_id: i64,
    actor: &str,
    reason: Option<&str>,
) -> Result<()> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;
    let (_embedder, store) = vectorstore::build_semantic(&database, cfg).await;
    let deleted = db::governed_delete_memory(&database, memory_id, Some(actor), reason).await?;
    if deleted {
        vectorstore::purge_memory(&database, store.as_ref(), memory_id).await?;
        println!("Forgot memory id={} (ledger recorded)", memory_id);
    } else {
        println!("No memory found for id={}", memory_id);
    }
    Ok(())
}

async fn run_remember(
    cfg: &config::Config,
    text: &str,
    project: Option<&str>,
    scope: &str,
    kind: &str,
    tags: Option<&str>,
    governance: governance::MemoryGovernance,
) -> Result<()> {
    if text.trim().is_empty() {
        anyhow::bail!("memory text must not be empty");
    }
    let project = resolve_project(project)?;
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;

    let (embedder, store) = vectorstore::build_semantic(&database, cfg).await;
    let namespace = governance::normalize_namespace(&governance.namespace);
    let id = compress::remember_with_governance(
        &database,
        embedder.as_deref(),
        store.as_ref(),
        &project,
        scope,
        kind,
        text,
        tags,
        governance,
    )
    .await?;

    println!(
        "✅ Remembered memory id={} (namespace={}, scope={}, kind={}) for {}",
        id,
        namespace,
        db::clamp_scope(scope),
        db::clamp_kind(kind),
        project
    );
    Ok(())
}

async fn run_profile(cfg: &config::Config, refresh: bool) -> Result<()> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;
    let (embedder, store) = vectorstore::build_semantic(&database, cfg).await;

    if refresh {
        match profile::regenerate(&database, embedder.as_deref(), store.as_ref(), Some(cfg)).await?
        {
            Some(_) => println!("✅ Profile regenerated."),
            None => {
                println!("No user-scope memories yet — nothing to profile.");
                return Ok(());
            }
        }
    }

    match db::get_profile_memory(&database).await? {
        Some(m) => println!("\n{}", m.summary),
        None => println!(
            "(no profile yet — add facts with `ironmem remember --scope user ...`, then `ironmem profile --refresh`)"
        ),
    }
    Ok(())
}

async fn run_corrections(
    cfg: &config::Config,
    project: Option<&str>,
    all: bool,
    limit: i64,
) -> Result<()> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;

    let filter = if all {
        None
    } else {
        Some(resolve_project(project)?)
    };
    let corrections =
        db::get_memories_by_kind(&database, filter.as_deref(), "error_solution", limit).await?;

    if corrections.is_empty() {
        match &filter {
            Some(p) => println!("No corrections recorded for {p}."),
            None => println!("No corrections recorded."),
        }
        return Ok(());
    }

    println!("{} correction(s):", corrections.len());
    for c in &corrections {
        println!("\n• {}", c.summary);
    }
    Ok(())
}

async fn run_graph(
    cfg: &config::Config,
    entity: &str,
    project: Option<&str>,
    all: bool,
    history: bool,
    at: Option<&str>,
    limit: i64,
) -> Result<()> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;

    if let Some(at) = at {
        anyhow::ensure!(
            provider::is_valid_memory_date(at),
            "--at must be a valid YYYY-MM-DD date"
        );
    }
    let filter = if all {
        None
    } else {
        Some(resolve_project(project)?)
    };
    let edges = db::memory_edges_for_entity_at(
        &database,
        filter.as_deref(),
        entity,
        history,
        at,
        limit.max(1) as usize,
    )
    .await?;

    if edges.is_empty() {
        match &filter {
            Some(p) => println!("No graph edges for {entity:?} in {p}."),
            None => println!("No graph edges for {entity:?}."),
        }
        return Ok(());
    }

    match at {
        Some(at) => println!("{} graph edge(s) for {entity:?} at {at}:", edges.len()),
        None => println!("{} graph edge(s) for {entity:?}:", edges.len()),
    }
    for e in &edges {
        let mut suffix = String::new();
        if let Some(from) = &e.valid_from {
            suffix.push_str(&format!(" from {from}"));
        }
        if let Some(until) = &e.valid_until {
            suffix.push_str(&format!(" until {until}"));
        }
        if let Some(reason) = &e.superseded_reason {
            suffix.push_str(&format!(" [{reason} -> {:?}]", e.superseded_by));
        }
        println!(
            "\n• {} --{}--> {}{} (memory {}, confidence {:.2})",
            e.source, e.relation, e.target, suffix, e.memory_id, e.confidence
        );
    }
    Ok(())
}

async fn run_graph_delete(cfg: &config::Config, edge_id: i64) -> Result<()> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;
    let deleted = db::curate_memory_edge_delete(&database, edge_id).await?;
    if deleted {
        println!("Graph edge {edge_id} marked user_deleted.");
    } else {
        println!("Graph edge {edge_id} was not active or does not exist.");
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_graph_update(
    cfg: &config::Config,
    edge_id: i64,
    source: &str,
    relation: &str,
    target: &str,
    valid_from: Option<&str>,
    valid_until: Option<&str>,
    confidence: f64,
) -> Result<()> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;
    if let Some(v) = valid_from {
        anyhow::ensure!(
            provider::is_valid_memory_date(v),
            "--valid-from must be YYYY-MM-DD"
        );
    }
    if let Some(v) = valid_until {
        anyhow::ensure!(
            provider::is_valid_memory_date(v),
            "--valid-until must be YYYY-MM-DD"
        );
    }
    let updated = db::curate_memory_edge_update(
        &database,
        edge_id,
        source,
        relation,
        target,
        valid_from,
        valid_until,
        confidence,
    )
    .await?;
    if updated {
        println!("Graph edge {edge_id} updated.");
    } else {
        println!("Graph edge {edge_id} does not exist.");
    }
    Ok(())
}

async fn run_reconcile(
    cfg: &config::Config,
    project: Option<&str>,
    all: bool,
    dry_run: bool,
) -> Result<()> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;

    let filter = if all {
        None
    } else {
        Some(resolve_project(project)?)
    };
    let report = db::reconcile_memory_graph(&database, filter.as_deref(), dry_run).await?;
    println!(
        "Graph reconciliation{}: scanned={}, duplicates={}, current_state_updates={}, active_edges={}",
        if dry_run { " dry-run" } else { "" },
        report.scanned,
        report.duplicates,
        report.current_state_updates,
        report.active_edges
    );
    Ok(())
}

async fn run_graph_backfill(
    cfg: &config::Config,
    project: Option<&str>,
    all: bool,
    limit: i64,
    dry_run: bool,
) -> Result<()> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;

    if let Err(e) = provider::resolve_api_key(cfg.provider) {
        println!("Graph backfill skipped: provider is not configured ({e}).");
        return Ok(());
    }

    let filter = if all {
        None
    } else {
        Some(resolve_project(project)?)
    };
    let memories =
        db::memories_without_edges(&database, filter.as_deref(), limit.max(1) as usize).await?;
    let mut scanned = 0_usize;
    let mut with_relations = 0_usize;
    let mut inserted = 0_usize;

    for memory in &memories {
        scanned += 1;
        let relations = provider::extract_relations_from_memory_text(
            &memory.summary,
            memory.tags.as_deref(),
            cfg,
        )
        .await?;
        if !relations.is_empty() {
            with_relations += 1;
        }
        if dry_run {
            inserted += relations.len();
            continue;
        }
        for relation in relations {
            let edge = db::NewMemoryEdge {
                project: memory.project.clone(),
                memory_id: memory.id,
                source: relation.source.clone(),
                relation: relation.relation.clone(),
                target: relation.target.clone(),
                valid_from: relation.valid_from.clone(),
                valid_until: relation.valid_until.clone(),
                confidence: relation.confidence,
            };
            match db::insert_memory_edge(&database, &edge).await {
                Ok(_) => {
                    inserted += 1;
                    let _ = db::insert_memory_entity(&database, memory.id, &relation.source).await;
                    let _ = db::insert_memory_entity(&database, memory.id, &relation.target).await;
                }
                Err(e) => tracing::warn!("graph backfill edge skipped (memory {}): {e}", memory.id),
            }
        }
    }

    println!(
        "Graph backfill{}: scanned={}, memories_with_relations={}, edges={}",
        if dry_run { " dry-run" } else { "" },
        scanned,
        with_relations,
        inserted
    );
    Ok(())
}

async fn run_compress_cmd(cfg: &config::Config, session_id: &str) -> Result<()> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;
    // Surface a friendly error early if the session doesn't exist.
    db::get_session(&database, session_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Session not found"))?;

    let observations = db::get_observations_for_session(&database, session_id).await?;
    if observations.is_empty() {
        println!("No observations for this session");
        return Ok(());
    }

    println!(
        "Compressing {} observations via {}...",
        observations.len(),
        cfg.model
    );

    let (embedder, store) = vectorstore::build_semantic(&database, cfg).await;
    let memory_id = compress::run(
        &database,
        embedder.as_deref(),
        store.as_ref(),
        cfg,
        session_id,
    )
    .await?;

    println!("✅ Memory created (id={})", memory_id);
    if let Some(memory) = db::get_memory_by_id(&database, memory_id).await? {
        println!("\nSummary:\n{}", memory.summary);
        println!("\nTags: {}", memory.tags.unwrap_or_default());
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_sweep_cmd(
    cfg: &config::Config,
    compress_idle: &str,
    min_observations: i64,
    limit: i64,
    dry_run: bool,
    dream_due: bool,
    apply: bool,
) -> Result<()> {
    let (database, embedder, store) = sweep::open_db_and_semantic(cfg).await?;
    if dream_due {
        let due_after_secs = (cfg.scheduler.dream_interval_hours as i64).max(1) * 60 * 60;
        let options = sweep::DreamSweepOptions {
            due_after_secs,
            apply,
            dry_run,
            limit: limit.max(1),
        };
        let report = sweep::run_dream_sweep(
            &database,
            cfg,
            &options,
            embedder.as_deref(),
            store.as_ref(),
        )
        .await?;
        print_sweep_report(
            "dream",
            dry_run,
            &format!(
                "dream_due=true apply={} due_after={}h limit={}",
                apply,
                cfg.scheduler.dream_interval_hours,
                limit.max(1)
            ),
            &report,
        );
        return Ok(());
    }

    let options = sweep::CompressionSweepOptions {
        compress_idle_secs: sweep::parse_duration_secs(compress_idle)?,
        min_observations: min_observations.max(0),
        limit: limit.max(1),
        dry_run,
        lease_secs: (cfg.auto_compress.lease_minutes as i64).max(1) * 60,
    };
    let report = sweep::run_compression_sweep(
        &database,
        cfg,
        &options,
        embedder.as_deref(),
        store.as_ref(),
    )
    .await?;
    print_sweep_report(
        "compress",
        dry_run,
        &format!(
            "compress_idle={} min_observations={} limit={}",
            compress_idle,
            min_observations.max(0),
            limit.max(1)
        ),
        &report,
    );
    Ok(())
}

fn print_sweep_report(kind: &str, dry_run: bool, header: &str, report: &sweep::SweepReport) {
    let dry_run = dry_run || report.dry_run;
    println!("SWEEP kind={kind} dry_run={dry_run} {header}");
    for action in &report.actions {
        let idle = action
            .idle_secs
            .map(format_duration)
            .unwrap_or_else(|| "-".to_string());
        let observations = action
            .observation_count
            .map(|n| n.to_string())
            .unwrap_or_else(|| "-".to_string());
        println!(
            "candidate project={} idle={} observations={} action={} status={} reason={}{}",
            action.project,
            idle,
            observations,
            action.action,
            action.status,
            action.reason,
            action
                .detail
                .as_deref()
                .filter(|_| action.status != "failed")
                .map(|d| format!(" detail={}", d.replace('\n', " ")))
                .unwrap_or_default()
        );
    }
    println!(
        "summary candidates={} compressed={} dreamed={} skipped={} failed={}",
        report.candidates, report.compressed, report.dreamed, report.skipped, report.failed
    );
}

fn format_duration(secs: i64) -> String {
    if secs >= 3600 {
        format!("{:.1}h", secs as f64 / 3600.0)
    } else if secs >= 60 {
        format!("{:.1}m", secs as f64 / 60.0)
    } else {
        format!("{secs}s")
    }
}

async fn run_scheduler_cmd(cfg: config::Config, action: SchedulerCommands) -> Result<()> {
    match action {
        SchedulerCommands::Run => sweep::run_scheduler(cfg).await,
        SchedulerCommands::InstallLaunchd => {
            let path = sweep::install_launchd(&cfg)?;
            println!("Installed launchd agent: {}", path.display());
            #[cfg(target_os = "macos")]
            {
                let domain = launchd_gui_domain()?;
                let _ = std::process::Command::new("launchctl")
                    .arg("bootout")
                    .arg(&domain)
                    .arg(&path)
                    .status();
                match std::process::Command::new("launchctl")
                    .arg("bootstrap")
                    .arg(&domain)
                    .arg(&path)
                    .status()
                {
                    Ok(status) if status.success() => {
                        println!("launchd agent started: {}", cfg.scheduler.launchd_label);
                    }
                    Ok(status) => {
                        println!(
                            "launchd plist written, but bootstrap exited with status {status}. Start manually with: launchctl bootstrap {} {}",
                            domain,
                            path.display()
                        );
                    }
                    Err(e) => {
                        println!(
                            "launchd plist written, but bootstrap failed: {e}. Start manually with: launchctl bootstrap {} {}",
                            domain,
                            path.display()
                        );
                    }
                }
            }
            Ok(())
        }
        SchedulerCommands::UninstallLaunchd => {
            #[cfg(target_os = "macos")]
            {
                let domain = launchd_gui_domain()?;
                let label = format!("{}/{}", domain, cfg.scheduler.launchd_label);
                let _ = std::process::Command::new("launchctl")
                    .arg("bootout")
                    .arg(&label)
                    .status();
            }
            let path = sweep::uninstall_launchd(&cfg)?;
            println!("Removed launchd agent: {}", path.display());
            Ok(())
        }
    }
}

#[cfg(target_os = "macos")]
fn launchd_gui_domain() -> Result<String> {
    let output = std::process::Command::new("id").arg("-u").output()?;
    if !output.status.success() {
        anyhow::bail!("failed to resolve uid with id -u");
    }
    let uid = String::from_utf8(output.stdout)?.trim().to_string();
    Ok(format!("gui/{uid}"))
}

async fn run_embed(
    cfg: &config::Config,
    project: Option<&str>,
    all: bool,
    force: bool,
) -> Result<()> {
    let database = db::Database::new(&cfg.effective_database_url()).await?;
    database.migrate().await?;

    let embedder = match embedder::resolve_embedder(cfg).await {
        Some(e) => e,
        None => anyhow::bail!(
            "No embedder configured. Set `embedding.provider` in settings, or run a local \
             Ollama (e.g. `ollama pull nomic-embed-text`), then retry."
        ),
    };
    let store = vectorstore::make_vector_store(&database, embedder.dim()).await;

    let filter = if all { None } else { project };
    let scope = filter.unwrap_or("all projects");
    println!(
        "Embedding memories ({}) with {}{}...",
        scope,
        embedder.id(),
        if force { ", rebuilding index" } else { "" }
    );

    let count =
        vectorstore::backfill(&database, embedder.as_ref(), store.as_ref(), filter, force).await?;

    println!("✅ Embedded {} memory(ies)", count);
    Ok(())
}

fn resolve_project(project: Option<&str>) -> Result<String> {
    match project {
        Some(p) => Ok(p.to_string()),
        None => {
            let cwd = std::env::current_dir()?;
            // Walk up to find git root
            let mut dir = cwd.as_path();
            loop {
                if dir.join(".git").exists() {
                    return Ok(dir.to_string_lossy().to_string());
                }
                match dir.parent() {
                    Some(parent) => dir = parent,
                    None => return Ok(cwd.to_string_lossy().to_string()),
                }
            }
        }
    }
}

fn format_timestamp(timestamp: i64) -> String {
    match Local.timestamp_opt(timestamp, 0).single() {
        Some(dt) => dt.format("%Y-%m-%d %H:%M:%S %Z").to_string(),
        None => timestamp.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn status_reader_preserves_metrics_and_rejects_invalid_or_oversized_bodies() {
        async fn read(body: Vec<u8>) -> Result<CliStatus> {
            let response = axum::http::Response::new(reqwest::Body::from(body));
            read_status(response.into()).await
        }
        let status = read(br#"{"ok":true,"sessions":3,"extra":{"count":1}}"#.to_vec())
            .await
            .unwrap();
        assert!(status.ok);
        assert_eq!(status.metrics["extra"]["count"], 1);
        assert!(read(br#"{"ok":"yes"}"#.to_vec()).await.is_err());
        assert!(read(b"raw console message".to_vec()).await.is_err());
        assert!(read(vec![b' '; 1024 * 1024 + 1]).await.is_err());
    }

    #[test]
    fn remote_mcp_origin_is_loopback_only() {
        let bind = serve_bind_addr(37779);

        assert!(bind.ip().is_loopback(), "remote MCP origin bound to {bind}");
        assert_eq!(bind.port(), 37779);
    }

    #[test]
    fn server_sse_defaults_to_loopback() {
        let bind = resolve_server_sse_bind(37779, None, None).unwrap();
        assert!(bind.ip().is_loopback(), "default SSE bind was {bind}");
        assert_eq!(bind.port(), 37779);
        assert!(!sse_bind_lacks_token(bind, None));
    }

    #[test]
    fn server_sse_flag_overrides_env_and_warns_without_token() {
        let bind = resolve_server_sse_bind(37779, Some("0.0.0.0"), Some("127.0.0.1")).unwrap();
        assert_eq!(bind.ip(), std::net::Ipv4Addr::UNSPECIFIED);
        assert!(sse_bind_lacks_token(bind, None));
        assert!(sse_bind_lacks_token(bind, Some("  ")));
        assert!(!sse_bind_lacks_token(bind, Some("secret")));
    }

    #[test]
    fn server_sse_env_bind_and_explicit_port() {
        let bind = resolve_server_sse_bind(37779, None, Some("192.0.2.10")).unwrap();
        assert_eq!(bind, "192.0.2.10:37779".parse().unwrap());
        let with_port = resolve_server_sse_bind(1, None, Some("127.0.0.1:39999")).unwrap();
        assert_eq!(with_port, "127.0.0.1:39999".parse().unwrap());
        assert!(parse_bind_host("", 1).is_err());
    }
}

#[cfg(test)]
mod access_cli_tests {
    use super::*;

    #[tokio::test]
    async fn assertions_cli_contract() -> Result<()> {
        anyhow::ensure!(
            std::env::var_os("DATABASE_URL").is_none(),
            "isolated CLI test requires DATABASE_URL unset"
        );
        let dir = tempfile::tempdir()?;
        let mut cfg = config::Config {
            db_path: dir.path().join("cli.db").to_str().unwrap().into(),
            ..Default::default()
        };
        cfg.assertions.enabled = true;
        let db = db::Database::new(&cfg.db_path).await?;
        db.migrate().await?;
        let session = db::create_session(&db, "synthetic").await?;
        let id = db::insert_memory(&db, "synthetic", &session, "Rust 1.80", None).await?;
        let scope = serde_json::json!({"namespace":"local","project":"synthetic","subject":"rust","predicate":"version"});
        let write=serde_json::json!({"op":"write","scope":scope,"expected_version":0,"memory_id":id,"value":"1.80","valid_from":0}).to_string();
        assert!(matches!(
            Cli::try_parse_from(["ironmem", "assertion", &write])?.command,
            Commands::Assertion { .. }
        ));
        let receipt = run_assertion(&cfg, &write).await?;
        let result = run_assertion(
            &cfg,
            &serde_json::json!({"op":"query","scope":scope}).to_string(),
        )
        .await?;
        assert_eq!(result["current_id"], receipt["id"]);
        db.pool.close().await;
        Ok(())
    }

    #[tokio::test]
    async fn access_cli_delivery_parity() -> Result<()> {
        anyhow::ensure!(
            std::env::var_os("DATABASE_URL").is_none(),
            "CLI fixture requires DATABASE_URL unset to avoid opening an external database"
        );
        let dir = tempfile::tempdir()?;
        let project = dir.path().to_str().unwrap();
        let cfg = config::Config {
            db_path: dir.path().join("cli.db").to_str().unwrap().into(),
            ..Default::default()
        };
        let database = db::Database::new(&cfg.db_path).await?;
        database.migrate().await?;
        let session = db::create_session(&database, project).await?;
        let id = db::insert_memory(
            &database,
            project,
            &session,
            "synthetictelemetry CLI fixture",
            None,
        )
        .await?;
        run_search(
            &cfg,
            "synthetictelemetry",
            Some(project),
            10,
            "local",
            &RecallPurposeArgs::default(),
        )
        .await?;
        run_search_global(
            &cfg,
            "synthetictelemetry",
            10,
            "local",
            &RecallPurposeArgs::default(),
        )
        .await?;
        run_list(
            &cfg,
            Some(project),
            10,
            "local",
            &RecallPurposeArgs::default(),
        )
        .await?;
        assert_eq!(access::stats(&database, &[id]).await?[&id].recall_count, 3);
        run_search(
            &cfg,
            "nonexistenttoken",
            Some(project),
            10,
            "local",
            &RecallPurposeArgs::default(),
        )
        .await?;
        assert_eq!(access::stats(&database, &[id]).await?[&id].recall_count, 3);
        database.pool.close().await;
        Ok(())
    }
}

#[cfg(test)]
#[path = "../tests/assurance/cli_inputs.rs"]
mod cli_inputs;

#[cfg(test)]
mod probe;
