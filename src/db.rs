use crate::sqlx;
use anyhow::Result;
use chrono::Utc;
use futures_util::TryStreamExt;
use serde::{Deserialize, Serialize};
use sqlx::any::AnyPoolOptions;
use sqlx::{AnyPool, Row};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::OnceLock;

use crate::governance::{
    classification_str, consent_state_str, evidence_root_id, ledger_entry_hash, memory_record_hash,
    new_evidence_root_id, normalize_namespace, sha256_hex, source_type_str, trust_tier_str,
    MemoryGovernance, DEFAULT_NAMESPACE,
};
use crate::influence::{
    MemoryInfluencePolicy, MemoryInfluencePolicyRecord, PolicyError, PolicyMutationRequest,
    PolicyPrincipal, StoredInfluencePolicy,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Backend {
    Sqlite,
    Postgres,
}

#[derive(Clone)]
pub struct Database {
    pub pool: AnyPool,
    pub backend: Backend,
}

/// Reserve a SQLite writer before reads and refresh its pooled schema cache.
/// PostgreSQL uses its normal transaction isolation unless the caller strengthens it.
pub async fn begin_write(db: &Database) -> Result<sqlx::Transaction<'_, sqlx::Any>> {
    let mut tx = if matches!(db.backend, Backend::Sqlite) {
        db.pool.begin_with("BEGIN IMMEDIATE").await?
    } else {
        db.pool.begin().await?
    };
    if matches!(db.backend, Backend::Sqlite) {
        sqlx::query("SELECT name FROM sqlite_master LIMIT 1")
            .fetch_optional(&mut *tx)
            .await?;
    }
    Ok(tx)
}

// SQLite's busy handler blocks the calling worker while another connection owns
// the write reservation. Gate ledger writers asynchronously inside this process
// before taking BEGIN IMMEDIATE; the database reservation still protects against
// other processes, while this gate prevents Tokio worker-pool starvation.
static SQLITE_LEDGER_WRITE_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

fn sqlite_ledger_write_lock() -> &'static tokio::sync::Mutex<()> {
    SQLITE_LEDGER_WRITE_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Session {
    pub id: String,
    pub project: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub compressed: bool,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Observation {
    pub id: i64,
    pub session_id: String,
    pub project: String,
    pub tool: String,
    pub input: Option<String>,
    pub output: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Memory {
    pub id: i64,
    pub project: String,
    pub session_id: String,
    pub summary: String,
    pub tags: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct MemoryLedgerEntry {
    pub id: i64,
    pub namespace: String,
    pub memory_id: Option<i64>,
    pub op_type: String,
    pub actor: Option<String>,
    pub prev_hash: Option<String>,
    pub entry_hash: String,
    pub payload: String,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct DatedMemory {
    pub memory: Memory,
    pub kind: String,
    pub event_time: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryChunk {
    pub id: i64,
    pub chunk_id: String,
    pub project: String,
    pub memory_id: i64,
    pub session_id: String,
    pub ordinal: i64,
    pub density: String,
    pub kind: String,
    pub title: String,
    pub summary: String,
    pub source_hash: Option<String>,
    pub source_start: Option<i64>,
    pub source_end: Option<i64>,
    pub token_estimate: i64,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct NewMemoryChunk {
    pub chunk_id: String,
    pub project: String,
    pub memory_id: i64,
    pub session_id: String,
    pub ordinal: i64,
    pub density: String,
    pub kind: String,
    pub title: String,
    pub summary: String,
    pub source_hash: Option<String>,
    pub source_start: Option<i64>,
    pub source_end: Option<i64>,
    pub token_estimate: i64,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ProjectSummary {
    pub project: String,
    pub memory_count: i64,
    pub last_activity: i64,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct NewMemoryEdge {
    pub project: String,
    pub memory_id: i64,
    pub source: String,
    pub relation: String,
    pub target: String,
    pub valid_from: Option<String>,
    pub valid_until: Option<String>,
    pub confidence: f64,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct MemoryEdge {
    pub id: i64,
    pub project: String,
    pub memory_id: i64,
    pub source: String,
    pub relation: String,
    pub target: String,
    pub valid_from: Option<String>,
    pub valid_until: Option<String>,
    pub observed_at: i64,
    pub confidence: f64,
    pub superseded_by: Option<i64>,
    pub superseded_reason: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq, Default)]
pub struct ReconcileReport {
    pub scanned: usize,
    pub duplicates: usize,
    pub current_state_updates: usize,
    pub active_edges: usize,
    pub dry_run: bool,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct SessionHistoryEntry {
    pub id: String,
    pub project: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub compressed: bool,
    pub observation_count: i64,
    pub tags: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct SweepCandidate {
    pub session_id: String,
    pub project: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub last_observation_at: Option<i64>,
    pub last_activity_at: i64,
    pub observation_count: i64,
    pub compressed: bool,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct DreamCandidate {
    pub project: String,
    pub memory_count: i64,
    pub last_activity: i64,
}

#[derive(Debug, Clone)]
pub struct NewSweepEvent<'a> {
    pub session_id: Option<&'a str>,
    pub project: &'a str,
    pub action: &'a str,
    pub dry_run: bool,
    pub status: &'a str,
    pub reason: &'a str,
    pub detail: Option<&'a str>,
    pub subject_last_activity: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[allow(dead_code)]
pub struct MemoryFeedback {
    pub id: i64,
    pub memory_id: i64,
    pub project: String,
    pub signal: String,
    pub weight: f64,
    pub detail: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[allow(dead_code)]
pub struct InjectionEvent {
    pub id: i64,
    pub project: String,
    pub session_id: Option<String>,
    pub memory_id: i64,
    pub rank: i64,
    pub query: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct MemoryScoreAdjustment {
    pub memory_id: i64,
    pub feedback_score: f64,
    pub injection_count: i64,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct CodeAnchor {
    pub id: i64,
    pub project: String,
    pub memory_id: i64,
    pub path: String,
    pub language: String,
    pub symbol_kind: String,
    pub symbol_name: String,
    pub ast_hash: String,
    pub context_hash: String,
    pub start_byte: i64,
    pub end_byte: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct ReflectionProposal {
    pub id: i64,
    pub project: String,
    pub kind: String,
    pub source_memory_ids: Vec<i64>,
    pub proposed_summary: String,
    pub status: String,
    pub created_at: i64,
    pub applied_at: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct BrainSnapshot {
    pub id: String,
    pub label: Option<String>,
    pub project: Option<String>,
    pub memory_count: i64,
    pub edge_count: i64,
    pub blob_hash: String,
    pub created_at: i64,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct SyncEvent {
    pub event_id: String,
    pub node_id: String,
    pub project: Option<String>,
    pub lamport: i64,
    pub op_type: String,
    pub payload: String,
    pub payload_hash: Option<String>,
    pub prev_hash: Option<String>,
    pub event_hash: Option<String>,
    pub signer: Option<String>,
    pub created_at: i64,
    pub applied_at: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct MemoryEvidenceRoot {
    pub evidence_root_id: String,
    pub role: String,
    pub created_at: i64,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
pub struct EvidenceRootMigrationReport {
    pub version: u32,
    pub meta_rows_created: usize,
    pub roots_backfilled: usize,
    pub inherited_roots: usize,
    pub new_roots: usize,
    pub broken_parent_memory_ids: Vec<i64>,
    pub cycle_memory_ids: Vec<i64>,
    pub last_memory_id: i64,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct EvidenceInventory {
    pub memories: i64,
    pub independent_roots: i64,
    pub direct_memories: i64,
    pub derived_memories: i64,
    pub maximum_derivation_depth: i64,
    pub missing_roots: i64,
}

const EVIDENCE_ROOT_MIGRATION_ID: &str = "2026-08-01-evidence-roots-v1";
const EVIDENCE_ROOT_MIGRATION_VERSION: u32 = 1;
const EVIDENCE_ROOT_BACKFILL_BATCH: i64 = 256;
const INFLUENCE_POLICY_MIGRATION_ID: &str = "2026-08-02-influence-policy-v1";
const INFLUENCE_POLICY_MIGRATION_VERSION: u32 = 1;

async fn add_memory_meta_column(db: &Database, column_sql: &'static str) -> Result<()> {
    match db.backend {
        Backend::Sqlite => {
            let _ = sqlx::query(sqlx::AssertSqlSafe(format!(
                "ALTER TABLE memory_meta ADD COLUMN {column_sql}"
            )))
            .execute(&db.pool)
            .await;
        }
        Backend::Postgres => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "ALTER TABLE memory_meta ADD COLUMN IF NOT EXISTS {column_sql}"
            )))
            .execute(&db.pool)
            .await?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
struct EvidenceMetaRow {
    memory_id: i64,
    namespace: String,
    source_type: String,
    source_ref: Option<String>,
    parent_memory_id: Option<i64>,
    record_hash: Option<String>,
    evidence_root_id: Option<String>,
    derivation_depth: i64,
}

fn root_for_meta(row: &EvidenceMetaRow) -> String {
    // Legacy rows can predate record_hash. The memory id is then the durable,
    // backend-independent source reference; its hash is only a compatibility
    // fallback for already-stored records, never the normal write path.
    let legacy_ref = format!("legacy-memory:{}", row.memory_id);
    let source_ref = row.source_ref.as_deref().unwrap_or(&legacy_ref);
    let legacy_hash = sha256_hex(format!("ironmem:legacy-record:{}", row.memory_id).as_bytes());
    evidence_root_id(
        &row.namespace,
        &row.source_type,
        Some(source_ref),
        row.record_hash.as_deref().unwrap_or(&legacy_hash),
    )
}

async fn load_evidence_meta(db: &Database, memory_id: i64) -> Result<Option<EvidenceMetaRow>> {
    let row = sqlx::query(
        "SELECT memory_id, namespace, source_type, source_ref, parent_memory_id, record_hash,
                evidence_root_id, derivation_depth
         FROM memory_meta WHERE memory_id = $1",
    )
    .bind(memory_id)
    .fetch_optional(&db.pool)
    .await?;
    Ok(row.map(|row| EvidenceMetaRow {
        memory_id: row.get("memory_id"),
        namespace: row
            .try_get::<Option<String>, _>("namespace")
            .ok()
            .flatten()
            .unwrap_or_else(|| DEFAULT_NAMESPACE.to_string()),
        source_type: row
            .try_get::<Option<String>, _>("source_type")
            .ok()
            .flatten()
            .unwrap_or_else(|| "derived".to_string()),
        source_ref: row
            .try_get::<Option<String>, _>("source_ref")
            .ok()
            .flatten(),
        parent_memory_id: row
            .try_get::<Option<i64>, _>("parent_memory_id")
            .ok()
            .flatten(),
        record_hash: row
            .try_get::<Option<String>, _>("record_hash")
            .ok()
            .flatten(),
        evidence_root_id: row
            .try_get::<Option<String>, _>("evidence_root_id")
            .ok()
            .flatten()
            .filter(|root| !root.is_empty()),
        derivation_depth: row.try_get::<i64, _>("derivation_depth").unwrap_or(0),
    }))
}

async fn persist_primary_evidence_root(
    db: &Database,
    memory_id: i64,
    evidence_root: &str,
    derivation_depth: i64,
    created_at: i64,
) -> Result<()> {
    sqlx::query(
        "UPDATE memory_meta
         SET evidence_root_id = $1, derivation_depth = $2
         WHERE memory_id = $3",
    )
    .bind(evidence_root)
    .bind(derivation_depth)
    .bind(memory_id)
    .execute(&db.pool)
    .await?;
    sqlx::query("DELETE FROM memory_evidence_roots WHERE memory_id = $1 AND role = 'primary'")
        .bind(memory_id)
        .execute(&db.pool)
        .await?;
    sqlx::query(
        "INSERT INTO memory_evidence_roots(memory_id, evidence_root_id, role, created_at)
         VALUES($1, $2, 'primary', $3)
         ON CONFLICT(memory_id, evidence_root_id) DO UPDATE SET role = 'primary'",
    )
    .bind(memory_id)
    .bind(evidence_root)
    .bind(created_at)
    .execute(&db.pool)
    .await?;
    Ok(())
}

async fn resolve_missing_evidence_root(
    db: &Database,
    start_memory_id: i64,
    report: &mut EvidenceRootMigrationReport,
) -> Result<bool> {
    let mut chain = Vec::new();
    let mut seen = HashSet::new();
    let mut cursor = start_memory_id;

    let (root, mut depth) = loop {
        if !seen.insert(cursor) {
            let mut cycle: Vec<i64> = chain
                .iter()
                .map(|row: &EvidenceMetaRow| row.memory_id)
                .skip_while(|id| *id != cursor)
                .collect();
            if cycle.is_empty() {
                cycle.push(cursor);
            }
            cycle.sort_unstable();
            cycle.dedup();
            report.cycle_memory_ids = cycle;
            return Ok(false);
        }

        let Some(row) = load_evidence_meta(db, cursor).await? else {
            let Some(anchor) = chain.pop() else {
                anyhow::bail!("memory_meta row disappeared during evidence backfill: {cursor}");
            };
            report.broken_parent_memory_ids.push(anchor.memory_id);
            let root = root_for_meta(&anchor);
            persist_primary_evidence_root(db, anchor.memory_id, &root, 0, Utc::now().timestamp())
                .await?;
            report.roots_backfilled += 1;
            report.new_roots += 1;
            break (root, 0_i64);
        };

        if let Some(root) = &row.evidence_root_id {
            // Older partial migrations may have populated memory_meta without
            // adding the normalized primary-root row. Repair that idempotently.
            persist_primary_evidence_root(
                db,
                row.memory_id,
                root,
                row.derivation_depth,
                Utc::now().timestamp(),
            )
            .await?;
            break (root.clone(), row.derivation_depth);
        }

        let parent = row.parent_memory_id;
        chain.push(row);
        match parent {
            Some(parent) => cursor = parent,
            None => {
                let anchor = chain.pop().expect("the just-pushed row is present");
                let root = root_for_meta(&anchor);
                persist_primary_evidence_root(
                    db,
                    anchor.memory_id,
                    &root,
                    0,
                    Utc::now().timestamp(),
                )
                .await?;
                report.roots_backfilled += 1;
                report.new_roots += 1;
                break (root, 0_i64);
            }
        }
    };

    while let Some(row) = chain.pop() {
        depth = depth.checked_add(1).ok_or_else(|| {
            anyhow::anyhow!("derivation depth overflow at memory {}", row.memory_id)
        })?;
        persist_primary_evidence_root(db, row.memory_id, &root, depth, Utc::now().timestamp())
            .await?;
        report.roots_backfilled += 1;
        report.inherited_roots += 1;
    }
    Ok(true)
}

async fn evidence_backfill_from_cursor(
    db: &Database,
    mut cursor: i64,
    report: &mut EvidenceRootMigrationReport,
    persist_progress: bool,
) -> Result<()> {
    loop {
        let rows = sqlx::query(
            "SELECT memory_id FROM memory_meta
             WHERE memory_id > $1 AND (evidence_root_id IS NULL OR evidence_root_id = '')
             ORDER BY memory_id ASC LIMIT $2",
        )
        .bind(cursor)
        .bind(EVIDENCE_ROOT_BACKFILL_BATCH)
        .fetch_all(&db.pool)
        .await?;
        if rows.is_empty() {
            break;
        }
        let ids: Vec<i64> = rows.into_iter().map(|row| row.get("memory_id")).collect();
        for memory_id in &ids {
            if !resolve_missing_evidence_root(db, *memory_id, report).await? {
                return Ok(());
            }
        }
        cursor = *ids.last().expect("non-empty evidence migration batch");
        report.last_memory_id = cursor;
        report.broken_parent_memory_ids.sort_unstable();
        report.broken_parent_memory_ids.dedup();
        if persist_progress {
            store_evidence_migration_state(db, "running", report).await?;
        }
    }
    Ok(())
}

async fn store_evidence_migration_state(
    db: &Database,
    status: &str,
    report: &EvidenceRootMigrationReport,
) -> Result<()> {
    let now = Utc::now().timestamp();
    let encoded = serde_json::to_string(report)?;
    sqlx::query(
        "INSERT INTO schema_migrations(migration_id, version, status, cursor, report, updated_at)
         VALUES($1, $2, $3, $4, $5, $6)
         ON CONFLICT(migration_id) DO UPDATE SET
            version = excluded.version,
            status = excluded.status,
            cursor = excluded.cursor,
            report = excluded.report,
            updated_at = excluded.updated_at",
    )
    .bind(EVIDENCE_ROOT_MIGRATION_ID)
    .bind(EVIDENCE_ROOT_MIGRATION_VERSION as i64)
    .bind(status)
    .bind(report.last_memory_id)
    .bind(encoded)
    .bind(now)
    .execute(&db.pool)
    .await?;
    Ok(())
}

async fn migrate_evidence_roots(db: &Database) -> Result<()> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            migration_id TEXT PRIMARY KEY,
            version BIGINT NOT NULL,
            status TEXT NOT NULL,
            cursor BIGINT NOT NULL DEFAULT 0,
            report TEXT NOT NULL,
            updated_at BIGINT NOT NULL
        )",
    )
    .execute(&db.pool)
    .await?;

    // The side tables use memory_meta as their relational parent on both
    // backends. Repair legacy databases before creating those foreign keys.
    let inserted = match db.backend {
        Backend::Sqlite => {
            sqlx::query(
                "INSERT INTO memory_meta(memory_id, importance, created_at)
             SELECT m.rowid, 0.5, CAST(m.created_at AS INTEGER) FROM memories m
             WHERE NOT EXISTS (
                SELECT 1 FROM memory_meta mm WHERE mm.memory_id = m.rowid
             ) ON CONFLICT(memory_id) DO NOTHING",
            )
            .execute(&db.pool)
            .await?
        }
        Backend::Postgres => {
            sqlx::query(
                "INSERT INTO memory_meta(memory_id, importance, created_at)
             SELECT m.id, 0.5, m.created_at FROM memories m
             WHERE NOT EXISTS (
                SELECT 1 FROM memory_meta mm WHERE mm.memory_id = m.id
             ) ON CONFLICT(memory_id) DO NOTHING",
            )
            .execute(&db.pool)
            .await?
        }
    };

    add_memory_meta_column(db, "evidence_root_id TEXT").await?;
    add_memory_meta_column(db, "derivation_depth BIGINT NOT NULL DEFAULT 0").await?;
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS memory_evidence_roots (
            memory_id BIGINT NOT NULL,
            evidence_root_id TEXT NOT NULL,
            role TEXT NOT NULL DEFAULT 'supporting',
            created_at BIGINT NOT NULL,
            PRIMARY KEY(memory_id, evidence_root_id),
            FOREIGN KEY(memory_id) REFERENCES memory_meta(memory_id) ON DELETE CASCADE
        )",
    )
    .execute(&db.pool)
    .await?;
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_memory_meta_evidence_root
         ON memory_meta(namespace, evidence_root_id)",
    )
    .execute(&db.pool)
    .await?;
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_memory_evidence_roots_root
         ON memory_evidence_roots(evidence_root_id, memory_id)",
    )
    .execute(&db.pool)
    .await?;
    sqlx::query(
        "INSERT INTO memory_evidence_roots(memory_id, evidence_root_id, role, created_at)
         SELECT mm.memory_id, mm.evidence_root_id, 'primary', mm.created_at
         FROM memory_meta mm
         WHERE mm.evidence_root_id IS NOT NULL AND mm.evidence_root_id <> ''
           AND NOT EXISTS (
                SELECT 1 FROM memory_evidence_roots mer
                WHERE mer.memory_id = mm.memory_id
                  AND mer.evidence_root_id = mm.evidence_root_id
           )
         ON CONFLICT(memory_id, evidence_root_id) DO NOTHING",
    )
    .execute(&db.pool)
    .await?;

    let prior = sqlx::query("SELECT status, report FROM schema_migrations WHERE migration_id = $1")
        .bind(EVIDENCE_ROOT_MIGRATION_ID)
        .fetch_optional(&db.pool)
        .await?;
    let prior_status = prior.as_ref().map(|row| row.get::<String, _>("status"));
    if prior_status.as_deref() == Some("complete") {
        let missing: i64 = sqlx::query(
            "SELECT COUNT(*) AS count FROM memory_meta
             WHERE evidence_root_id IS NULL OR evidence_root_id = ''",
        )
        .fetch_one(&db.pool)
        .await?
        .get("count");
        if missing == 0 {
            return Ok(());
        }
    }

    let mut report = prior
        .as_ref()
        .filter(|row| {
            matches!(
                row.get::<String, _>("status").as_str(),
                "running" | "complete"
            )
        })
        .and_then(|row| row.try_get::<String, _>("report").ok())
        .and_then(|value| serde_json::from_str(&value).ok())
        .unwrap_or_else(|| EvidenceRootMigrationReport {
            version: EVIDENCE_ROOT_MIGRATION_VERSION,
            ..Default::default()
        });
    if prior_status.as_deref() == Some("complete") {
        // A completed database can still receive a legacy/direct SQL row. Scan
        // from the beginning so an explicitly assigned lower id is repaired.
        report.last_memory_id = 0;
    }
    report.meta_rows_created += inserted.rows_affected() as usize;
    report.cycle_memory_ids.clear();
    store_evidence_migration_state(db, "running", &report).await?;
    evidence_backfill_from_cursor(db, report.last_memory_id, &mut report, true).await?;
    if !report.cycle_memory_ids.is_empty() {
        store_evidence_migration_state(db, "failed", &report).await?;
        anyhow::bail!(
            "evidence-root migration found a parent cycle; repair report stored for memories {:?}",
            report.cycle_memory_ids
        );
    }
    store_evidence_migration_state(db, "complete", &report).await?;
    Ok(())
}

async fn migrate_influence_policy(db: &Database) -> Result<()> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS memory_influence_policy (
            memory_id BIGINT PRIMARY KEY,
            version BIGINT NOT NULL DEFAULT 1,
            state TEXT NOT NULL DEFAULT 'eligible',
            allowed_task_types TEXT NOT NULL DEFAULT '[]',
            denied_task_types TEXT NOT NULL DEFAULT '[]',
            maximum_action_risk TEXT NOT NULL DEFAULT 'critical',
            requires_original_source BIGINT NOT NULL DEFAULT 0,
            requires_human_confirmation BIGINT NOT NULL DEFAULT 0,
            maximum_derivation_depth BIGINT,
            updated_by TEXT,
            updated_at BIGINT NOT NULL,
            FOREIGN KEY(memory_id) REFERENCES memory_meta(memory_id) ON DELETE CASCADE
        )",
    )
    .execute(&db.pool)
    .await?;
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_memory_influence_state
         ON memory_influence_policy(state, memory_id)",
    )
    .execute(&db.pool)
    .await?;
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS influence_replay_nonces (
            token_kind TEXT NOT NULL,
            issuer TEXT NOT NULL,
            nonce TEXT NOT NULL,
            request_id TEXT NOT NULL,
            expires_at BIGINT NOT NULL,
            consumed_at BIGINT NOT NULL,
            PRIMARY KEY(token_kind, issuer, nonce)
        )",
    )
    .execute(&db.pool)
    .await?;
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_influence_replay_expiry
         ON influence_replay_nonces(expires_at)",
    )
    .execute(&db.pool)
    .await?;
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS memory_influence_events (
            id TEXT PRIMARY KEY,
            decision_id TEXT NOT NULL UNIQUE,
            request_id TEXT NOT NULL,
            memory_id BIGINT NOT NULL,
            project TEXT NOT NULL,
            namespace TEXT NOT NULL,
            agent_id TEXT,
            purpose_authority TEXT NOT NULL,
            attestation_id TEXT,
            confirmation_receipt_id TEXT,
            task_type TEXT NOT NULL,
            intended_action_hash TEXT,
            action_risk TEXT NOT NULL,
            decision TEXT NOT NULL,
            reason_codes TEXT NOT NULL,
            policy_version BIGINT NOT NULL,
            evaluator_version TEXT NOT NULL,
            config_hash TEXT NOT NULL,
            purpose_hash TEXT NOT NULL,
            query_hash TEXT,
            memory_record_hash TEXT,
            created_at BIGINT NOT NULL
        )",
    )
    .execute(&db.pool)
    .await?;
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_influence_events_memory
         ON memory_influence_events(namespace, memory_id, created_at)",
    )
    .execute(&db.pool)
    .await?;

    let now = Utc::now().timestamp();
    let report = serde_json::json!({
        "version": INFLUENCE_POLICY_MIGRATION_VERSION,
        "default_policy": "implicit_permissive",
        "backfilled_rows": 0,
    });
    sqlx::query(
        "INSERT INTO schema_migrations(migration_id, version, status, cursor, report, updated_at)
         VALUES($1, $2, 'complete', 0, $3, $4)
         ON CONFLICT(migration_id) DO NOTHING",
    )
    .bind(INFLUENCE_POLICY_MIGRATION_ID)
    .bind(INFLUENCE_POLICY_MIGRATION_VERSION as i64)
    .bind(report.to_string())
    .bind(now)
    .execute(&db.pool)
    .await?;
    Ok(())
}

async fn migrate_contradictions(db: &Database) -> Result<()> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS contradiction_sets (
            id TEXT PRIMARY KEY,
            namespace TEXT NOT NULL,
            realm TEXT NOT NULL,
            project TEXT,
            claim_key TEXT NOT NULL,
            claim_schema_version BIGINT NOT NULL,
            cardinality TEXT NOT NULL,
            preferred_memory_id BIGINT,
            status TEXT NOT NULL DEFAULT 'unresolved',
            resolution_basis TEXT,
            resolved_by TEXT,
            version BIGINT NOT NULL DEFAULT 1,
            created_at BIGINT NOT NULL,
            updated_at BIGINT NOT NULL
        )",
    )
    .execute(&db.pool)
    .await?;
    sqlx::query(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_contradiction_claim
         ON contradiction_sets(namespace, realm, COALESCE(project, ''), claim_key)",
    )
    .execute(&db.pool)
    .await?;
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS contradiction_members (
            contradiction_set_id TEXT NOT NULL,
            memory_id BIGINT NOT NULL,
            stance TEXT NOT NULL DEFAULT 'competing',
            created_at BIGINT NOT NULL,
            PRIMARY KEY(contradiction_set_id, memory_id),
            FOREIGN KEY(contradiction_set_id) REFERENCES contradiction_sets(id) ON DELETE CASCADE,
            FOREIGN KEY(memory_id) REFERENCES memory_meta(memory_id) ON DELETE CASCADE
        )",
    )
    .execute(&db.pool)
    .await?;
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_contradiction_members_memory
         ON contradiction_members(memory_id, contradiction_set_id)",
    )
    .execute(&db.pool)
    .await?;
    Ok(())
}

/// SQLx defaults to prefer, which can silently downgrade remote connections.
/// Preserve explicit choices and local Unix socket/loopback development.
fn postgres_transport(raw: &str) -> Result<String> {
    let mut url =
        reqwest::Url::parse(raw).map_err(|_| anyhow::anyhow!("invalid PostgreSQL URL"))?;
    let mut hosts = vec![url.host_str().unwrap_or("").to_owned()];
    let mut explicit = false;
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "sslmode" | "ssl-mode" => {
                anyhow::ensure!(!explicit, "duplicate PostgreSQL TLS mode");
                explicit = true;
            }
            "host" | "hostaddr" => hosts.push(value.into_owned()),
            _ => {}
        }
    }
    let local = |h: &str| {
        h.eq_ignore_ascii_case("localhost")
            || h.starts_with('/')
            || h.trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    };
    if !explicit && !hosts.iter().all(|h| local(h)) {
        url.query_pairs_mut().append_pair("sslmode", "verify-full");
    }
    Ok(url.into())
}

impl Database {
    pub async fn new(url: &str) -> Result<Self> {
        register_sqlite_vec();
        sqlx::any::install_default_drivers();
        let (db_url, backend) =
            if url.starts_with("postgres://") || url.starts_with("postgresql://") {
                (postgres_transport(url)?, Backend::Postgres)
            } else if url.starts_with("sqlite://") {
                (url.to_string(), Backend::Sqlite)
            } else {
                let path = std::path::Path::new(url);
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                (sqlite_file_url(path), Backend::Sqlite)
            };
        let pool = AnyPoolOptions::new()
            .max_connections(5)
            .connect(&db_url)
            .await?;
        Ok(Self { pool, backend })
    }

    pub async fn migrate(&self) -> Result<()> {
        // Sessions table (works for both backends)
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS sessions (
                id          TEXT PRIMARY KEY,
                project     TEXT NOT NULL,
                started_at  BIGINT NOT NULL,
                ended_at    BIGINT,
                compressed  BIGINT NOT NULL DEFAULT 0
            )",
        )
        .execute(&self.pool)
        .await?;

        // Observations table (branched for auto-increment)
        match self.backend {
            Backend::Sqlite => {
                sqlx::query(
                    "CREATE TABLE IF NOT EXISTS observations (
                        id          INTEGER PRIMARY KEY AUTOINCREMENT,
                        session_id  TEXT NOT NULL REFERENCES sessions(id),
                        project     TEXT NOT NULL,
                        tool        TEXT NOT NULL,
                        input       TEXT,
                        output      TEXT,
                        created_at  INTEGER NOT NULL
                    )",
                )
                .execute(&self.pool)
                .await?;
            }
            Backend::Postgres => {
                sqlx::query(
                    "CREATE TABLE IF NOT EXISTS observations (
                        id          BIGSERIAL PRIMARY KEY,
                        session_id  TEXT NOT NULL REFERENCES sessions(id),
                        project     TEXT NOT NULL,
                        tool        TEXT NOT NULL,
                        input       TEXT,
                        output      TEXT,
                        created_at  BIGINT NOT NULL
                    )",
                )
                .execute(&self.pool)
                .await?;
            }
        }

        sqlx::query("CREATE INDEX IF NOT EXISTS idx_obs_session ON observations(session_id)")
            .execute(&self.pool)
            .await?;
        sqlx::query("CREATE INDEX IF NOT EXISTS idx_obs_project ON observations(project)")
            .execute(&self.pool)
            .await?;

        sqlx::query(
            "CREATE TABLE IF NOT EXISTS sweep_leases (
                session_id  TEXT PRIMARY KEY,
                owner       TEXT NOT NULL,
                acquired_at BIGINT NOT NULL,
                lease_until BIGINT NOT NULL
            )",
        )
        .execute(&self.pool)
        .await?;
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_sweep_leases_until
             ON sweep_leases(lease_until)",
        )
        .execute(&self.pool)
        .await?;

        match self.backend {
            Backend::Sqlite => {
                sqlx::query(
                    "CREATE TABLE IF NOT EXISTS sweep_events (
                        id                    INTEGER PRIMARY KEY AUTOINCREMENT,
                        session_id            TEXT,
                        project               TEXT NOT NULL,
                        action                TEXT NOT NULL,
                        dry_run               BIGINT NOT NULL DEFAULT 0,
                        status                TEXT NOT NULL,
                        reason                TEXT NOT NULL,
                        detail                TEXT,
                        subject_last_activity BIGINT,
                        created_at            BIGINT NOT NULL
                    )",
                )
                .execute(&self.pool)
                .await?;
            }
            Backend::Postgres => {
                sqlx::query(
                    "CREATE TABLE IF NOT EXISTS sweep_events (
                        id                    BIGSERIAL PRIMARY KEY,
                        session_id            TEXT,
                        project               TEXT NOT NULL,
                        action                TEXT NOT NULL,
                        dry_run               BIGINT NOT NULL DEFAULT 0,
                        status                TEXT NOT NULL,
                        reason                TEXT NOT NULL,
                        detail                TEXT,
                        subject_last_activity BIGINT,
                        created_at            BIGINT NOT NULL
                    )",
                )
                .execute(&self.pool)
                .await?;
            }
        }
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_sweep_events_session
             ON sweep_events(session_id, created_at)",
        )
        .execute(&self.pool)
        .await?;
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_sweep_events_project_action
             ON sweep_events(project, action, status, subject_last_activity)",
        )
        .execute(&self.pool)
        .await?;

        // CCR: lossless pointer to the verbatim full output (when the inline
        // `output` is only a truncated FTS preview). Additive + backward-
        // compatible — existing DBs gain the column on next migrate. SQLite has
        // no ADD COLUMN IF NOT EXISTS, so the duplicate-column error is ignored
        // on re-run; Postgres uses the native idempotent form.
        match self.backend {
            Backend::Sqlite => {
                let _ = sqlx::query("ALTER TABLE observations ADD COLUMN output_blob TEXT")
                    .execute(&self.pool)
                    .await;
            }
            Backend::Postgres => {
                sqlx::query("ALTER TABLE observations ADD COLUMN IF NOT EXISTS output_blob TEXT")
                    .execute(&self.pool)
                    .await?;
            }
        }

        sqlx::query("CREATE TABLE IF NOT EXISTS memory_identity_highwater(singleton BIGINT PRIMARY KEY,maximum BIGINT NOT NULL)").execute(&self.pool).await?;
        sqlx::query("INSERT INTO memory_identity_highwater(singleton,maximum) VALUES(1,0) ON CONFLICT(singleton) DO NOTHING").execute(&self.pool).await?;

        // Memories table (branched for FTS5 vs tsvector)
        match self.backend {
            Backend::Sqlite => {
                sqlx::query(
                    "CREATE VIRTUAL TABLE IF NOT EXISTS memories USING fts5(
                        project,
                        session_id,
                        summary,
                        tags,
                        created_at UNINDEXED,
                        tokenize='porter ascii'
                    )",
                )
                .execute(&self.pool)
                .await?;
            }
            Backend::Postgres => {
                sqlx::query(
                    "CREATE TABLE IF NOT EXISTS memories (
                        id              BIGSERIAL PRIMARY KEY,
                        project         TEXT NOT NULL,
                        session_id      TEXT NOT NULL,
                        summary         TEXT NOT NULL,
                        tags            TEXT,
                        created_at      BIGINT NOT NULL,
                        search_vector   TSVECTOR
                    )",
                )
                .execute(&self.pool)
                .await?;

                sqlx::query(
                    "CREATE INDEX IF NOT EXISTS idx_memories_search
                     ON memories USING GIN(search_vector)",
                )
                .execute(&self.pool)
                .await?;
            }
        }

        // ── Semantic retrieval: canonical embeddings + memory metadata ──
        let blob_type = match self.backend {
            Backend::Sqlite => "BLOB",
            Backend::Postgres => "BYTEA",
        };
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "CREATE TABLE IF NOT EXISTS embeddings (
                owner_type TEXT NOT NULL,
                owner_id   BIGINT NOT NULL,
                model      TEXT NOT NULL,
                dim        INTEGER NOT NULL,
                embedding  {blob_type} NOT NULL,
                created_at BIGINT NOT NULL,
                PRIMARY KEY (owner_type, owner_id, model)
            )"
        )))
        .execute(&self.pool)
        .await?;
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_embeddings_owner ON embeddings(owner_type, owner_id)",
        )
        .execute(&self.pool)
        .await?;
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS memory_meta (
                memory_id  BIGINT NOT NULL PRIMARY KEY,
                importance REAL NOT NULL DEFAULT 0.5,
                created_at BIGINT NOT NULL
            )",
        )
        .execute(&self.pool)
        .await?;

        // ── CCR: content-addressed reversible blob store ──
        // Tool outputs / session transcripts are stored whole, deduplicated by
        // the sha256 of their ORIGINAL bytes, and compressed by a byte-exact
        // reversible codec. `refcount` tracks live references for GC (Chunk 3).
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "CREATE TABLE IF NOT EXISTS blobs (
                hash         TEXT PRIMARY KEY,
                content_type TEXT NOT NULL,
                codec        TEXT NOT NULL,
                orig_len     BIGINT NOT NULL,
                comp_len     BIGINT NOT NULL,
                data         {blob_type} NOT NULL,
                refcount     BIGINT NOT NULL DEFAULT 0,
                created_at   BIGINT NOT NULL
            )"
        )))
        .execute(&self.pool)
        .await?;

        // CCR: content-addressed dictionaries for per-content-type codecs. Each
        // blob records which dict compressed it (blobs.dict_hash) so dicts can be
        // (re)trained freely without ever breaking an existing blob's round-trip.
        match self.backend {
            Backend::Sqlite => {
                let _ = sqlx::query("ALTER TABLE blobs ADD COLUMN dict_hash TEXT")
                    .execute(&self.pool)
                    .await;
            }
            Backend::Postgres => {
                sqlx::query("ALTER TABLE blobs ADD COLUMN IF NOT EXISTS dict_hash TEXT")
                    .execute(&self.pool)
                    .await?;
            }
        }
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "CREATE TABLE IF NOT EXISTS ccr_dicts (
                hash         TEXT PRIMARY KEY,
                content_type TEXT NOT NULL,
                data         {blob_type} NOT NULL,
                created_at   BIGINT NOT NULL
            )"
        )))
        .execute(&self.pool)
        .await?;

        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE TABLE IF NOT EXISTS ccr_chunks(hash TEXT PRIMARY KEY, data {blob_type} NOT NULL)")))
            .execute(&self.pool).await?;
        sqlx::query("CREATE TABLE IF NOT EXISTS ccr_object_chunks(object_hash TEXT NOT NULL REFERENCES blobs(hash) ON DELETE CASCADE, chunk_hash TEXT NOT NULL REFERENCES ccr_chunks(hash), PRIMARY KEY(object_hash,chunk_hash))")
            .execute(&self.pool).await?;
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_ccr_chunk_owners ON ccr_object_chunks(chunk_hash)",
        )
        .execute(&self.pool)
        .await?;

        // CCR: link a memory to the verbatim pre-LLM session transcript blob
        // behind its lossy summary. Additive + backward-compatible.
        match self.backend {
            Backend::Sqlite => {
                let _ = sqlx::query("ALTER TABLE memory_meta ADD COLUMN session_blob TEXT")
                    .execute(&self.pool)
                    .await;
            }
            Backend::Postgres => {
                sqlx::query("ALTER TABLE memory_meta ADD COLUMN IF NOT EXISTS session_blob TEXT")
                    .execute(&self.pool)
                    .await?;
            }
        }

        // Supermemory model: scope (project|user) + kind (typed) on memory_meta.
        // Additive with constant non-null defaults, so every existing row reads
        // back as a project-scoped session memory — legacy behavior unchanged.
        // SQLite has no ADD COLUMN IF NOT EXISTS, so the duplicate-column error
        // on re-run is ignored; Postgres uses the native idempotent form.
        match self.backend {
            Backend::Sqlite => {
                let _ = sqlx::query(
                    "ALTER TABLE memory_meta ADD COLUMN scope TEXT NOT NULL DEFAULT 'project'",
                )
                .execute(&self.pool)
                .await;
                let _ = sqlx::query(
                    "ALTER TABLE memory_meta ADD COLUMN kind TEXT NOT NULL DEFAULT 'session'",
                )
                .execute(&self.pool)
                .await;
            }
            Backend::Postgres => {
                sqlx::query(
                    "ALTER TABLE memory_meta ADD COLUMN IF NOT EXISTS scope TEXT NOT NULL DEFAULT 'project'",
                )
                .execute(&self.pool)
                .await?;
                sqlx::query(
                    "ALTER TABLE memory_meta ADD COLUMN IF NOT EXISTS kind TEXT NOT NULL DEFAULT 'session'",
                )
                .execute(&self.pool)
                .await?;
            }
        }

        // Temporal tag: the event time a memory describes (a date/range stated in
        // the session), distinct from created_at (wall-clock write time). Nullable
        // and additive — undated memories read back as None and the time-aware
        // retrieval boost simply skips them.
        match self.backend {
            Backend::Sqlite => {
                let _ = sqlx::query("ALTER TABLE memory_meta ADD COLUMN event_time TEXT")
                    .execute(&self.pool)
                    .await;
            }
            Backend::Postgres => {
                sqlx::query("ALTER TABLE memory_meta ADD COLUMN IF NOT EXISTS event_time TEXT")
                    .execute(&self.pool)
                    .await?;
            }
        }

        // Governance-ready memory: IronMem remains independent of any external
        // control plane by storing provenance, namespace, classification/consent,
        // residency/retention, tombstone, and record-integrity metadata itself.
        add_memory_meta_column(self, "namespace TEXT NOT NULL DEFAULT 'local'").await?;
        add_memory_meta_column(self, "source_type TEXT NOT NULL DEFAULT 'derived'").await?;
        add_memory_meta_column(self, "trust_tier TEXT NOT NULL DEFAULT 'medium'").await?;
        add_memory_meta_column(self, "writer_identity TEXT").await?;
        add_memory_meta_column(self, "source_ref TEXT").await?;
        add_memory_meta_column(self, "parent_memory_id BIGINT").await?;
        add_memory_meta_column(self, "classification TEXT NOT NULL DEFAULT 'internal'").await?;
        add_memory_meta_column(self, "consent_state TEXT").await?;
        add_memory_meta_column(self, "residency TEXT").await?;
        add_memory_meta_column(self, "retention_policy_id TEXT").await?;
        add_memory_meta_column(self, "expires_at BIGINT").await?;
        add_memory_meta_column(self, "legal_hold BIGINT NOT NULL DEFAULT 0").await?;
        add_memory_meta_column(self, "record_hash TEXT").await?;
        add_memory_meta_column(self, "tombstoned_at BIGINT").await?;
        add_memory_meta_column(self, "tombstone_reason TEXT").await?;
        // Temporal trust trajectory (paper Finding 4 + governance): trust is a
        // signal earned over time, not a static scalar. first_seen = when the
        // memory entered the store; last_validated = last receipt-confirmed
        // reference; ref_count = number of confirmed references. Additive — legacy
        // rows read back as ref_count 0 / NULL timestamps ("untouched").
        add_memory_meta_column(self, "trust_first_seen_at BIGINT").await?;
        add_memory_meta_column(self, "trust_last_validated_at BIGINT").await?;
        add_memory_meta_column(self, "trust_ref_count BIGINT NOT NULL DEFAULT 0").await?;
        // Maturity tier (Context-Tree analog): draft → stable → core, promoted by
        // the dream sweep as a memory earns references. NULL reads as 'draft'.
        add_memory_meta_column(self, "maturity TEXT").await?;
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_memory_meta_namespace
             ON memory_meta(namespace, memory_id)",
        )
        .execute(&self.pool)
        .await?;
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_memory_meta_retention
             ON memory_meta(retention_policy_id)",
        )
        .execute(&self.pool)
        .await?;

        // Governed influence phase 1: give every live memory an independent
        // evidence root and derivation depth. The migration owns its durable
        // cursor/report and remains restart-safe on large legacy databases.
        migrate_evidence_roots(self).await?;

        // Governed influence phase 2: policies are sparse. Memories without an
        // explicit row read as version-1 permissive policy, so migration changes
        // neither retrieval scores nor legacy behavior.
        migrate_influence_policy(self).await?;
        migrate_contradictions(self).await?;

        match self.backend {
            Backend::Sqlite => {
                sqlx::query(
                    "CREATE TABLE IF NOT EXISTS memory_ledger (
                        id          INTEGER PRIMARY KEY AUTOINCREMENT,
                        namespace   TEXT NOT NULL,
                        memory_id   BIGINT,
                        op_type     TEXT NOT NULL,
                        actor       TEXT,
                        prev_hash   TEXT,
                        entry_hash  TEXT NOT NULL UNIQUE,
                        payload     TEXT NOT NULL,
                        created_at  BIGINT NOT NULL
                    )",
                )
                .execute(&self.pool)
                .await?;
            }
            Backend::Postgres => {
                sqlx::query(
                    "CREATE TABLE IF NOT EXISTS memory_ledger (
                        id          BIGSERIAL PRIMARY KEY,
                        namespace   TEXT NOT NULL,
                        memory_id   BIGINT,
                        op_type     TEXT NOT NULL,
                        actor       TEXT,
                        prev_hash   TEXT,
                        entry_hash  TEXT NOT NULL UNIQUE,
                        payload     TEXT NOT NULL,
                        created_at  BIGINT NOT NULL
                    )",
                )
                .execute(&self.pool)
                .await?;
            }
        }
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_memory_ledger_namespace
             ON memory_ledger(namespace, id)",
        )
        .execute(&self.pool)
        .await?;
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_memory_ledger_memory
             ON memory_ledger(memory_id, id)",
        )
        .execute(&self.pool)
        .await?;
        crate::recovery::migrate(self).await?;
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS memory_ledger_epochs (
                namespace          TEXT NOT NULL,
                epoch              BIGINT NOT NULL,
                start_entry_id     BIGINT NOT NULL,
                start_entry_hash   TEXT NOT NULL UNIQUE,
                evidence_sha256    TEXT NOT NULL,
                prior_entry_count  BIGINT NOT NULL,
                created_at         BIGINT NOT NULL,
                PRIMARY KEY(namespace, epoch)
            )",
        )
        .execute(&self.pool)
        .await?;

        // Entity inverted index: one row per (memory, normalized proper-noun
        // token), so name-anchored questions resolve by direct lookup even when a
        // memory ranks low on keyword/vector. Additive — empty for legacy data.
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS memory_entities (
                memory_id BIGINT NOT NULL,
                entity    TEXT NOT NULL
            )",
        )
        .execute(&self.pool)
        .await?;
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_memory_entities_entity ON memory_entities(entity)",
        )
        .execute(&self.pool)
        .await?;

        // Temporal graph lite: structured edges derived from memories/facts.
        // Edges are append-only provenance records; reconciliation marks stale
        // rows via superseded_by / superseded_reason instead of deleting history.
        match self.backend {
            Backend::Sqlite => {
                sqlx::query(
                    "CREATE TABLE IF NOT EXISTS memory_edges (
                        id                 INTEGER PRIMARY KEY AUTOINCREMENT,
                        project            TEXT NOT NULL,
                        memory_id          BIGINT NOT NULL,
                        source             TEXT NOT NULL,
                        source_norm        TEXT NOT NULL,
                        relation           TEXT NOT NULL,
                        relation_norm      TEXT NOT NULL,
                        target             TEXT NOT NULL,
                        target_norm        TEXT NOT NULL,
                        valid_from         TEXT,
                        valid_until        TEXT,
                        observed_at        BIGINT NOT NULL,
                        confidence         REAL NOT NULL DEFAULT 0.5,
                        superseded_by      BIGINT,
                        superseded_reason  TEXT,
                        created_at         BIGINT NOT NULL
                    )",
                )
                .execute(&self.pool)
                .await?;
            }
            Backend::Postgres => {
                sqlx::query(
                    "CREATE TABLE IF NOT EXISTS memory_edges (
                        id                 BIGSERIAL PRIMARY KEY,
                        project            TEXT NOT NULL,
                        memory_id          BIGINT NOT NULL,
                        source             TEXT NOT NULL,
                        source_norm        TEXT NOT NULL,
                        relation           TEXT NOT NULL,
                        relation_norm      TEXT NOT NULL,
                        target             TEXT NOT NULL,
                        target_norm        TEXT NOT NULL,
                        valid_from         TEXT,
                        valid_until        TEXT,
                        observed_at        BIGINT NOT NULL,
                        confidence         DOUBLE PRECISION NOT NULL DEFAULT 0.5,
                        superseded_by      BIGINT,
                        superseded_reason  TEXT,
                        created_at         BIGINT NOT NULL
                    )",
                )
                .execute(&self.pool)
                .await?;
            }
        }
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_memory_edges_source ON memory_edges(project, source_norm, relation_norm)",
        )
        .execute(&self.pool)
        .await?;
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_memory_edges_target ON memory_edges(project, target_norm)",
        )
        .execute(&self.pool)
        .await?;
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_memory_edges_memory ON memory_edges(memory_id)",
        )
        .execute(&self.pool)
        .await?;

        // Working-memory skim layer: durable, model-agnostic chunk maps over
        // compressed memories and their CCR-backed originals. Agents can scan
        // these cheaply, then expand a chunk_id only when exact evidence is
        // needed.
        match self.backend {
            Backend::Sqlite => {
                sqlx::query(
                    "CREATE TABLE IF NOT EXISTS memory_chunks (
                        id             INTEGER PRIMARY KEY AUTOINCREMENT,
                        chunk_id       TEXT NOT NULL UNIQUE,
                        project        TEXT NOT NULL,
                        memory_id      BIGINT NOT NULL,
                        session_id     TEXT NOT NULL,
                        ordinal        BIGINT NOT NULL,
                        density        TEXT NOT NULL,
                        kind           TEXT NOT NULL,
                        title          TEXT NOT NULL,
                        summary        TEXT NOT NULL,
                        source_hash    TEXT,
                        source_start   BIGINT,
                        source_end     BIGINT,
                        token_estimate BIGINT NOT NULL,
                        created_at     BIGINT NOT NULL
                    )",
                )
                .execute(&self.pool)
                .await?;
            }
            Backend::Postgres => {
                sqlx::query(
                    "CREATE TABLE IF NOT EXISTS memory_chunks (
                        id             BIGSERIAL PRIMARY KEY,
                        chunk_id       TEXT NOT NULL UNIQUE,
                        project        TEXT NOT NULL,
                        memory_id      BIGINT NOT NULL,
                        session_id     TEXT NOT NULL,
                        ordinal        BIGINT NOT NULL,
                        density        TEXT NOT NULL,
                        kind           TEXT NOT NULL,
                        title          TEXT NOT NULL,
                        summary        TEXT NOT NULL,
                        source_hash    TEXT,
                        source_start   BIGINT,
                        source_end     BIGINT,
                        token_estimate BIGINT NOT NULL,
                        created_at     BIGINT NOT NULL
                    )",
                )
                .execute(&self.pool)
                .await?;
            }
        }
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_memory_chunks_project
             ON memory_chunks(project, created_at DESC)",
        )
        .execute(&self.pool)
        .await?;
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_memory_chunks_memory
             ON memory_chunks(memory_id, ordinal)",
        )
        .execute(&self.pool)
        .await?;

        // Closed-loop retrieval quality: record what was injected and whether
        // later behavior indicated that memory helped or hurt.
        match self.backend {
            Backend::Sqlite => {
                sqlx::query(
                    "CREATE TABLE IF NOT EXISTS injection_events (
                        id          INTEGER PRIMARY KEY AUTOINCREMENT,
                        project     TEXT NOT NULL,
                        session_id  TEXT,
                        memory_id   BIGINT NOT NULL,
                        rank        BIGINT NOT NULL,
                        query       TEXT,
                        created_at  BIGINT NOT NULL
                    )",
                )
                .execute(&self.pool)
                .await?;
            }
            Backend::Postgres => {
                sqlx::query(
                    "CREATE TABLE IF NOT EXISTS injection_events (
                        id          BIGSERIAL PRIMARY KEY,
                        project     TEXT NOT NULL,
                        session_id  TEXT,
                        memory_id   BIGINT NOT NULL,
                        rank        BIGINT NOT NULL,
                        query       TEXT,
                        created_at  BIGINT NOT NULL
                    )",
                )
                .execute(&self.pool)
                .await?;
            }
        }
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_injection_events_memory
             ON injection_events(memory_id, created_at DESC)",
        )
        .execute(&self.pool)
        .await?;
        match self.backend {
            Backend::Sqlite => {
                sqlx::query(
                    "CREATE TABLE IF NOT EXISTS memory_feedback (
                        id          INTEGER PRIMARY KEY AUTOINCREMENT,
                        memory_id   BIGINT NOT NULL,
                        project     TEXT NOT NULL,
                        signal      TEXT NOT NULL,
                        weight      DOUBLE PRECISION NOT NULL,
                        detail      TEXT,
                        created_at  BIGINT NOT NULL
                    )",
                )
                .execute(&self.pool)
                .await?;
            }
            Backend::Postgres => {
                sqlx::query(
                    "CREATE TABLE IF NOT EXISTS memory_feedback (
                        id          BIGSERIAL PRIMARY KEY,
                        memory_id   BIGINT NOT NULL,
                        project     TEXT NOT NULL,
                        signal      TEXT NOT NULL,
                        weight      DOUBLE PRECISION NOT NULL,
                        detail      TEXT,
                        created_at  BIGINT NOT NULL
                    )",
                )
                .execute(&self.pool)
                .await?;
            }
        }
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_memory_feedback_memory
             ON memory_feedback(memory_id, created_at DESC)",
        )
        .execute(&self.pool)
        .await?;

        // AST-bound memory anchors. v1 ships a real tree-sitter Rust parser and
        // stores language-tagged symbol hashes so more grammars can be added
        // without changing the database contract.
        match self.backend {
            Backend::Sqlite => {
                sqlx::query(
                    "CREATE TABLE IF NOT EXISTS code_anchors (
                        id           INTEGER PRIMARY KEY AUTOINCREMENT,
                        project      TEXT NOT NULL,
                        memory_id    BIGINT NOT NULL,
                        path         TEXT NOT NULL,
                        language     TEXT NOT NULL,
                        symbol_kind  TEXT NOT NULL,
                        symbol_name  TEXT NOT NULL,
                        ast_hash     TEXT NOT NULL,
                        context_hash TEXT NOT NULL,
                        start_byte   BIGINT NOT NULL,
                        end_byte     BIGINT NOT NULL,
                        created_at   BIGINT NOT NULL,
                        updated_at   BIGINT NOT NULL
                    )",
                )
                .execute(&self.pool)
                .await?;
            }
            Backend::Postgres => {
                sqlx::query(
                    "CREATE TABLE IF NOT EXISTS code_anchors (
                        id           BIGSERIAL PRIMARY KEY,
                        project      TEXT NOT NULL,
                        memory_id    BIGINT NOT NULL,
                        path         TEXT NOT NULL,
                        language     TEXT NOT NULL,
                        symbol_kind  TEXT NOT NULL,
                        symbol_name  TEXT NOT NULL,
                        ast_hash     TEXT NOT NULL,
                        context_hash TEXT NOT NULL,
                        start_byte   BIGINT NOT NULL,
                        end_byte     BIGINT NOT NULL,
                        created_at   BIGINT NOT NULL,
                        updated_at   BIGINT NOT NULL
                    )",
                )
                .execute(&self.pool)
                .await?;
            }
        }
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_code_anchors_lookup
             ON code_anchors(project, language, symbol_name, ast_hash)",
        )
        .execute(&self.pool)
        .await?;
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_code_anchors_memory
             ON code_anchors(memory_id)",
        )
        .execute(&self.pool)
        .await?;

        match self.backend {
            Backend::Sqlite => {
                sqlx::query(
                    "CREATE TABLE IF NOT EXISTS reflection_proposals (
                        id                INTEGER PRIMARY KEY AUTOINCREMENT,
                        project           TEXT NOT NULL,
                        kind              TEXT NOT NULL,
                        source_memory_ids TEXT NOT NULL,
                        proposed_summary  TEXT NOT NULL,
                        status            TEXT NOT NULL,
                        created_at        BIGINT NOT NULL,
                        applied_at        BIGINT
                    )",
                )
                .execute(&self.pool)
                .await?;
            }
            Backend::Postgres => {
                sqlx::query(
                    "CREATE TABLE IF NOT EXISTS reflection_proposals (
                        id                BIGSERIAL PRIMARY KEY,
                        project           TEXT NOT NULL,
                        kind              TEXT NOT NULL,
                        source_memory_ids TEXT NOT NULL,
                        proposed_summary  TEXT NOT NULL,
                        status            TEXT NOT NULL,
                        created_at        BIGINT NOT NULL,
                        applied_at        BIGINT
                    )",
                )
                .execute(&self.pool)
                .await?;
            }
        }
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_reflection_proposals_project
             ON reflection_proposals(project, status, created_at DESC)",
        )
        .execute(&self.pool)
        .await?;

        sqlx::query(
            "CREATE TABLE IF NOT EXISTS brain_snapshots (
                id           TEXT PRIMARY KEY,
                label        TEXT,
                project      TEXT,
                memory_count BIGINT NOT NULL,
                edge_count   BIGINT NOT NULL,
                blob_hash    TEXT NOT NULL,
                created_at   BIGINT NOT NULL
            )",
        )
        .execute(&self.pool)
        .await?;

        sqlx::query("CREATE TABLE IF NOT EXISTS checkpoint_audit_evidence(project TEXT NOT NULL,evidence_hash TEXT NOT NULL,data TEXT NOT NULL,PRIMARY KEY(project,evidence_hash))").execute(&self.pool).await?;
        sqlx::query("CREATE TABLE IF NOT EXISTS checkpoint_objects(hash TEXT PRIMARY KEY REFERENCES blobs(hash) ON DELETE CASCADE)").execute(&self.pool).await?;
        sqlx::query("INSERT INTO checkpoint_objects(hash) SELECT blob_hash FROM brain_snapshots WHERE EXISTS(SELECT 1 FROM blobs WHERE hash=brain_snapshots.blob_hash) ON CONFLICT(hash) DO NOTHING").execute(&self.pool).await?;
        sqlx::query("CREATE TABLE IF NOT EXISTS checkpoint_heads(project TEXT PRIMARY KEY,blob_hash TEXT NOT NULL REFERENCES blobs(hash))").execute(&self.pool).await?;
        sqlx::query("CREATE TABLE IF NOT EXISTS checkpoint_dependencies(child_hash TEXT NOT NULL REFERENCES blobs(hash) ON DELETE CASCADE,parent_hash TEXT NOT NULL REFERENCES blobs(hash),PRIMARY KEY(child_hash,parent_hash))").execute(&self.pool).await?;
        sqlx::query("CREATE INDEX IF NOT EXISTS idx_checkpoint_parent ON checkpoint_dependencies(parent_hash)").execute(&self.pool).await?;
        sqlx::query("CREATE TABLE IF NOT EXISTS checkpoint_restore_events(id TEXT PRIMARY KEY,snapshot_id TEXT NOT NULL,project TEXT NOT NULL,state_hash TEXT NOT NULL,created_at BIGINT NOT NULL)").execute(&self.pool).await?;

        sqlx::query(
            "CREATE TABLE IF NOT EXISTS sync_events (
                event_id   TEXT PRIMARY KEY,
                node_id    TEXT NOT NULL,
                project    TEXT,
                lamport    BIGINT NOT NULL,
                op_type    TEXT NOT NULL,
                payload    TEXT NOT NULL,
                created_at BIGINT NOT NULL,
                applied_at BIGINT
            )",
        )
        .execute(&self.pool)
        .await?;
        match self.backend {
            Backend::Sqlite => {
                let _ = sqlx::query("ALTER TABLE sync_events ADD COLUMN payload_hash TEXT")
                    .execute(&self.pool)
                    .await;
                let _ = sqlx::query("ALTER TABLE sync_events ADD COLUMN prev_hash TEXT")
                    .execute(&self.pool)
                    .await;
                let _ = sqlx::query("ALTER TABLE sync_events ADD COLUMN event_hash TEXT")
                    .execute(&self.pool)
                    .await;
                let _ = sqlx::query("ALTER TABLE sync_events ADD COLUMN signer TEXT")
                    .execute(&self.pool)
                    .await;
            }
            Backend::Postgres => {
                sqlx::query("ALTER TABLE sync_events ADD COLUMN IF NOT EXISTS payload_hash TEXT")
                    .execute(&self.pool)
                    .await?;
                sqlx::query("ALTER TABLE sync_events ADD COLUMN IF NOT EXISTS prev_hash TEXT")
                    .execute(&self.pool)
                    .await?;
                sqlx::query("ALTER TABLE sync_events ADD COLUMN IF NOT EXISTS event_hash TEXT")
                    .execute(&self.pool)
                    .await?;
                sqlx::query("ALTER TABLE sync_events ADD COLUMN IF NOT EXISTS signer TEXT")
                    .execute(&self.pool)
                    .await?;
            }
        }
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_sync_events_order
             ON sync_events(project, lamport, created_at)",
        )
        .execute(&self.pool)
        .await?;

        crate::access::migrate(self).await?;
        crate::assertions::migrate(self).await?;

        Ok(())
    }

    /// Lazily create the per-backend ANN structure sized for `dim`.
    /// SQLite: a `vec0` virtual table. Postgres: pgvector table + HNSW index.
    pub async fn ensure_ann(&self, dim: usize) -> Result<()> {
        match self.backend {
            Backend::Sqlite => {
                sqlx::query(sqlx::AssertSqlSafe(format!(
                    "CREATE VIRTUAL TABLE IF NOT EXISTS vec_memories USING vec0(memory_id INTEGER PRIMARY KEY, embedding float[{dim}] distance_metric=cosine)"
                )))
                .execute(&self.pool)
                .await?;
            }
            Backend::Postgres => {
                // .ok(): degrade to brute-force if the server lacks pgvector / privileges.
                sqlx::query("CREATE EXTENSION IF NOT EXISTS vector")
                    .execute(&self.pool)
                    .await
                    .ok();
                sqlx::query(sqlx::AssertSqlSafe(format!(
                    "CREATE TABLE IF NOT EXISTS memory_embeddings (memory_id BIGINT PRIMARY KEY, embedding vector({dim}))"
                )))
                .execute(&self.pool)
                .await?;
                sqlx::query(
                    "CREATE INDEX IF NOT EXISTS idx_memory_embeddings_hnsw ON memory_embeddings USING hnsw (embedding vector_cosine_ops)",
                )
                .execute(&self.pool)
                .await
                .ok();
            }
        }
        Ok(())
    }

    /// Drop ANN structures (used by `embed --force` on a dim change).
    pub async fn drop_ann(&self) -> Result<()> {
        let q = match self.backend {
            Backend::Sqlite => "DROP TABLE IF EXISTS vec_memories",
            Backend::Postgres => "DROP TABLE IF EXISTS memory_embeddings",
        };
        sqlx::query(q).execute(&self.pool).await?;
        Ok(())
    }
}

/// Register the sqlite-vec extension so every new SQLite connection gets the
/// `vec0` virtual table. Must run before any pool connection is opened.
/// Registered once; safe to call repeatedly.
// FFI: transmute a bare fn pointer to sqlite's entry-point signature. The
// explicit annotation would hard-code platform-specific c_char/c_int widths,
// so we allow the lint here rather than pin those types.
#[allow(clippy::missing_transmute_annotations)]
fn register_sqlite_vec() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    // SAFETY: sqlite-vec exports the SQLite extension entry point with C ABI.
    // Its symbol is statically linked for the lifetime of every connection.
    // SQLite supplies the callback arguments, including its API table.
    ONCE.call_once(|| unsafe {
        libsqlite3_sys::sqlite3_auto_extension(Some(std::mem::transmute(
            sqlite_vec::sqlite3_vec_init as *const (),
        )));
    });
}

pub(crate) fn sqlite_file_url(path: &std::path::Path) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");

    if normalized.len() >= 2 && normalized.as_bytes()[1] == b':' {
        format!("sqlite:///{}?mode=rwc", normalized)
    } else {
        format!("sqlite://{}?mode=rwc", normalized)
    }
}

// Sessions

pub async fn create_session(db: &Database, project: &str) -> Result<String> {
    let id = uuid::Uuid::new_v4().to_string();
    let now = Utc::now().timestamp();
    sqlx::query("INSERT INTO sessions (id, project, started_at) VALUES ($1, $2, $3)")
        .bind(&id)
        .bind(project)
        .bind(now)
        .execute(&db.pool)
        .await?;
    Ok(id)
}

pub async fn end_session(db: &Database, session_id: &str) -> Result<()> {
    let now = Utc::now().timestamp();
    sqlx::query("UPDATE sessions SET ended_at = $1 WHERE id = $2")
        .bind(now)
        .bind(session_id)
        .execute(&db.pool)
        .await?;
    Ok(())
}

pub async fn end_session_if_open(db: &Database, session_id: &str) -> Result<bool> {
    let now = Utc::now().timestamp();
    let result =
        sqlx::query("UPDATE sessions SET ended_at = $1 WHERE id = $2 AND ended_at IS NULL")
            .bind(now)
            .bind(session_id)
            .execute(&db.pool)
            .await?;
    Ok(result.rows_affected() > 0)
}

pub async fn mark_compressed(db: &Database, session_id: &str) -> Result<()> {
    sqlx::query("UPDATE sessions SET compressed = 1 WHERE id = $1")
        .bind(session_id)
        .execute(&db.pool)
        .await?;
    Ok(())
}

pub async fn get_session(db: &Database, session_id: &str) -> Result<Option<Session>> {
    let row: Option<sqlx::any::AnyRow> = sqlx::query(
        "SELECT id, project, started_at, ended_at, compressed FROM sessions WHERE id = $1",
    )
    .bind(session_id)
    .fetch_optional(&db.pool)
    .await?;

    Ok(row.map(|r: sqlx::any::AnyRow| Session {
        id: r.get("id"),
        project: r.get("project"),
        started_at: r.get("started_at"),
        ended_at: r.try_get("ended_at").ok().flatten(),
        compressed: r.get::<i64, _>("compressed") != 0,
    }))
}

// Observations

pub async fn insert_observation(
    db: &Database,
    session_id: &str,
    project: &str,
    tool: &str,
    input: Option<&str>,
    output: Option<&str>,
    max_bytes: usize,
) -> Result<i64> {
    let now = Utc::now().timestamp();

    // Truncate output to max_bytes on a UTF-8 char boundary. A raw `&o[..n]`
    // slice panics when `n` lands inside a multibyte char — and under the
    // release profile's `panic="abort"` that takes the whole MCP server down.
    let truncated_output = output.map(|o| crate::strutil::safe_truncate(o, max_bytes));

    // CCR: when truncation would lose bytes, preserve the verbatim original in
    // the content-addressed blob store and keep only the short FTS preview
    // inline. Below the cap there is nothing to lose, so we skip the blob.
    let output_blob: Option<String> = match output {
        Some(o) if o.len() > max_bytes => {
            Some(crate::ccr::store_blob(db, o.as_bytes(), None).await?.hash)
        }
        _ => None,
    };

    let row: sqlx::any::AnyRow = sqlx::query(
        "INSERT INTO observations (session_id, project, tool, input, output, output_blob, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         RETURNING id",
    )
    .bind(session_id)
    .bind(project)
    .bind(tool)
    .bind(input)
    .bind(truncated_output.as_deref())
    .bind(output_blob.as_deref())
    .bind(now)
    .fetch_one(&db.pool)
    .await?;

    Ok(row.get("id"))
}

pub async fn get_observations_for_session(
    db: &Database,
    session_id: &str,
) -> Result<Vec<Observation>> {
    let rows: Vec<sqlx::any::AnyRow> = sqlx::query(
        "SELECT id, session_id, project, tool, input, output, created_at
         FROM observations WHERE session_id = $1 ORDER BY created_at ASC",
    )
    .bind(session_id)
    .fetch_all(&db.pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|r: sqlx::any::AnyRow| Observation {
            id: r.get("id"),
            session_id: r.get("session_id"),
            project: r.get("project"),
            tool: r.get("tool"),
            input: r.try_get("input").ok().flatten(),
            output: r.try_get("output").ok().flatten(),
            created_at: r.get("created_at"),
        })
        .collect())
}

pub async fn observation_count_for_session(db: &Database, session_id: &str) -> Result<i64> {
    let row: sqlx::any::AnyRow =
        sqlx::query("SELECT COUNT(*) as cnt FROM observations WHERE session_id = $1")
            .bind(session_id)
            .fetch_one(&db.pool)
            .await?;
    Ok(row.get("cnt"))
}

fn recall_sql(db: &Database, template: &'static str) -> sqlx::AssertSqlSafe<String> {
    let field = match db.backend {
        Backend::Sqlite => "memories.project",
        Backend::Postgres => "m.project",
    };
    sqlx::AssertSqlSafe(template.replace("/*ordinary*/", &crate::reliability::scope(field)))
}

pub async fn list_sweep_candidates(
    db: &Database,
    idle_before_ts: i64,
    min_observations: i64,
    limit: i64,
) -> Result<Vec<SweepCandidate>> {
    let ordinary = crate::reliability::scope("s.project");
    let rows: Vec<sqlx::any::AnyRow> = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT s.id AS session_id,
                s.project,
                s.started_at,
                s.ended_at,
                s.compressed,
                MAX(o.created_at) AS last_observation_at,
                COALESCE(MAX(o.created_at), s.ended_at, s.started_at) AS last_activity_at,
                COUNT(o.id) AS observation_count
         FROM sessions s
         LEFT JOIN observations o ON o.session_id = s.id
         WHERE {ordinary} AND s.compressed = 0
         GROUP BY s.id, s.project, s.started_at, s.ended_at, s.compressed
         HAVING COUNT(o.id) > 0
            AND (COUNT(o.id) >= $1
                 OR COALESCE(MAX(o.created_at), s.ended_at, s.started_at) <= $2)
         ORDER BY last_activity_at ASC, s.started_at ASC
         LIMIT $3"
    )))
    .bind(min_observations.max(0))
    .bind(idle_before_ts)
    .bind(limit.max(0))
    .fetch_all(&db.pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|r: sqlx::any::AnyRow| SweepCandidate {
            session_id: r.get("session_id"),
            project: r.get("project"),
            started_at: r.get("started_at"),
            ended_at: r.try_get("ended_at").ok().flatten(),
            last_observation_at: r.try_get("last_observation_at").ok().flatten(),
            last_activity_at: r.get("last_activity_at"),
            observation_count: r.get("observation_count"),
            compressed: r.get::<i64, _>("compressed") != 0,
        })
        .collect())
}

pub async fn try_acquire_sweep_lease(
    db: &Database,
    session_id: &str,
    owner: &str,
    lease_secs: i64,
) -> Result<bool> {
    let now = Utc::now().timestamp();
    sqlx::query("DELETE FROM sweep_leases WHERE session_id = $1 AND lease_until <= $2")
        .bind(session_id)
        .bind(now)
        .execute(&db.pool)
        .await?;

    let lease_until = now + lease_secs.max(1);
    let inserted = sqlx::query(
        "INSERT INTO sweep_leases(session_id, owner, acquired_at, lease_until)
         VALUES($1, $2, $3, $4)",
    )
    .bind(session_id)
    .bind(owner)
    .bind(now)
    .bind(lease_until)
    .execute(&db.pool)
    .await;

    match inserted {
        Ok(_) => Ok(true),
        Err(e) if is_unique_constraint_error(&e) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

pub async fn release_sweep_lease(db: &Database, session_id: &str, owner: &str) -> Result<()> {
    sqlx::query("DELETE FROM sweep_leases WHERE session_id = $1 AND owner = $2")
        .bind(session_id)
        .bind(owner)
        .execute(&db.pool)
        .await?;
    Ok(())
}

fn is_unique_constraint_error(e: &sqlx::Error) -> bool {
    let msg = e.to_string().to_ascii_lowercase();
    msg.contains("unique") || msg.contains("duplicate") || msg.contains("constraint")
}

pub async fn record_sweep_event(db: &Database, event: NewSweepEvent<'_>) -> Result<()> {
    let now = Utc::now().timestamp();
    sqlx::query(
        "INSERT INTO sweep_events(
            session_id, project, action, dry_run, status, reason, detail, subject_last_activity, created_at
         ) VALUES($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(event.session_id)
    .bind(event.project)
    .bind(event.action)
    .bind(if event.dry_run { 1_i64 } else { 0_i64 })
    .bind(event.status)
    .bind(event.reason)
    .bind(event.detail)
    .bind(event.subject_last_activity)
    .bind(now)
    .execute(&db.pool)
    .await?;
    Ok(())
}

#[cfg(test)]
pub async fn sweep_event_count(db: &Database) -> Result<i64> {
    let row: sqlx::any::AnyRow = sqlx::query("SELECT COUNT(*) AS cnt FROM sweep_events")
        .fetch_one(&db.pool)
        .await?;
    Ok(row.get("cnt"))
}

pub async fn list_dream_candidates(
    db: &Database,
    due_before_ts: i64,
    limit: i64,
) -> Result<Vec<DreamCandidate>> {
    let now = Utc::now().timestamp();
    let query_str = match db.backend {
        Backend::Sqlite => {
            "SELECT p.project, p.memory_count, p.last_activity
             FROM (
                SELECT memories.project AS project,
                       COUNT(*) AS memory_count,
                       MAX(COALESCE(s.ended_at, s.started_at, memories.created_at)) AS last_activity
                FROM memories
                LEFT JOIN sessions s ON s.id = memories.session_id
                LEFT JOIN memory_meta mm ON mm.memory_id = memories.rowid
                WHERE COALESCE(mm.namespace, 'local') = 'local'
                  AND /*ordinary*/ AND mm.tombstoned_at IS NULL
                  AND (mm.expires_at IS NULL OR mm.expires_at > $1)
                GROUP BY memories.project
             ) p
             WHERE p.last_activity <= $2
               AND NOT EXISTS (
                   SELECT 1 FROM sweep_events se
                   WHERE se.project = p.project
                     AND se.action = 'dream'
                     AND se.status = 'success'
                     AND se.subject_last_activity >= p.last_activity
               )
             ORDER BY p.last_activity ASC
             LIMIT $3"
        }
        Backend::Postgres => {
            "SELECT p.project, p.memory_count, p.last_activity
             FROM (
                SELECT m.project AS project,
                       COUNT(*) AS memory_count,
                       MAX(COALESCE(s.ended_at, s.started_at, m.created_at)) AS last_activity
                FROM memories m
                LEFT JOIN sessions s ON s.id = m.session_id
                LEFT JOIN memory_meta mm ON mm.memory_id = m.id
                WHERE COALESCE(mm.namespace, 'local') = 'local'
                  AND /*ordinary*/ AND mm.tombstoned_at IS NULL
                  AND (mm.expires_at IS NULL OR mm.expires_at > $1)
                GROUP BY m.project
             ) p
             WHERE p.last_activity <= $2
               AND NOT EXISTS (
                   SELECT 1 FROM sweep_events se
                   WHERE se.project = p.project
                     AND se.action = 'dream'
                     AND se.status = 'success'
                     AND se.subject_last_activity >= p.last_activity
               )
             ORDER BY p.last_activity ASC
             LIMIT $3"
        }
    };
    let rows: Vec<sqlx::any::AnyRow> = sqlx::query(recall_sql(db, query_str))
        .bind(now)
        .bind(due_before_ts)
        .bind(limit.max(0))
        .fetch_all(&db.pool)
        .await?;

    Ok(rows
        .into_iter()
        .map(|r: sqlx::any::AnyRow| DreamCandidate {
            project: r.get("project"),
            memory_count: r.get("memory_count"),
            last_activity: r.get("last_activity"),
        })
        .collect())
}

/// The CCR blob hash backing an observation's verbatim full output, if one was
/// stored (only set when the inline output was truncated). Returns `None` for
/// an unknown id or an observation that fit under the preview cap.
pub async fn get_observation_output_blob(
    db: &Database,
    observation_id: i64,
) -> Result<Option<String>> {
    let row: Option<sqlx::any::AnyRow> =
        sqlx::query("SELECT output_blob FROM observations WHERE id = $1")
            .bind(observation_id)
            .fetch_optional(&db.pool)
            .await?;
    Ok(row.and_then(|r| r.try_get::<Option<String>, _>("output_blob").ok().flatten()))
}

// Memories

pub async fn insert_memory(
    db: &Database,
    project: &str,
    session_id: &str,
    summary: &str,
    tags: Option<&str>,
) -> Result<i64> {
    let result = async {
        let mut tx = begin_write(db).await?;
        let (memory_id, _) =
            insert_in_transaction(db, &mut tx, project, session_id, summary, tags).await?;
        tx.commit().await?;
        Ok(memory_id)
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

pub(crate) async fn insert_in_transaction(
    db: &Database,
    tx: &mut sqlx::Transaction<'_, sqlx::Any>,
    project: &str,
    session_id: &str,
    summary: &str,
    tags: Option<&str>,
) -> Result<(i64, String)> {
    let now = Utc::now().timestamp();

    // Publish the row, relational parent and evidence root in one transaction.
    // Otherwise a concurrent startup migration can repair the half-published row.
    let memory_id = match db.backend {
        Backend::Sqlite => {
            let row = sqlx::query("UPDATE memory_identity_highwater SET maximum=MAX(maximum,COALESCE((SELECT MAX(rowid) FROM memories),0),COALESCE((SELECT MAX(memory_id) FROM memory_meta),0))+1 WHERE singleton=1 RETURNING maximum")
                .fetch_one(&mut **tx).await?;
            let id: i64 = row.get("maximum");
            sqlx::query("INSERT INTO memories(rowid,project,session_id,summary,tags,created_at) VALUES($1,$2,$3,$4,$5,$6)")
                .bind(id).bind(project).bind(session_id).bind(summary).bind(tags).bind(now).execute(&mut **tx).await?;
            id
        }
        Backend::Postgres => {
            let row: sqlx::any::AnyRow = sqlx::query(
                "INSERT INTO memories (project, session_id, summary, tags, created_at, search_vector)
                 VALUES ($1, $2, $3, $4, $5, to_tsvector('english', $6 || ' ' || COALESCE($7, '')))
                 RETURNING id",
            )
            .bind(project)
            .bind(session_id)
            .bind(summary)
            .bind(tags)
            .bind(now)
            .bind(summary)
            .bind(tags)
            .fetch_one(&mut **tx)
            .await?;
            row.get("id")
        }
    };

    // memory_meta is the cross-backend relational parent for evidence and all
    // later governance side tables. Create it with a stable-source hash or a
    // durable UUID before returning the live memory id. apply_memory_governance
    // replaces this root when a derived parent or more specific provenance is supplied.
    let governance = MemoryGovernance::default();
    let record_hash = memory_record_hash(
        project,
        session_id,
        summary,
        tags,
        "project",
        "session",
        &governance,
    );
    let initial_source_ref = (session_id != "remember").then(|| format!("session:{session_id}"));
    let root = match initial_source_ref.as_deref() {
        Some(source_ref) => evidence_root_id(
            DEFAULT_NAMESPACE,
            source_type_str(governance.source_type),
            Some(source_ref),
            &record_hash,
        ),
        None => new_evidence_root_id(),
    };
    sqlx::query(
        "INSERT INTO memory_meta(memory_id,importance,created_at,evidence_root_id,derivation_depth)
         VALUES($1,0.5,$2,$3,0)",
    )
    .bind(memory_id)
    .bind(now)
    .bind(&root)
    .execute(&mut **tx)
    .await?;
    sqlx::query("INSERT INTO memory_evidence_roots(memory_id,evidence_root_id,role,created_at) VALUES($1,$2,'primary',$3)")
        .bind(memory_id).bind(&root).bind(now).execute(&mut **tx).await?;
    Ok((memory_id, record_hash))
}

pub async fn get_recent_memories(db: &Database, project: &str, limit: i64) -> Result<Vec<Memory>> {
    get_recent_memories_in_namespace(db, DEFAULT_NAMESPACE, project, limit).await
}

pub async fn get_recent_memories_in_namespace(
    db: &Database,
    namespace: &str,
    project: &str,
    limit: i64,
) -> Result<Vec<Memory>> {
    let namespace = normalize_namespace(namespace);
    let now = Utc::now().timestamp();
    let query_str = match db.backend {
        Backend::Sqlite => {
            "SELECT memories.rowid as id, memories.project, memories.session_id, memories.summary, memories.tags, memories.created_at
             FROM memories
             LEFT JOIN memory_meta mm ON mm.memory_id = memories.rowid
             WHERE memories.project = $1
               AND COALESCE(mm.namespace, 'local') = $2
               AND /*ordinary*/ AND mm.tombstoned_at IS NULL
               AND (mm.expires_at IS NULL OR mm.expires_at > $3)
             ORDER BY memories.created_at DESC LIMIT $4"
        }
        Backend::Postgres => {
            "SELECT m.id, m.project, m.session_id, m.summary, m.tags, m.created_at
             FROM memories m
             LEFT JOIN memory_meta mm ON mm.memory_id = m.id
             WHERE m.project = $1
               AND COALESCE(mm.namespace, 'local') = $2
               AND /*ordinary*/ AND mm.tombstoned_at IS NULL
               AND (mm.expires_at IS NULL OR mm.expires_at > $3)
             ORDER BY m.created_at DESC LIMIT $4"
        }
    };

    let rows: Vec<sqlx::any::AnyRow> = sqlx::query(recall_sql(db, query_str))
        .bind(project)
        .bind(namespace)
        .bind(now)
        .bind(limit)
        .fetch_all(&db.pool)
        .await?;

    Ok(rows
        .into_iter()
        .map(|r: sqlx::any::AnyRow| Memory {
            id: r.get("id"),
            project: r.get("project"),
            session_id: r.get("session_id"),
            summary: r.get("summary"),
            tags: r.try_get("tags").ok().flatten(),
            created_at: r.get("created_at"),
        })
        .collect())
}

/// Build a safe FTS5 MATCH expression from free-text.
///
/// FTS5 reads bare punctuation (`?`, `:`, `*`, quotes, parens) as query syntax,
/// so an unsanitized question like "When did X happen?" raises a syntax error —
/// which callers swallow into an empty result, silently breaking retrieval.
/// We extract word tokens, quote each (FTS5 then treats them as literals), and
/// OR them for keyword recall; the vector side + RRF fusion handle precision.
/// Returns an empty string when the input has no word characters.
fn fts5_match_query(raw: &str) -> String {
    let token = raw.trim();
    if !token.contains(char::is_whitespace)
        && token.contains(['-', '/', '.', '_'])
        && token.chars().any(char::is_alphanumeric)
    {
        return format!("\"{}\"", token.replace('"', "\"\""));
    }
    raw.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(|t| format!("\"{t}\""))
        .collect::<Vec<_>>()
        .join(" OR ")
}

#[allow(dead_code)]
pub async fn search_memories(
    db: &Database,
    project: &str,
    query: &str,
    limit: i64,
) -> Result<Vec<Memory>> {
    search_memories_in_namespace(db, DEFAULT_NAMESPACE, project, query, limit).await
}

pub async fn search_memories_in_namespace(
    db: &Database,
    namespace: &str,
    project: &str,
    query: &str,
    limit: i64,
) -> Result<Vec<Memory>> {
    search_text_in_namespace(db, namespace, Some(project), query, limit).await
}

#[allow(dead_code)]
pub async fn search_all_memories(db: &Database, query: &str, limit: i64) -> Result<Vec<Memory>> {
    search_all_memories_in_namespace(db, DEFAULT_NAMESPACE, query, limit).await
}

pub async fn search_all_memories_in_namespace(
    db: &Database,
    namespace: &str,
    query: &str,
    limit: i64,
) -> Result<Vec<Memory>> {
    search_text_in_namespace(db, namespace, None, query, limit).await
}

async fn search_text_in_namespace(
    db: &Database,
    namespace: &str,
    project: Option<&str>,
    query: &str,
    limit: i64,
) -> Result<Vec<Memory>> {
    if limit <= 0 {
        return Ok(Vec::new());
    }
    let limit = limit as usize;
    // FTS5 needs sanitizing; Postgres plainto_tsquery already parses safely.
    let original = query;
    let indexed = crate::reliability::enabled(db).await?;
    let phrase = crate::reliability::quoted(query).filter(|_| indexed);
    let query = if indexed {
        phrase
            .or_else(|| crate::reliability::identifier(query))
            .unwrap_or(query)
    } else {
        query
    };
    let match_query = match db.backend {
        Backend::Sqlite if phrase.is_some() => format!(r#"summary : "{query}""#),
        Backend::Sqlite if query != original && crate::reliability::family_query(original) => {
            format!("{}*", fts5_match_query(query))
        }
        Backend::Sqlite => fts5_match_query(query),
        Backend::Postgres => query.to_string(),
    };
    if matches!(db.backend, Backend::Sqlite) && match_query.is_empty() {
        return Ok(Vec::new());
    }
    let namespace = normalize_namespace(namespace);
    let now = Utc::now().timestamp();
    let query_str = match db.backend {
        Backend::Sqlite => {
            // Project paths and session IDs remain discoverable, but matches in
            // summaries and subject tags determine lexical relevance.
            "SELECT memories.rowid as id, memories.project, memories.session_id, memories.summary, memories.tags, memories.created_at
             FROM memories
             LEFT JOIN memory_meta mm ON mm.memory_id = memories.rowid
             WHERE memories MATCH $1
               AND ($2 IS NULL OR memories.project = $2)
               AND COALESCE(mm.namespace, 'local') = $3
               AND /*ordinary*/ AND mm.tombstoned_at IS NULL
               AND (mm.expires_at IS NULL OR mm.expires_at > $4)
             ORDER BY bm25(memories, 0.0, 0.0, 1.0, 2.0), memories.created_at DESC, memories.rowid DESC"
        }
        Backend::Postgres => {
            "SELECT m.id, m.project, m.session_id, m.summary, m.tags, m.created_at
             FROM memories m
             LEFT JOIN memory_meta mm ON mm.memory_id = m.id
             WHERE m.search_vector @@ plainto_tsquery($1)
               AND (CAST($2 AS TEXT) IS NULL OR m.project = $2)
               AND COALESCE(mm.namespace, 'local') = $3
               AND /*ordinary*/ AND mm.tombstoned_at IS NULL
               AND (mm.expires_at IS NULL OR mm.expires_at > $4)
             ORDER BY ts_rank(m.search_vector, plainto_tsquery($1)) DESC,
                      m.created_at DESC,
                      m.id DESC"
        }
    };

    let evidence = crate::reliability::sources(db, &namespace, project, original, limit).await?;
    let mut rows = sqlx::query(recall_sql(db, query_str))
        .bind(match_query)
        .bind(project)
        .bind(namespace)
        .bind(now)
        .fetch(&db.pool);

    // Skip past legacy tool activity before limiting recall. A fixed-size
    // window could still be full of logs even if useful matches rank nearby.
    let mut memories = Vec::new();
    let mut sources = Vec::new();
    while let Some(r) = rows.try_next().await? {
        let memory = Memory {
            id: r.get("id"),
            project: r.get("project"),
            session_id: r.get("session_id"),
            summary: r.get("summary"),
            tags: r.try_get("tags").ok().flatten(),
            created_at: r.get("created_at"),
        };
        if crate::activity::is_source_summary(&memory.summary) {
            if sources.len() < limit {
                sources.push(memory);
            }
        } else {
            memories.push(memory);
            if memories.len() == limit {
                break;
            }
        }
    }
    memories.extend(sources.into_iter().take(limit - memories.len()));
    crate::reliability::promote(&mut memories, evidence, query, limit);
    Ok(memories)
}

pub async fn list_projects(db: &Database, limit: i64) -> Result<Vec<ProjectSummary>> {
    let now = Utc::now().timestamp();
    let query_str = match db.backend {
        Backend::Sqlite => {
            // Read only metadata from the bundled FTS5 content table. The
            // virtual cursor otherwise decodes large summaries during grouping.
            // Column order follows CREATE VIRTUAL TABLE memories above.
            "WITH catalog(rowid, project, session_id, created_at) AS (
                SELECT id, c0, c1, c4 FROM memories_content
             )
             SELECT memories.project,
                    COUNT(*) AS memory_count,
                    MAX(COALESCE(s.ended_at, s.started_at, memories.created_at)) AS last_activity
             FROM catalog memories
             LEFT JOIN sessions s ON s.id = memories.session_id
             LEFT JOIN memory_meta mm ON mm.memory_id = memories.rowid
             WHERE COALESCE(mm.namespace, 'local') = 'local'
               AND /*ordinary*/ AND mm.tombstoned_at IS NULL
               AND (mm.expires_at IS NULL OR mm.expires_at > $1)
             GROUP BY memories.project
             ORDER BY last_activity DESC
             LIMIT $2"
        }
        Backend::Postgres => {
            "SELECT m.project,
                    COUNT(*) AS memory_count,
                    MAX(COALESCE(s.ended_at, s.started_at, m.created_at)) AS last_activity
             FROM memories m
             LEFT JOIN sessions s ON s.id = m.session_id
             LEFT JOIN memory_meta mm ON mm.memory_id = m.id
             WHERE COALESCE(mm.namespace, 'local') = 'local'
               AND /*ordinary*/ AND mm.tombstoned_at IS NULL
               AND (mm.expires_at IS NULL OR mm.expires_at > $1)
             GROUP BY m.project
             ORDER BY last_activity DESC
             LIMIT $2"
        }
    };
    let rows: Vec<sqlx::any::AnyRow> = sqlx::query(recall_sql(db, query_str))
        .bind(now)
        .bind(limit)
        .fetch_all(&db.pool)
        .await?;

    Ok(rows
        .into_iter()
        .map(|r: sqlx::any::AnyRow| ProjectSummary {
            project: r.get("project"),
            memory_count: r.get("memory_count"),
            last_activity: r.get("last_activity"),
        })
        .collect())
}

#[allow(dead_code)]
pub async fn delete_memories_for_project(db: &Database, project: &str) -> Result<u64> {
    let mut tx = begin_write(db).await?;
    let id = match db.backend {
        Backend::Sqlite => "rowid",
        Backend::Postgres => "id",
    };
    sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE memory_mutations SET mutation_count=mutation_count+1 WHERE memory_id IN (SELECT {id} FROM memories WHERE project=$1)"))).bind(project).execute(&mut *tx).await?;
    let count = sqlx::query("DELETE FROM memories WHERE project=$1")
        .bind(project)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if count > 0 {
        sqlx::query("UPDATE context_revision SET revision=revision+1 WHERE singleton=1")
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE generated_context_files SET dirty=dirty+1")
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error,"Memories deleted but generated context invalidation failed");
    }
    Ok(count)
}

/// Collect all memory ids for a project (rowid in sqlite / id in pg). Used to
/// purge each memory's vectors + metadata after a project wipe.
pub async fn memory_ids_for_project(db: &Database, project: &str) -> Result<Vec<i64>> {
    let id_col = match db.backend {
        Backend::Sqlite => "memories.rowid",
        Backend::Postgres => "m.id",
    };
    let now = Utc::now().timestamp();
    let sql = match db.backend {
        Backend::Sqlite => format!(
            "SELECT {id_col} AS id FROM memories
             LEFT JOIN memory_meta mm ON mm.memory_id = memories.rowid
             WHERE memories.project = $1
               AND COALESCE(mm.namespace, 'local') = 'local'
               AND mm.tombstoned_at IS NULL
               AND (mm.expires_at IS NULL OR mm.expires_at > $2)"
        ),
        Backend::Postgres => format!(
            "SELECT {id_col} AS id FROM memories m
             LEFT JOIN memory_meta mm ON mm.memory_id = m.id
             WHERE m.project = $1
               AND COALESCE(mm.namespace, 'local') = 'local'
               AND mm.tombstoned_at IS NULL
               AND (mm.expires_at IS NULL OR mm.expires_at > $2)"
        ),
    };
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(project)
        .bind(now)
        .fetch_all(&db.pool)
        .await?;
    Ok(rows.into_iter().map(|r| r.get::<i64, _>("id")).collect())
}

// List sessions

pub async fn list_sessions(db: &Database, limit: i64) -> Result<Vec<Session>> {
    let rows: Vec<sqlx::any::AnyRow> = sqlx::query(
        "SELECT id, project, started_at, ended_at, compressed
         FROM sessions ORDER BY started_at DESC LIMIT $1",
    )
    .bind(limit)
    .fetch_all(&db.pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|r: sqlx::any::AnyRow| Session {
            id: r.get("id"),
            project: r.get("project"),
            started_at: r.get("started_at"),
            ended_at: r.try_get("ended_at").ok().flatten(),
            compressed: r.get::<i64, _>("compressed") != 0,
        })
        .collect())
}

pub async fn list_session_history(
    db: &Database,
    project: &str,
    limit: i64,
) -> Result<Vec<SessionHistoryEntry>> {
    let rows: Vec<sqlx::any::AnyRow> = sqlx::query(
        "SELECT s.id,
                s.project,
                s.started_at,
                s.ended_at,
                s.compressed,
                (SELECT COUNT(*) FROM observations o WHERE o.session_id = s.id) AS observation_count,
                (SELECT m.tags
                 FROM memories m
                 WHERE m.session_id = s.id
                 ORDER BY m.created_at DESC
                 LIMIT 1) AS tags
         FROM sessions s
         WHERE s.project = $1
         ORDER BY s.started_at DESC
         LIMIT $2",
    )
    .bind(project)
    .bind(limit)
    .fetch_all(&db.pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|r: sqlx::any::AnyRow| SessionHistoryEntry {
            id: r.get("id"),
            project: r.get("project"),
            started_at: r.get("started_at"),
            ended_at: r.try_get("ended_at").ok().flatten(),
            compressed: r.get::<i64, _>("compressed") != 0,
            observation_count: r.get("observation_count"),
            tags: r.try_get("tags").ok().flatten(),
        })
        .collect())
}

pub async fn delete_memory(db: &Database, memory_id: i64) -> Result<bool> {
    let mut tx = begin_write(db).await?;
    let query = match db.backend {
        Backend::Sqlite => "DELETE FROM memories WHERE rowid=$1",
        Backend::Postgres => "DELETE FROM memories WHERE id=$1",
    };
    let deleted = sqlx::query(query)
        .bind(memory_id)
        .execute(&mut *tx)
        .await?
        .rows_affected()
        > 0;
    if deleted {
        sqlx::query(
            "UPDATE memory_mutations SET mutation_count=mutation_count+1 WHERE memory_id=$1",
        )
        .bind(memory_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE context_revision SET revision=revision+1 WHERE singleton=1")
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE generated_context_files SET dirty=dirty+1")
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error,"Memory deleted but generated context invalidation failed");
    }
    Ok(deleted)
}

pub async fn governed_delete_memory(
    db: &Database,
    memory_id: i64,
    actor: Option<&str>,
    reason: Option<&str>,
) -> Result<bool> {
    let result = async {
        let Some(memory) = get_memory_by_id_any_namespace(db, memory_id).await? else {
            return Ok(false);
        };
        let meta = get_memory_meta_full(db, memory_id).await?;
        if meta.legal_hold {
            anyhow::bail!("memory {memory_id} is under legal hold and cannot be forgotten");
        }
        let namespace = normalize_namespace(&meta.namespace);
        let now = Utc::now().timestamp();
        let _tw = crate::metrics::start();
        sqlx::query(
            "UPDATE memory_meta
         SET tombstoned_at = $1, tombstone_reason = $2
         WHERE memory_id = $3",
        )
        .bind(now)
        .bind(reason)
        .bind(memory_id)
        .execute(&db.pool)
        .await?;
        crate::metrics::record(crate::metrics::GovOp::TombstoneWrite, _tw.elapsed());

        let payload = serde_json::json!({
            "classification": meta.classification,
            "kind": meta.kind,
            "namespace": namespace,
            "project": memory.project,
            "reason": reason,
            "record_hash": meta.record_hash,
            "scope": meta.scope,
            "session_blob": get_memory_session_blob(db, memory_id).await?,
            "source_type": meta.source_type,
            "tombstoned_at": now,
        });
        append_memory_ledger(
            db,
            &namespace,
            Some(memory_id),
            "forget",
            actor,
            &payload.to_string(),
        )
        .await?;

        decref_memory_session_blob(db, memory_id).await?;
        let _ = gc_blobs(db).await?;
        delete_memory(db, memory_id).await
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

pub async fn get_all_memories(db: &Database, limit: i64) -> Result<Vec<Memory>> {
    get_all_memories_in_namespace(db, DEFAULT_NAMESPACE, limit).await
}

pub async fn get_all_memories_in_namespace(
    db: &Database,
    namespace: &str,
    limit: i64,
) -> Result<Vec<Memory>> {
    let namespace = normalize_namespace(namespace);
    let now = Utc::now().timestamp();
    let query_str = match db.backend {
        Backend::Sqlite => {
            "SELECT memories.rowid as id, memories.project, memories.session_id, memories.summary, memories.tags, memories.created_at
             FROM memories
             LEFT JOIN memory_meta mm ON mm.memory_id = memories.rowid
             WHERE COALESCE(mm.namespace, 'local') = $1
               AND /*ordinary*/ AND mm.tombstoned_at IS NULL
               AND (mm.expires_at IS NULL OR mm.expires_at > $2)
             ORDER BY memories.created_at DESC LIMIT $3"
        }
        Backend::Postgres => {
            "SELECT m.id, m.project, m.session_id, m.summary, m.tags, m.created_at
             FROM memories m
             LEFT JOIN memory_meta mm ON mm.memory_id = m.id
             WHERE COALESCE(mm.namespace, 'local') = $1
               AND /*ordinary*/ AND mm.tombstoned_at IS NULL
               AND (mm.expires_at IS NULL OR mm.expires_at > $2)
             ORDER BY m.created_at DESC LIMIT $3"
        }
    };

    let rows: Vec<sqlx::any::AnyRow> = sqlx::query(recall_sql(db, query_str))
        .bind(namespace)
        .bind(now)
        .bind(limit)
        .fetch_all(&db.pool)
        .await?;

    Ok(rows
        .into_iter()
        .map(|r: sqlx::any::AnyRow| Memory {
            id: r.get("id"),
            project: r.get("project"),
            session_id: r.get("session_id"),
            summary: r.get("summary"),
            tags: r.try_get("tags").ok().flatten(),
            created_at: r.get("created_at"),
        })
        .collect())
}

// Embeddings & memory metadata

/// Upsert the canonical embedding row for a memory/fact/entity.
pub async fn upsert_embedding(
    db: &Database,
    owner_type: &str,
    owner_id: i64,
    model: &str,
    dim: i64,
    embedding: &[u8],
) -> Result<()> {
    let now = Utc::now().timestamp();
    sqlx::query(
        "INSERT INTO embeddings(owner_type, owner_id, model, dim, embedding, created_at)
         VALUES($1, $2, $3, $4, $5, $6)
         ON CONFLICT(owner_type, owner_id, model)
         DO UPDATE SET embedding = excluded.embedding, dim = excluded.dim, created_at = excluded.created_at",
    )
    .bind(owner_type)
    .bind(owner_id)
    .bind(model)
    .bind(dim)
    .bind(embedding.to_vec())
    .bind(now)
    .execute(&db.pool)
    .await?;
    Ok(())
}

/// Fetch a stored embedding blob. Currently exercised only by tests; kept as a
/// first-class accessor for the embeddings table.
#[cfg(test)]
pub async fn get_embedding(
    db: &Database,
    owner_type: &str,
    owner_id: i64,
    model: &str,
) -> Result<Option<Vec<u8>>> {
    let row: Option<sqlx::any::AnyRow> = sqlx::query(
        "SELECT embedding FROM embeddings WHERE owner_type = $1 AND owner_id = $2 AND model = $3",
    )
    .bind(owner_type)
    .bind(owner_id)
    .bind(model)
    .fetch_optional(&db.pool)
    .await?;
    Ok(row.map(|r| r.get::<Vec<u8>, _>("embedding")))
}

pub async fn delete_embedding(db: &Database, owner_type: &str, owner_id: i64) -> Result<()> {
    sqlx::query("DELETE FROM embeddings WHERE owner_type = $1 AND owner_id = $2")
        .bind(owner_type)
        .bind(owner_id)
        .execute(&db.pool)
        .await?;
    Ok(())
}

/// Remove all memory embeddings for a model (used by `embed --force` before a
/// full re-index).
pub async fn clear_embeddings_for_model(db: &Database, model: &str) -> Result<()> {
    sqlx::query("DELETE FROM embeddings WHERE owner_type = 'memory' AND model = $1")
        .bind(model)
        .execute(&db.pool)
        .await?;
    Ok(())
}

pub async fn upsert_memory_meta(db: &Database, memory_id: i64, importance: f64) -> Result<()> {
    let result = async {
        let now = Utc::now().timestamp();
        sqlx::query(
            "INSERT INTO memory_meta(memory_id, importance, created_at)
         VALUES($1, $2, $3)
         ON CONFLICT(memory_id) DO UPDATE SET importance = excluded.importance",
        )
        .bind(memory_id)
        .bind(importance)
        .bind(now)
        .execute(&db.pool)
        .await?;
        Ok(())
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

/// Insert a default importance row only if none exists. Never overwrites an
/// importance already recorded by compression (used during embedding backfill).
pub async fn ensure_memory_meta(
    db: &Database,
    memory_id: i64,
    default_importance: f64,
) -> Result<()> {
    let result = async {
        let now = Utc::now().timestamp();
        sqlx::query(
            "INSERT INTO memory_meta(memory_id, importance, created_at)
         VALUES($1, $2, $3)
         ON CONFLICT(memory_id) DO NOTHING",
        )
        .bind(memory_id)
        .bind(default_importance)
        .bind(now)
        .execute(&db.pool)
        .await?;
        Ok(())
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

/// Importance-only accessor. Production ranking reads importance + scope + kind
/// together via [`get_memory_meta_full`]; this single-value form is retained for
/// test assertions (mirrors the `#[cfg(test)]` `get_embedding`).
#[cfg(test)]
pub async fn get_memory_meta(db: &Database, memory_id: i64) -> Result<f64> {
    let row: Option<sqlx::any::AnyRow> =
        sqlx::query("SELECT importance FROM memory_meta WHERE memory_id = $1")
            .bind(memory_id)
            .fetch_optional(&db.pool)
            .await?;
    Ok(row.map(|r| r.get::<f64, _>("importance")).unwrap_or(0.5))
}

// ── Memory model: scope + kind ────────────────────────────────────────────────

/// Canonical typed-memory kinds. `session` is the default for auto-compressed
/// memories; the rest classify explicitly-curated or mined memories.
pub const MEMORY_KINDS: &[&str] = &[
    "session",
    "error_solution",
    "preference",
    "procedural",
    "architecture",
    "learned_pattern",
    "project_config",
    "profile",
    // Atomic facts extracted from a session by dual-output compression. Stored
    // as their own searchable memories so dates/names/quantities survive and
    // resolve on direct lookup (see compress::persist).
    "fact",
    // Inferred facts derived by the dreaming/synthesis pass from 2+ source
    // memories. Governed (source_type=derived, trust=medium) and QUARANTINED
    // from default retrieval (see retrieval::exclude_derived); surfaced only on
    // explicit request, with a `derives` provenance edge back to each source.
    "inference",
    // Observer log lines (see observer.rs): timestamped, priority-tagged,
    // append-only observations compressed from a session — the non-destructive
    // alternative to narrative summarization. Fully retrievable (not
    // quarantined) and linked to their session's narrative memory via
    // parent_memory_id.
    "observation",
];

pub fn validate_memory_labels(scope: &str, kind: &str) -> Result<()> {
    anyhow::ensure!(
        ["project", "user"]
            .iter()
            .any(|s| scope.trim().eq_ignore_ascii_case(s)),
        "invalid scope"
    );
    anyhow::ensure!(
        MEMORY_KINDS
            .iter()
            .any(|k| kind.trim().eq_ignore_ascii_case(k)),
        "invalid kind"
    );
    Ok(())
}

/// Clamp an arbitrary kind string to the known set, case-insensitively.
/// Anything unrecognized collapses to `session` (the safe default).
pub fn clamp_kind(kind: &str) -> &'static str {
    let k = kind.trim().to_ascii_lowercase();
    MEMORY_KINDS
        .iter()
        .copied()
        .find(|&v| v == k)
        .unwrap_or("session")
}

/// Clamp a scope string to `project` (default) or `user`.
pub fn clamp_scope(scope: &str) -> &'static str {
    match scope.trim().to_ascii_lowercase().as_str() {
        "user" => "user",
        _ => "project",
    }
}

/// Full metadata for a memory: importance plus its scope + kind. Defaults
/// (importance 0.5, scope `project`, kind `session`) apply when no row exists
/// or a legacy row predates the column.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct MemoryMetaInfo {
    pub importance: f64,
    // Populated + test-verified, but production scope selection happens at the
    // SQL layer (get_recent_memories_scoped), so nothing reads this field yet.
    #[allow(dead_code)]
    pub scope: String,
    pub kind: String,
    /// Event time the memory describes (a date/range stated in the session),
    /// `None` when undated. Distinct from `created_at` (write time). Production
    /// time-aware retrieval filters at the SQL layer (`memories_by_event_time`),
    /// so this field is read only in tests today.
    #[allow(dead_code)]
    pub event_time: Option<String>,
    pub namespace: String,
    pub source_type: String,
    pub trust_tier: String,
    pub writer_identity: Option<String>,
    pub source_ref: Option<String>,
    pub parent_memory_id: Option<i64>,
    pub evidence_root_id: Option<String>,
    pub derivation_depth: u32,
    pub classification: String,
    pub consent_state: Option<String>,
    pub residency: Option<String>,
    pub retention_policy_id: Option<String>,
    pub expires_at: Option<i64>,
    pub legal_hold: bool,
    pub record_hash: Option<String>,
    pub tombstoned_at: Option<i64>,
    pub tombstone_reason: Option<String>,
}

impl Default for MemoryMetaInfo {
    fn default() -> Self {
        Self {
            importance: 0.5,
            scope: "project".to_string(),
            kind: "session".to_string(),
            event_time: None,
            namespace: DEFAULT_NAMESPACE.to_string(),
            source_type: "derived".to_string(),
            trust_tier: "medium".to_string(),
            writer_identity: None,
            source_ref: None,
            parent_memory_id: None,
            evidence_root_id: None,
            derivation_depth: 0,
            classification: "internal".to_string(),
            consent_state: None,
            residency: None,
            retention_policy_id: None,
            expires_at: None,
            legal_hold: false,
            record_hash: None,
            tombstoned_at: None,
            tombstone_reason: None,
        }
    }
}

/// Read a memory's importance + scope + kind in one query. Missing rows / null
/// columns fall back to the defaults in [`MemoryMetaInfo::default`].
pub async fn get_memory_meta_full(db: &Database, memory_id: i64) -> Result<MemoryMetaInfo> {
    let row: Option<sqlx::any::AnyRow> = sqlx::query(
        "SELECT importance, scope, kind, event_time, namespace, source_type, trust_tier,
                writer_identity, source_ref, parent_memory_id, evidence_root_id,
                derivation_depth, classification, consent_state,
                residency, retention_policy_id, expires_at, legal_hold, record_hash,
                tombstoned_at, tombstone_reason
         FROM memory_meta WHERE memory_id = $1",
    )
    .bind(memory_id)
    .fetch_optional(&db.pool)
    .await?;
    Ok(match row {
        Some(r) => MemoryMetaInfo {
            importance: r.try_get::<f64, _>("importance").unwrap_or(0.5),
            scope: r
                .try_get::<Option<String>, _>("scope")
                .ok()
                .flatten()
                .unwrap_or_else(|| "project".to_string()),
            kind: r
                .try_get::<Option<String>, _>("kind")
                .ok()
                .flatten()
                .unwrap_or_else(|| "session".to_string()),
            event_time: r.try_get::<Option<String>, _>("event_time").ok().flatten(),
            namespace: r
                .try_get::<Option<String>, _>("namespace")
                .ok()
                .flatten()
                .unwrap_or_else(|| DEFAULT_NAMESPACE.to_string()),
            source_type: r
                .try_get::<Option<String>, _>("source_type")
                .ok()
                .flatten()
                .unwrap_or_else(|| "derived".to_string()),
            trust_tier: r
                .try_get::<Option<String>, _>("trust_tier")
                .ok()
                .flatten()
                .unwrap_or_else(|| "medium".to_string()),
            writer_identity: r
                .try_get::<Option<String>, _>("writer_identity")
                .ok()
                .flatten(),
            source_ref: r.try_get::<Option<String>, _>("source_ref").ok().flatten(),
            parent_memory_id: r
                .try_get::<Option<i64>, _>("parent_memory_id")
                .ok()
                .flatten(),
            evidence_root_id: r
                .try_get::<Option<String>, _>("evidence_root_id")
                .ok()
                .flatten()
                .filter(|root| !root.is_empty()),
            derivation_depth: r.try_get::<i64, _>("derivation_depth").unwrap_or(0).max(0) as u32,
            classification: r
                .try_get::<Option<String>, _>("classification")
                .ok()
                .flatten()
                .unwrap_or_else(|| "internal".to_string()),
            consent_state: r
                .try_get::<Option<String>, _>("consent_state")
                .ok()
                .flatten(),
            residency: r.try_get::<Option<String>, _>("residency").ok().flatten(),
            retention_policy_id: r
                .try_get::<Option<String>, _>("retention_policy_id")
                .ok()
                .flatten(),
            expires_at: r.try_get::<Option<i64>, _>("expires_at").ok().flatten(),
            legal_hold: r.try_get::<i64, _>("legal_hold").unwrap_or(0) != 0,
            record_hash: r.try_get::<Option<String>, _>("record_hash").ok().flatten(),
            tombstoned_at: r.try_get::<Option<i64>, _>("tombstoned_at").ok().flatten(),
            tombstone_reason: r
                .try_get::<Option<String>, _>("tombstone_reason")
                .ok()
                .flatten(),
        },
        None => MemoryMetaInfo::default(),
    })
}

/// All independent evidence roots attached to a memory, primary first.
pub async fn memory_evidence_roots(
    db: &Database,
    memory_id: i64,
) -> Result<Vec<MemoryEvidenceRoot>> {
    let rows = sqlx::query(
        "SELECT evidence_root_id, role, created_at
         FROM memory_evidence_roots WHERE memory_id = $1
         ORDER BY CASE role WHEN 'primary' THEN 0 WHEN 'supporting' THEN 1 ELSE 2 END,
                  evidence_root_id ASC",
    )
    .bind(memory_id)
    .fetch_all(&db.pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| MemoryEvidenceRoot {
            evidence_root_id: row.get("evidence_root_id"),
            role: row.get("role"),
            created_at: row.get("created_at"),
        })
        .collect())
}

/// Add the distinct roots of source memories to a multi-source synthesis.
/// Namespace boundaries are enforced here so one tenant cannot manufacture
/// apparent corroboration from another tenant's evidence.
pub async fn add_supporting_evidence_from_memories(
    db: &Database,
    memory_id: i64,
    source_memory_ids: &[i64],
) -> Result<usize> {
    let result = async {
        let target = load_evidence_meta(db, memory_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("memory metadata not found: {memory_id}"))?;
        let target_namespace = normalize_namespace(&target.namespace);
        let primary = target
            .evidence_root_id
            .ok_or_else(|| anyhow::anyhow!("memory {memory_id} has no primary evidence root"))?;
        let mut roots = BTreeSet::new();
        for source_memory_id in source_memory_ids {
            let source = load_evidence_meta(db, *source_memory_id)
                .await?
                .ok_or_else(|| {
                    anyhow::anyhow!("source memory metadata not found: {source_memory_id}")
                })?;
            if normalize_namespace(&source.namespace) != target_namespace {
                anyhow::bail!(
                    "source memory {} namespace '{}' does not match target namespace '{}'",
                    source_memory_id,
                    source.namespace,
                    target_namespace
                );
            }
            let root = source.evidence_root_id.ok_or_else(|| {
                anyhow::anyhow!("source memory {source_memory_id} has no evidence root")
            })?;
            if root != primary {
                roots.insert(root);
            }
        }

        let now = Utc::now().timestamp();
        let mut inserted = 0;
        for root in roots {
            let result = sqlx::query(
                "INSERT INTO memory_evidence_roots(memory_id, evidence_root_id, role, created_at)
             VALUES($1, $2, 'supporting', $3)
             ON CONFLICT(memory_id, evidence_root_id) DO NOTHING",
            )
            .bind(memory_id)
            .bind(root)
            .bind(now)
            .execute(&db.pool)
            .await?;
            inserted += result.rows_affected() as usize;
        }
        Ok(inserted)
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

/// Re-run the deterministic evidence repair over rows whose roots are missing.
/// This is intentionally separate from startup migration state so operators can
/// fix malformed parents and validate the result before restarting.
#[allow(dead_code)] // operator repair seam; exercised by deterministic tests
pub async fn repair_evidence_roots(db: &Database) -> Result<EvidenceRootMigrationReport> {
    let result = async {
        let mut report = EvidenceRootMigrationReport {
            version: EVIDENCE_ROOT_MIGRATION_VERSION,
            ..Default::default()
        };
        evidence_backfill_from_cursor(db, 0, &mut report, false).await?;
        report.broken_parent_memory_ids.sort_unstable();
        report.broken_parent_memory_ids.dedup();
        Ok(report)
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

pub async fn evidence_root_migration_report(
    db: &Database,
) -> Result<Option<(String, EvidenceRootMigrationReport)>> {
    let row = sqlx::query("SELECT status, report FROM schema_migrations WHERE migration_id = $1")
        .bind(EVIDENCE_ROOT_MIGRATION_ID)
        .fetch_optional(&db.pool)
        .await?;
    row.map(|row| {
        let status: String = row.get("status");
        let report: String = row.get("report");
        Ok((status, serde_json::from_str(&report)?))
    })
    .transpose()
}

/// Set a memory's scope + kind, clamping both to the known sets. Upserts the
/// meta row so it works whether or not `upsert_memory_meta` ran first; a fresh
/// row gets the default importance and never clobbers an existing one.
pub async fn set_memory_scope_kind(
    db: &Database,
    memory_id: i64,
    scope: &str,
    kind: &str,
) -> Result<()> {
    let result = async {
        let now = Utc::now().timestamp();
        sqlx::query(
            "INSERT INTO memory_meta(memory_id, importance, created_at, scope, kind)
         VALUES($1, 0.5, $2, $3, $4)
         ON CONFLICT(memory_id) DO UPDATE SET scope = excluded.scope, kind = excluded.kind",
        )
        .bind(memory_id)
        .bind(now)
        .bind(clamp_scope(scope))
        .bind(clamp_kind(kind))
        .execute(&db.pool)
        .await?;
        Ok(())
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

/// Set a memory's `event_time` (a date/range stated in the session). Upserts the
/// meta row so it works whether or not `upsert_memory_meta`/`set_memory_scope_kind`
/// ran first; a fresh row gets the default importance and never clobbers an
/// existing one's importance/scope/kind.
pub async fn set_memory_event_time(db: &Database, memory_id: i64, event_time: &str) -> Result<()> {
    let result = async {
        let now = Utc::now().timestamp();
        sqlx::query(
            "INSERT INTO memory_meta(memory_id, importance, created_at, event_time)
         VALUES($1, 0.5, $2, $3)
         ON CONFLICT(memory_id) DO UPDATE SET event_time = excluded.event_time",
        )
        .bind(memory_id)
        .bind(now)
        .bind(event_time)
        .execute(&db.pool)
        .await?;
        Ok(())
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

#[allow(clippy::too_many_arguments)]
pub async fn apply_memory_governance(
    db: &Database,
    memory_id: i64,
    scope: &str,
    kind: &str,
    governance: &MemoryGovernance,
    actor: Option<&str>,
    op_type: &str,
) -> Result<String> {
    let result = async {
    governance.validate()?;
    let memory = get_memory_by_id_any_namespace(db, memory_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("memory not found: {memory_id}"))?;
    let scope = clamp_scope(scope);
    let kind = clamp_kind(kind);
    let namespace = normalize_namespace(&governance.namespace);
    let record_hash = memory_record_hash(
        &memory.project,
        &memory.session_id,
        &memory.summary,
        memory.tags.as_deref(),
        scope,
        kind,
        governance,
    );
    let (resolved_root, derivation_depth) = match governance.parent_memory_id {
        Some(parent_memory_id) => {
            let parent = load_evidence_meta(db, parent_memory_id)
                .await?
                .ok_or_else(|| {
                    anyhow::anyhow!("parent memory metadata not found: {parent_memory_id}")
                })?;
            if normalize_namespace(&parent.namespace) != namespace {
                anyhow::bail!(
                    "derived memory namespace '{}' does not match parent {} namespace '{}'",
                    namespace,
                    parent_memory_id,
                    parent.namespace
                );
            }
            let parent_root = parent.evidence_root_id.ok_or_else(|| {
                anyhow::anyhow!("parent memory {parent_memory_id} has no evidence root")
            })?;
            let depth = parent.derivation_depth.checked_add(1).ok_or_else(|| {
                anyhow::anyhow!("derivation depth overflow at memory {memory_id}")
            })?;
            (parent_root, depth)
        }
        None => {
            let session_source_ref =
                (memory.session_id != "remember").then(|| format!("session:{}", memory.session_id));
            let stable_source_ref = governance
                .source_ref
                .as_deref()
                .or(session_source_ref.as_deref());
            let root = match stable_source_ref {
                Some(source_ref) => evidence_root_id(
                    &namespace,
                    source_type_str(governance.source_type),
                    Some(source_ref),
                    &record_hash,
                ),
                None => load_evidence_meta(db, memory_id)
                    .await?
                    .and_then(|existing| existing.evidence_root_id)
                    .unwrap_or_else(new_evidence_root_id),
            };
            (root, 0)
        }
    };
    let now = Utc::now().timestamp();
    // trust_first_seen_at is stamped once and preserved across upserts (it is
    // deliberately omitted from DO UPDATE SET), so a memory's trajectory origin
    // is stable even when its governance metadata is rewritten.
    let _gw = crate::metrics::start();
    sqlx::query(
        "INSERT INTO memory_meta(
            memory_id, importance, created_at, scope, kind, namespace, source_type, trust_tier,
            writer_identity, source_ref, parent_memory_id, classification, consent_state,
            residency, retention_policy_id, expires_at, legal_hold, record_hash,
            trust_first_seen_at, evidence_root_id, derivation_depth
         )
         VALUES($1, 0.5, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20)
         ON CONFLICT(memory_id) DO UPDATE SET
            scope = excluded.scope,
            kind = excluded.kind,
            namespace = excluded.namespace,
            source_type = excluded.source_type,
            trust_tier = excluded.trust_tier,
            writer_identity = excluded.writer_identity,
            source_ref = excluded.source_ref,
            parent_memory_id = excluded.parent_memory_id,
            classification = excluded.classification,
            consent_state = excluded.consent_state,
            residency = excluded.residency,
            retention_policy_id = excluded.retention_policy_id,
            expires_at = excluded.expires_at,
            legal_hold = excluded.legal_hold,
            record_hash = excluded.record_hash,
            evidence_root_id = excluded.evidence_root_id,
            derivation_depth = excluded.derivation_depth",
    )
    .bind(memory_id)
    .bind(now)
    .bind(scope)
    .bind(kind)
    .bind(&namespace)
    .bind(source_type_str(governance.source_type))
    .bind(trust_tier_str(governance.trust_tier))
    .bind(governance.writer_identity.as_deref())
    .bind(governance.source_ref.as_deref())
    .bind(governance.parent_memory_id)
    .bind(classification_str(governance.classification))
    .bind(governance.consent_state.map(consent_state_str))
    .bind(governance.residency.as_deref())
    .bind(governance.retention_policy_id.as_deref())
    .bind(governance.expires_at)
    .bind(if governance.legal_hold { 1_i64 } else { 0_i64 })
    .bind(&record_hash)
    .bind(now)
    .bind(&resolved_root)
    .bind(derivation_depth)
    .execute(&db.pool)
    .await?;
    persist_primary_evidence_root(db, memory_id, &resolved_root, derivation_depth, now).await?;
    crate::metrics::record(crate::metrics::GovOp::GovernedWrite, _gw.elapsed());

    let payload = serde_json::json!({
        "classification": classification_str(governance.classification),
        "consent_state": governance.consent_state.map(consent_state_str),
        "expires_at": governance.expires_at,
        "kind": kind,
        "legal_hold": governance.legal_hold,
        "namespace": namespace,
        "parent_memory_id": governance.parent_memory_id,
        "evidence_root_id": resolved_root,
        "derivation_depth": derivation_depth,
        "project": memory.project,
        "record_hash": record_hash,
        "residency": governance.residency.as_deref(),
        "retention_policy_id": governance.retention_policy_id.as_deref(),
        "scope": scope,
        "source_ref": governance.source_ref.as_deref(),
        "source_type": source_type_str(governance.source_type),
        "trust_tier": trust_tier_str(governance.trust_tier),
        "writer_identity": governance.writer_identity.as_deref(),
    });
    append_memory_ledger(
        db,
        &namespace,
        Some(memory_id),
        op_type,
        actor.or(governance.writer_identity.as_deref()),
        &payload.to_string(),
    )
    .await

    }.await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

fn influence_policy_record_from_row(
    row: &sqlx::any::AnyRow,
) -> Result<MemoryInfluencePolicyRecord> {
    let memory_id: i64 = row.get("memory_id");
    let namespace: String = row.get("namespace");
    let version: Option<i64> = row.try_get("policy_version").ok().flatten();
    let Some(version) = version else {
        return Ok(MemoryInfluencePolicyRecord {
            memory_id,
            namespace,
            policy: MemoryInfluencePolicy::default(),
            explicit: false,
            updated_by: None,
            updated_at: None,
        });
    };
    let state: String = row.get("policy_state");
    let allowed_task_types: String = row.get("allowed_task_types");
    let denied_task_types: String = row.get("denied_task_types");
    let maximum_action_risk: String = row.get("maximum_action_risk");
    let requires_original_source = row.get::<i64, _>("requires_original_source") != 0;
    let requires_human_confirmation = row.get::<i64, _>("requires_human_confirmation") != 0;
    let maximum_derivation_depth: Option<i64> =
        row.try_get("maximum_derivation_depth").ok().flatten();
    let policy = MemoryInfluencePolicy::from_storage(StoredInfluencePolicy {
        version,
        state: &state,
        allowed_task_types: &allowed_task_types,
        denied_task_types: &denied_task_types,
        maximum_action_risk: &maximum_action_risk,
        requires_original_source,
        requires_human_confirmation,
        maximum_derivation_depth,
    })
    .map_err(anyhow::Error::new)?;
    Ok(MemoryInfluencePolicyRecord {
        memory_id,
        namespace,
        policy,
        explicit: true,
        updated_by: row.try_get("updated_by").ok().flatten(),
        updated_at: row.try_get("policy_updated_at").ok().flatten(),
    })
}

const INFLUENCE_POLICY_SELECT: &str = "SELECT mm.memory_id, mm.namespace,
            p.version AS policy_version,
            p.state AS policy_state,
            p.allowed_task_types,
            p.denied_task_types,
            p.maximum_action_risk,
            p.requires_original_source,
            p.requires_human_confirmation,
            p.maximum_derivation_depth,
            p.updated_by,
            p.updated_at AS policy_updated_at
     FROM memory_meta mm
     LEFT JOIN memory_influence_policy p ON p.memory_id = mm.memory_id
     WHERE mm.memory_id = $1 AND mm.namespace = $2";

pub async fn get_memory_influence_policy(
    db: &Database,
    memory_id: i64,
    namespace: &str,
) -> Result<MemoryInfluencePolicyRecord> {
    let namespace = normalize_namespace(namespace);
    let row = sqlx::query(INFLUENCE_POLICY_SELECT)
        .bind(memory_id)
        .bind(&namespace)
        .fetch_optional(&db.pool)
        .await?;
    row.as_ref()
        .map(influence_policy_record_from_row)
        .transpose()?
        .ok_or_else(|| {
            anyhow::Error::new(PolicyError::MemoryNotFound {
                memory_id,
                namespace,
            })
        })
}

pub async fn get_explicit_memory_influence_policy(
    db: &Database,
    memory_id: i64,
    namespace: &str,
) -> Result<Option<MemoryInfluencePolicyRecord>> {
    let record = get_memory_influence_policy(db, memory_id, namespace).await?;
    Ok(record.explicit.then_some(record))
}

/// Batch-load every policy and lineage field required by the shared egress
/// evaluator. One query avoids an N+1 policy lookup after ranking.
pub async fn influence_contexts_for(
    db: &Database,
    memory_ids: &[i64],
    namespace: &str,
) -> Result<std::collections::HashMap<i64, crate::egress::CandidatePolicyContext>> {
    let mut contexts = std::collections::HashMap::new();
    if memory_ids.is_empty() {
        return Ok(contexts);
    }
    let in_list = memory_ids
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT mm.memory_id, mm.namespace, mm.derivation_depth, mm.record_hash,
                (SELECT COUNT(DISTINCT mer.evidence_root_id)
                   FROM memory_evidence_roots mer
                  WHERE mer.memory_id = mm.memory_id) AS evidence_root_count,
                p.version AS policy_version, p.state AS policy_state,
                p.allowed_task_types, p.denied_task_types, p.maximum_action_risk,
                p.requires_original_source, p.requires_human_confirmation,
                p.maximum_derivation_depth, p.updated_by,
                p.updated_at AS policy_updated_at
           FROM memory_meta mm
           LEFT JOIN memory_influence_policy p ON p.memory_id = mm.memory_id
          WHERE mm.namespace = $1 AND mm.memory_id IN ({in_list})"
    );
    let namespace = normalize_namespace(namespace);
    let rows: Vec<sqlx::any::AnyRow> = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(&namespace)
        .fetch_all(&db.pool)
        .await?;
    for row in rows {
        let record = influence_policy_record_from_row(&row)?;
        let derivation_depth =
            u32::try_from(row.try_get::<i64, _>("derivation_depth").unwrap_or(0))
                .unwrap_or(u32::MAX);
        let evidence_root_count =
            usize::try_from(row.try_get::<i64, _>("evidence_root_count").unwrap_or(0))
                .unwrap_or(usize::MAX);
        contexts.insert(
            record.memory_id,
            crate::egress::CandidatePolicyContext {
                record,
                derivation_depth,
                evidence_root_count,
                record_hash: row.try_get("record_hash").ok().flatten(),
                unresolved_contradiction_set_ids: Vec::new(),
            },
        );
    }
    let membership_rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT cm.memory_id, cm.contradiction_set_id
           FROM contradiction_members cm
           JOIN contradiction_sets cs ON cs.id = cm.contradiction_set_id
          WHERE cs.namespace = $1 AND cs.status = 'unresolved'
            AND cm.memory_id IN ({in_list})
          ORDER BY cm.memory_id, cm.contradiction_set_id"
    )))
    .bind(&namespace)
    .fetch_all(&db.pool)
    .await?;
    for row in membership_rows {
        let memory_id: i64 = row.get("memory_id");
        if let Some(context) = contexts.get_mut(&memory_id) {
            context
                .unresolved_contradiction_set_ids
                .push(row.get("contradiction_set_id"));
        }
    }
    Ok(contexts)
}

pub async fn claim_influence_nonce(
    db: &Database,
    token_kind: &str,
    issuer: &str,
    nonce: &str,
    request_id: &str,
    expires_at: i64,
) -> Result<()> {
    let now = Utc::now().timestamp();
    sqlx::query("DELETE FROM influence_replay_nonces WHERE expires_at < $1")
        .bind(now)
        .execute(&db.pool)
        .await?;
    let inserted = sqlx::query(
        "INSERT INTO influence_replay_nonces(
            token_kind, issuer, nonce, request_id, expires_at, consumed_at
         ) VALUES($1, $2, $3, $4, $5, $6)
         ON CONFLICT(token_kind, issuer, nonce) DO NOTHING",
    )
    .bind(token_kind)
    .bind(issuer)
    .bind(nonce)
    .bind(request_id)
    .bind(expires_at)
    .bind(now)
    .execute(&db.pool)
    .await?;
    if inserted.rows_affected() != 1 {
        anyhow::bail!("{}_replayed", token_kind);
    }
    Ok(())
}

pub async fn record_influence_decisions(
    db: &Database,
    decisions: &[crate::egress::InfluenceDecision],
    contexts: &std::collections::HashMap<i64, crate::egress::CandidatePolicyContext>,
    record_denials: bool,
    query_hash: Option<&str>,
) -> Result<()> {
    use sha2::{Digest, Sha256};
    let now = Utc::now().timestamp();
    for decision in decisions {
        if !record_denials
            && matches!(
                decision.decision,
                crate::egress::InfluenceDecisionKind::Deny
                    | crate::egress::InfluenceDecisionKind::RequireHumanConfirmation
            )
        {
            continue;
        }
        let purpose_hash = crate::purpose::purpose_hash(&decision.purpose);
        let intended_action_hash = decision
            .purpose
            .intended_action
            .as_ref()
            .map(|value| format!("{:x}", Sha256::digest(value.as_bytes())));
        let authority = serde_json::to_value(decision.purpose.authority)?
            .as_str()
            .unwrap_or("unknown")
            .to_string();
        let decision_kind = serde_json::to_value(decision.decision)?
            .as_str()
            .unwrap_or("deny")
            .to_string();
        sqlx::query(
            "INSERT INTO memory_influence_events(
                id, decision_id, request_id, memory_id, project, namespace,
                agent_id, purpose_authority, attestation_id,
                confirmation_receipt_id, task_type, intended_action_hash,
                action_risk, decision, reason_codes, policy_version,
                evaluator_version, config_hash, purpose_hash, query_hash,
                memory_record_hash, created_at
             ) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22)
             ON CONFLICT(decision_id) DO NOTHING",
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(&decision.decision_id)
        .bind(&decision.request_id)
        .bind(decision.memory_id)
        .bind(&decision.purpose.project)
        .bind(&decision.purpose.namespace)
        .bind(&decision.purpose.subject_agent_id)
        .bind(authority)
        .bind(&decision.purpose.attestation_id)
        .bind(&decision.purpose.confirmation_receipt_id)
        .bind(&decision.purpose.task_type)
        .bind(intended_action_hash)
        .bind(decision.purpose.action_risk.to_string())
        .bind(decision_kind)
        .bind(serde_json::to_string(&decision.reason_codes)?)
        .bind(i64::try_from(decision.policy_version)?)
        .bind(&decision.evaluator_version)
        .bind(&decision.config_hash)
        .bind(purpose_hash)
        .bind(query_hash)
        .bind(
            contexts
                .get(&decision.memory_id)
                .and_then(|context| context.record_hash.as_deref()),
        )
        .bind(now)
        .execute(&db.pool)
        .await?;
    }
    Ok(())
}

pub async fn influence_event_status(db: &Database) -> Result<serde_json::Value> {
    let rows = sqlx::query(
        "SELECT decision, reason_codes, COUNT(*) AS occurrences
         FROM memory_influence_events GROUP BY decision, reason_codes",
    )
    .fetch_all(&db.pool)
    .await?;
    let mut decisions = std::collections::BTreeMap::<String, i64>::new();
    let mut denials = std::collections::BTreeMap::<String, i64>::new();
    for row in rows {
        let decision: String = row.get("decision");
        let count: i64 = row.get("occurrences");
        *decisions.entry(decision).or_default() += count;
        let reasons: String = row.get("reason_codes");
        for reason in serde_json::from_str::<Vec<String>>(&reasons).unwrap_or_default() {
            *denials.entry(reason).or_default() += count;
        }
    }
    Ok(serde_json::json!({
        "total_decisions": decisions.values().sum::<i64>(),
        "decisions": decisions,
        "reason_codes": denials,
    }))
}

#[derive(Debug, Clone, Serialize)]
pub struct InfluenceEventInfo {
    pub decision_id: String,
    pub request_id: String,
    pub memory_id: i64,
    pub project: String,
    pub namespace: String,
    pub purpose_authority: String,
    pub confirmation_receipt_id: Option<String>,
    pub task_type: String,
    pub action_risk: String,
    pub decision: String,
    pub reason_codes: Vec<String>,
    pub policy_version: i64,
    pub evaluator_version: String,
    pub created_at: i64,
}

pub async fn influence_events_for_memory(
    db: &Database,
    memory_id: i64,
    limit: i64,
) -> Result<Vec<InfluenceEventInfo>> {
    let rows = sqlx::query(
        "SELECT decision_id, request_id, memory_id, project, namespace,
                purpose_authority, confirmation_receipt_id, task_type, action_risk, decision,
                reason_codes, policy_version, evaluator_version, created_at
           FROM memory_influence_events
          WHERE memory_id = $1
          ORDER BY created_at DESC, decision_id DESC LIMIT $2",
    )
    .bind(memory_id)
    .bind(limit.max(1))
    .fetch_all(&db.pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| InfluenceEventInfo {
            decision_id: row.get("decision_id"),
            request_id: row.get("request_id"),
            memory_id: row.get("memory_id"),
            project: row.get("project"),
            namespace: row.get("namespace"),
            purpose_authority: row.get("purpose_authority"),
            confirmation_receipt_id: row.try_get("confirmation_receipt_id").ok().flatten(),
            task_type: row.get("task_type"),
            action_risk: row.get("action_risk"),
            decision: row.get("decision"),
            reason_codes: serde_json::from_str(&row.get::<String, _>("reason_codes"))
                .unwrap_or_default(),
            policy_version: row.get("policy_version"),
            evaluator_version: row.get("evaluator_version"),
            created_at: row.get("created_at"),
        })
        .collect())
}

pub async fn influence_compliance_status(db: &Database) -> Result<serde_json::Value> {
    let policy_rows = sqlx::query(
        "SELECT COALESCE(p.state, 'eligible') AS state, COUNT(*) AS count
           FROM memory_meta mm LEFT JOIN memory_influence_policy p ON p.memory_id=mm.memory_id
          WHERE mm.tombstoned_at IS NULL GROUP BY COALESCE(p.state, 'eligible')",
    )
    .fetch_all(&db.pool)
    .await?;
    let mut policy_states = std::collections::BTreeMap::new();
    for row in policy_rows {
        policy_states.insert(row.get::<String, _>("state"), row.get::<i64, _>("count"));
    }
    let depth_row = sqlx::query(
        "SELECT COUNT(*) AS count
           FROM memory_meta mm JOIN memory_influence_policy p ON p.memory_id=mm.memory_id
          WHERE p.maximum_derivation_depth IS NOT NULL
            AND mm.derivation_depth > p.maximum_derivation_depth",
    )
    .fetch_one(&db.pool)
    .await?;
    let high_risk_row = sqlx::query(
        "SELECT COUNT(DISTINCT e.decision_id) AS count
           FROM memory_influence_events e
           JOIN contradiction_members cm ON cm.memory_id=e.memory_id
           JOIN contradiction_sets cs ON cs.id=cm.contradiction_set_id
          WHERE cs.status='unresolved' AND e.action_risk IN ('high','critical')",
    )
    .fetch_one(&db.pool)
    .await?;
    Ok(serde_json::json!({
        "policy_states": policy_states,
        "influence_events": influence_event_status(db).await?,
        "high_risk_requests_with_unresolved_contradictions": high_risk_row.get::<i64, _>("count"),
        "memories_exceeding_policy_derivation_depth": depth_row.get::<i64, _>("count"),
        "contradictions": contradiction_status(db).await?,
    }))
}

async fn influence_policy_record_on_connection(
    connection: &mut sqlx::AnyConnection,
    memory_id: i64,
    namespace: &str,
) -> Result<MemoryInfluencePolicyRecord> {
    let row = sqlx::query(INFLUENCE_POLICY_SELECT)
        .bind(memory_id)
        .bind(namespace)
        .fetch_optional(&mut *connection)
        .await?;
    row.as_ref()
        .map(influence_policy_record_from_row)
        .transpose()?
        .ok_or_else(|| {
            anyhow::Error::new(PolicyError::MemoryNotFound {
                memory_id,
                namespace: namespace.to_string(),
            })
        })
}

async fn update_memory_influence_policy_on_connection(
    connection: &mut sqlx::AnyConnection,
    memory_id: i64,
    namespace: &str,
    principal: &PolicyPrincipal,
    request: &PolicyMutationRequest,
) -> Result<MemoryInfluencePolicyRecord> {
    let current = influence_policy_record_on_connection(connection, memory_id, namespace).await?;
    if current.policy.version != request.expected_version {
        return Err(anyhow::Error::new(PolicyError::VersionConflict {
            expected: request.expected_version,
            actual: current.policy.version,
        }));
    }
    let mut next = request
        .patch
        .apply(&current.policy)
        .map_err(anyhow::Error::new)?;
    if next == current.policy {
        return Err(anyhow::Error::new(PolicyError::NoChange));
    }
    next.version = current.policy.version.checked_add(1).ok_or_else(|| {
        anyhow::Error::new(PolicyError::InvalidPolicy(
            "policy version overflow".to_string(),
        ))
    })?;
    let version = i64::try_from(next.version).map_err(|_| {
        anyhow::Error::new(PolicyError::InvalidPolicy(
            "policy version exceeds storage range".to_string(),
        ))
    })?;
    let maximum_derivation_depth = next.maximum_derivation_depth.map(i64::from);
    let allowed_task_types = serde_json::to_string(&next.allowed_task_types)?;
    let denied_task_types = serde_json::to_string(&next.denied_task_types)?;
    let now = Utc::now().timestamp();
    sqlx::query(
        "INSERT INTO memory_influence_policy(
            memory_id, version, state, allowed_task_types, denied_task_types,
            maximum_action_risk, requires_original_source,
            requires_human_confirmation, maximum_derivation_depth,
            updated_by, updated_at
         ) VALUES($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
         ON CONFLICT(memory_id) DO UPDATE SET
            version = excluded.version,
            state = excluded.state,
            allowed_task_types = excluded.allowed_task_types,
            denied_task_types = excluded.denied_task_types,
            maximum_action_risk = excluded.maximum_action_risk,
            requires_original_source = excluded.requires_original_source,
            requires_human_confirmation = excluded.requires_human_confirmation,
            maximum_derivation_depth = excluded.maximum_derivation_depth,
            updated_by = excluded.updated_by,
            updated_at = excluded.updated_at",
    )
    .bind(memory_id)
    .bind(version)
    .bind(next.state.to_string())
    .bind(&allowed_task_types)
    .bind(&denied_task_types)
    .bind(next.maximum_action_risk.to_string())
    .bind(if next.requires_original_source {
        1_i64
    } else {
        0_i64
    })
    .bind(if next.requires_human_confirmation {
        1_i64
    } else {
        0_i64
    })
    .bind(maximum_derivation_depth)
    .bind(&principal.actor)
    .bind(now)
    .execute(&mut *connection)
    .await?;

    let payload = serde_json::json!({
        "actor": principal.actor,
        "authority": principal.authority,
        "new_policy": next,
        "new_version": version,
        "old_policy": current.policy,
        "old_version": request.expected_version,
        "reason": request.reason.trim(),
        "request_id": request.request_id.trim(),
    });
    append_memory_ledger_on_connection(
        connection,
        namespace,
        Some(memory_id),
        "influence_policy_update",
        Some(&principal.actor),
        &payload.to_string(),
        None,
    )
    .await?;

    Ok(MemoryInfluencePolicyRecord {
        memory_id,
        namespace: namespace.to_string(),
        policy: next,
        explicit: true,
        updated_by: Some(principal.actor.clone()),
        updated_at: Some(now),
    })
}

pub async fn update_memory_influence_policy(
    db: &Database,
    memory_id: i64,
    namespace: &str,
    principal: &PolicyPrincipal,
    request: &PolicyMutationRequest,
) -> Result<MemoryInfluencePolicyRecord> {
    let result = async {
        request.validate().map_err(anyhow::Error::new)?;
        let namespace = normalize_namespace(namespace);
        match db.backend {
            Backend::Sqlite => {
                let _write_guard = sqlite_ledger_write_lock().lock().await;
                let mut connection = db.pool.acquire().await?;
                sqlx::query("BEGIN IMMEDIATE")
                    .execute(&mut *connection)
                    .await?;
                match update_memory_influence_policy_on_connection(
                    &mut connection,
                    memory_id,
                    &namespace,
                    principal,
                    request,
                )
                .await
                {
                    Ok(record) => {
                        sqlx::query("COMMIT").execute(&mut *connection).await?;
                        Ok(record)
                    }
                    Err(error) => {
                        let _ = sqlx::query("ROLLBACK").execute(&mut *connection).await;
                        Err(error)
                    }
                }
            }
            Backend::Postgres => {
                let mut transaction = db.pool.begin().await?;
                sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
                    .bind(&namespace)
                    .execute(&mut *transaction)
                    .await?;
                let record = update_memory_influence_policy_on_connection(
                    &mut transaction,
                    memory_id,
                    &namespace,
                    principal,
                    request,
                )
                .await?;
                transaction.commit().await?;
                Ok(record)
            }
        }
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

async fn validate_contradiction_members(
    db: &Database,
    request: &crate::contradiction::CreateContradictionRequest,
    namespace: &str,
) -> Result<()> {
    let ids = request
        .members
        .iter()
        .map(|member| member.memory_id.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let memory_id_column = match db.backend {
        Backend::Sqlite => "m.rowid",
        Backend::Postgres => "m.id",
    };
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT mm.memory_id, mm.namespace, mm.scope, m.project
           FROM memory_meta mm JOIN memories m ON {memory_id_column} = mm.memory_id
          WHERE mm.memory_id IN ({ids})"
    )))
    .fetch_all(&db.pool)
    .await?;
    if rows.len() != request.members.len() {
        return Err(anyhow::Error::new(PolicyError::InvalidPolicy(
            "one or more contradiction members do not exist".to_string(),
        )));
    }
    for row in rows {
        let member_namespace: String = row.get("namespace");
        let scope: String = row.get("scope");
        let project: String = row.get("project");
        if member_namespace != namespace {
            return Err(anyhow::Error::new(PolicyError::InvalidPolicy(
                "contradiction members must share the requested namespace".to_string(),
            )));
        }
        match request.realm.as_str() {
            "user" if scope != "user" => {
                return Err(anyhow::Error::new(PolicyError::InvalidPolicy(
                    "user-realm contradiction members must have user scope".to_string(),
                )))
            }
            "project" if request.project.as_deref() != Some(project.as_str()) => {
                return Err(anyhow::Error::new(PolicyError::InvalidPolicy(
                    "project-realm contradiction members must share the project".to_string(),
                )))
            }
            _ => {}
        }
    }
    Ok(())
}

async fn contradiction_set_on_connection(
    connection: &mut sqlx::AnyConnection,
    id: &str,
    namespace: &str,
) -> Result<crate::contradiction::ContradictionSet> {
    let row = sqlx::query(
        "SELECT id, namespace, realm, project, claim_key, claim_schema_version,
                cardinality, preferred_memory_id, status, resolution_basis,
                resolved_by, version, created_at, updated_at
           FROM contradiction_sets WHERE id = $1 AND namespace = $2",
    )
    .bind(id)
    .bind(namespace)
    .fetch_optional(&mut *connection)
    .await?
    .ok_or_else(|| anyhow::Error::new(PolicyError::ContradictionNotFound { id: id.to_string() }))?;
    let member_rows = sqlx::query(
        "SELECT memory_id, stance FROM contradiction_members
          WHERE contradiction_set_id = $1 ORDER BY memory_id",
    )
    .bind(id)
    .fetch_all(&mut *connection)
    .await?;
    Ok(crate::contradiction::ContradictionSet {
        id: row.get("id"),
        namespace: row.get("namespace"),
        realm: row.get("realm"),
        project: row.try_get("project").ok().flatten(),
        claim_key: row.get("claim_key"),
        claim_schema_version: u32::try_from(row.get::<i64, _>("claim_schema_version"))?,
        cardinality: row.get::<String, _>("cardinality").parse()?,
        preferred_memory_id: row.try_get("preferred_memory_id").ok().flatten(),
        status: row.get::<String, _>("status").parse()?,
        resolution_basis: row.try_get("resolution_basis").ok().flatten(),
        resolved_by: row.try_get("resolved_by").ok().flatten(),
        version: u64::try_from(row.get::<i64, _>("version"))?,
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
        members: member_rows
            .into_iter()
            .map(|member| {
                Ok(crate::contradiction::ContradictionMember {
                    memory_id: member.get("memory_id"),
                    stance: member.get::<String, _>("stance").parse()?,
                })
            })
            .collect::<Result<Vec<_>>>()?,
    })
}

async fn create_contradiction_set_on_connection(
    connection: &mut sqlx::AnyConnection,
    principal: &PolicyPrincipal,
    request: &crate::contradiction::CreateContradictionRequest,
    namespace: &str,
    claim_key: &str,
) -> Result<crate::contradiction::ContradictionSet> {
    let id = uuid::Uuid::new_v4().to_string();
    let now = Utc::now().timestamp();
    sqlx::query(
        "INSERT INTO contradiction_sets(
            id, namespace, realm, project, claim_key, claim_schema_version,
            cardinality, status, version, created_at, updated_at
         ) VALUES($1,$2,$3,$4,$5,$6,$7,'unresolved',1,$8,$9)",
    )
    .bind(&id)
    .bind(namespace)
    .bind(&request.realm)
    .bind(&request.project)
    .bind(claim_key)
    .bind(i64::from(crate::contradiction::CLAIM_SCHEMA_VERSION))
    .bind(request.cardinality.to_string())
    .bind(now)
    .bind(now)
    .execute(&mut *connection)
    .await?;
    for member in &request.members {
        sqlx::query(
            "INSERT INTO contradiction_members(contradiction_set_id, memory_id, stance, created_at)
             VALUES($1,$2,$3,$4)",
        )
        .bind(&id)
        .bind(member.memory_id)
        .bind(member.stance.to_string())
        .bind(now)
        .execute(&mut *connection)
        .await?;
    }
    let payload = serde_json::json!({
        "contradiction_set_id": id,
        "claim_key": claim_key,
        "claim_schema_version": crate::contradiction::CLAIM_SCHEMA_VERSION,
        "cardinality": request.cardinality,
        "realm": request.realm,
        "project": request.project,
        "member_ids": request.members.iter().map(|member| member.memory_id).collect::<Vec<_>>(),
        "reason": request.reason.trim(),
    });
    append_memory_ledger_on_connection(
        connection,
        namespace,
        request.members.first().map(|member| member.memory_id),
        "contradiction_create",
        Some(&principal.actor),
        &payload.to_string(),
        None,
    )
    .await?;
    contradiction_set_on_connection(connection, &id, namespace).await
}

pub async fn create_contradiction_set(
    db: &Database,
    principal: &PolicyPrincipal,
    request: &crate::contradiction::CreateContradictionRequest,
    namespace: &str,
    claim_key: &str,
) -> Result<crate::contradiction::ContradictionSet> {
    let result = async {
        validate_contradiction_members(db, request, namespace).await?;
        match db.backend {
            Backend::Sqlite => {
                let _guard = sqlite_ledger_write_lock().lock().await;
                let mut connection = db.pool.acquire().await?;
                sqlx::query("BEGIN IMMEDIATE")
                    .execute(&mut *connection)
                    .await?;
                match create_contradiction_set_on_connection(
                    &mut connection,
                    principal,
                    request,
                    namespace,
                    claim_key,
                )
                .await
                {
                    Ok(set) => {
                        sqlx::query("COMMIT").execute(&mut *connection).await?;
                        Ok(set)
                    }
                    Err(error) => {
                        let _ = sqlx::query("ROLLBACK").execute(&mut *connection).await;
                        Err(error)
                    }
                }
            }
            Backend::Postgres => {
                let mut tx = db.pool.begin().await?;
                sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
                    .bind(namespace)
                    .execute(&mut *tx)
                    .await?;
                let set = create_contradiction_set_on_connection(
                    &mut tx, principal, request, namespace, claim_key,
                )
                .await?;
                tx.commit().await?;
                Ok(set)
            }
        }
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

pub async fn get_contradiction_set(
    db: &Database,
    id: &str,
    namespace: &str,
) -> Result<crate::contradiction::ContradictionSet> {
    let mut connection = db.pool.acquire().await?;
    contradiction_set_on_connection(&mut connection, id, namespace).await
}

pub async fn contradiction_sets_for_memory(
    db: &Database,
    memory_id: i64,
    namespace: &str,
) -> Result<Vec<crate::contradiction::ContradictionSet>> {
    let rows = sqlx::query(
        "SELECT cs.id
           FROM contradiction_sets cs
           JOIN contradiction_members cm ON cm.contradiction_set_id=cs.id
          WHERE cm.memory_id=$1 AND cs.namespace=$2
          ORDER BY cs.updated_at DESC, cs.id",
    )
    .bind(memory_id)
    .bind(normalize_namespace(namespace))
    .fetch_all(&db.pool)
    .await?;
    let mut sets = Vec::with_capacity(rows.len());
    let mut connection = db.pool.acquire().await?;
    for row in rows {
        sets.push(
            contradiction_set_on_connection(
                &mut connection,
                &row.get::<String, _>("id"),
                namespace,
            )
            .await?,
        );
    }
    Ok(sets)
}

pub async fn contradiction_status(db: &Database) -> Result<serde_json::Value> {
    let rows =
        sqlx::query("SELECT status, COUNT(*) AS count FROM contradiction_sets GROUP BY status")
            .fetch_all(&db.pool)
            .await?;
    let mut statuses = std::collections::BTreeMap::new();
    for row in rows {
        statuses.insert(row.get::<String, _>("status"), row.get::<i64, _>("count"));
    }
    Ok(serde_json::json!({
        "total": statuses.values().sum::<i64>(),
        "unresolved": statuses.get("unresolved").copied().unwrap_or(0),
        "statuses": statuses,
    }))
}

async fn update_contradiction_set_on_connection(
    connection: &mut sqlx::AnyConnection,
    principal: &PolicyPrincipal,
    id: &str,
    namespace: &str,
    request: &crate::contradiction::UpdateContradictionRequest,
) -> Result<crate::contradiction::ContradictionSet> {
    let current = contradiction_set_on_connection(connection, id, namespace).await?;
    if current.version != request.expected_version {
        return Err(anyhow::Error::new(PolicyError::VersionConflict {
            expected: request.expected_version,
            actual: current.version,
        }));
    }
    if matches!(
        request.status,
        crate::contradiction::ContradictionStatus::Preferred
            | crate::contradiction::ContradictionStatus::Resolved
    ) && request.preferred_memory_id.is_none()
    {
        return Err(anyhow::Error::new(PolicyError::InvalidPolicy(
            "preferred and resolved states require a preferred memory".to_string(),
        )));
    }
    if let Some(preferred) = request.preferred_memory_id {
        if !current
            .members
            .iter()
            .any(|member| member.memory_id == preferred)
        {
            return Err(anyhow::Error::new(PolicyError::InvalidPolicy(
                "preferred memory must be a contradiction-set member".to_string(),
            )));
        }
    }
    let next_version = current
        .version
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("version overflow"))?;
    let now = Utc::now().timestamp();
    sqlx::query(
        "UPDATE contradiction_sets
            SET preferred_memory_id=$1, status=$2, resolution_basis=$3,
                resolved_by=$4, version=$5, updated_at=$6
          WHERE id=$7 AND namespace=$8",
    )
    .bind(request.preferred_memory_id)
    .bind(request.status.to_string())
    .bind(request.basis.trim())
    .bind(&principal.actor)
    .bind(i64::try_from(next_version)?)
    .bind(now)
    .bind(id)
    .bind(namespace)
    .execute(&mut *connection)
    .await?;
    let payload = serde_json::json!({
        "contradiction_set_id": id,
        "old_status": current.status,
        "new_status": request.status,
        "old_version": current.version,
        "new_version": next_version,
        "preferred_memory_id": request.preferred_memory_id,
        "basis": request.basis.trim(),
    });
    append_memory_ledger_on_connection(
        connection,
        namespace,
        request
            .preferred_memory_id
            .or_else(|| current.members.first().map(|member| member.memory_id)),
        "contradiction_update",
        Some(&principal.actor),
        &payload.to_string(),
        None,
    )
    .await?;
    contradiction_set_on_connection(connection, id, namespace).await
}

pub async fn update_contradiction_set(
    db: &Database,
    principal: &PolicyPrincipal,
    id: &str,
    namespace: &str,
    request: &crate::contradiction::UpdateContradictionRequest,
) -> Result<crate::contradiction::ContradictionSet> {
    let result = async {
        match db.backend {
            Backend::Sqlite => {
                let _guard = sqlite_ledger_write_lock().lock().await;
                let mut connection = db.pool.acquire().await?;
                sqlx::query("BEGIN IMMEDIATE")
                    .execute(&mut *connection)
                    .await?;
                match update_contradiction_set_on_connection(
                    &mut connection,
                    principal,
                    id,
                    namespace,
                    request,
                )
                .await
                {
                    Ok(set) => {
                        sqlx::query("COMMIT").execute(&mut *connection).await?;
                        Ok(set)
                    }
                    Err(error) => {
                        let _ = sqlx::query("ROLLBACK").execute(&mut *connection).await;
                        Err(error)
                    }
                }
            }
            Backend::Postgres => {
                let mut tx = db.pool.begin().await?;
                sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
                    .bind(namespace)
                    .execute(&mut *tx)
                    .await?;
                let set = update_contradiction_set_on_connection(
                    &mut tx, principal, id, namespace, request,
                )
                .await?;
                tx.commit().await?;
                Ok(set)
            }
        }
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

pub async fn ensure_graph_contradiction_set(
    db: &Database,
    namespace: &str,
    realm: &str,
    project: Option<&str>,
    claim_key: &str,
    memory_ids: &[i64],
) -> Result<String> {
    let namespace = normalize_namespace(namespace);
    let now = Utc::now().timestamp();
    let proposed_id = uuid::Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO contradiction_sets(
            id, namespace, realm, project, claim_key, claim_schema_version,
            cardinality, status, version, created_at, updated_at
         ) VALUES($1,$2,$3,$4,$5,$6,'single','unresolved',1,$7,$8)
         ON CONFLICT DO NOTHING",
    )
    .bind(&proposed_id)
    .bind(&namespace)
    .bind(realm)
    .bind(project)
    .bind(claim_key)
    .bind(i64::from(crate::contradiction::CLAIM_SCHEMA_VERSION))
    .bind(now)
    .bind(now)
    .execute(&db.pool)
    .await?;
    let row = sqlx::query(
        "SELECT id FROM contradiction_sets
          WHERE namespace=$1 AND realm=$2 AND COALESCE(project, '')=COALESCE($3, '')
            AND claim_key=$4",
    )
    .bind(&namespace)
    .bind(realm)
    .bind(project)
    .bind(claim_key)
    .fetch_one(&db.pool)
    .await?;
    let id: String = row.get("id");
    let mut inserted = 0_u64;
    for memory_id in memory_ids {
        inserted += sqlx::query(
            "INSERT INTO contradiction_members(contradiction_set_id, memory_id, stance, created_at)
             VALUES($1,$2,'competing',$3) ON CONFLICT DO NOTHING",
        )
        .bind(&id)
        .bind(memory_id)
        .bind(now)
        .execute(&db.pool)
        .await?
        .rows_affected();
    }
    if inserted > 0 {
        sqlx::query(
            "UPDATE contradiction_sets SET status='unresolved', preferred_memory_id=NULL,
                    resolution_basis=NULL, resolved_by=NULL, version=version+1, updated_at=$1
              WHERE id=$2 AND id<>$3",
        )
        .bind(now)
        .bind(&id)
        .bind(&proposed_id)
        .execute(&db.pool)
        .await?;
        let payload = serde_json::json!({
            "contradiction_set_id": id,
            "claim_key": claim_key,
            "member_ids": memory_ids,
            "detector": "graph_reconciliation_v1",
        });
        append_memory_ledger(
            db,
            &namespace,
            memory_ids.first().copied(),
            "contradiction_detected",
            Some("ironmem:graph-reconciler"),
            &payload.to_string(),
        )
        .await?;
    }
    Ok(id)
}

pub async fn append_memory_ledger(
    db: &Database,
    namespace: &str,
    memory_id: Option<i64>,
    op_type: &str,
    actor: Option<&str>,
    payload: &str,
) -> Result<String> {
    append_memory_ledger_with_expected_head(db, namespace, memory_id, op_type, actor, payload, None)
        .await
}

async fn append_memory_ledger_with_expected_head(
    db: &Database,
    namespace: &str,
    memory_id: Option<i64>,
    op_type: &str,
    actor: Option<&str>,
    payload: &str,
    expected_prev_hash: Option<&str>,
) -> Result<String> {
    let namespace = normalize_namespace(namespace);
    match db.backend {
        Backend::Sqlite => {
            // SQLite has no row-level SELECT FOR UPDATE. BEGIN IMMEDIATE obtains
            // the write reservation before reading the head, so another process
            // cannot read the same head and append a sibling branch.
            let _write_guard = sqlite_ledger_write_lock().lock().await;
            let mut conn = db.pool.acquire().await?;
            sqlx::query("BEGIN IMMEDIATE").execute(&mut *conn).await?;
            match append_memory_ledger_on_connection(
                &mut conn,
                &namespace,
                memory_id,
                op_type,
                actor,
                payload,
                expected_prev_hash,
            )
            .await
            {
                Ok(entry_hash) => {
                    sqlx::query("COMMIT").execute(&mut *conn).await?;
                    Ok(entry_hash)
                }
                Err(error) => {
                    let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
                    Err(error)
                }
            }
        }
        Backend::Postgres => {
            let mut tx = db.pool.begin().await?;
            // Serialize only this namespace. hashtextextended provides a stable
            // 64-bit advisory-lock key without blocking unrelated tenants.
            sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
                .bind(&namespace)
                .execute(&mut *tx)
                .await?;
            let entry_hash = append_memory_ledger_on_connection(
                &mut tx,
                &namespace,
                memory_id,
                op_type,
                actor,
                payload,
                expected_prev_hash,
            )
            .await?;
            tx.commit().await?;
            Ok(entry_hash)
        }
    }
}

pub(crate) async fn append_memory_ledger_on_connection(
    conn: &mut sqlx::AnyConnection,
    namespace: &str,
    memory_id: Option<i64>,
    op_type: &str,
    actor: Option<&str>,
    payload: &str,
    expected_prev_hash: Option<&str>,
) -> Result<String> {
    let row = sqlx::query(
        "SELECT entry_hash FROM memory_ledger
         WHERE namespace = $1
         ORDER BY id DESC LIMIT 1",
    )
    .bind(namespace)
    .fetch_optional(&mut *conn)
    .await?;
    let prev_hash = row.and_then(|r| r.try_get::<String, _>("entry_hash").ok());
    if let Some(expected) = expected_prev_hash {
        anyhow::ensure!(
            prev_hash.as_deref() == Some(expected),
            "ledger head changed while migration evidence was being prepared"
        );
    }
    let now = Utc::now().timestamp();
    let entry_hash = ledger_entry_hash(
        prev_hash.as_deref(),
        namespace,
        memory_id,
        op_type,
        actor,
        payload,
        now,
    );
    sqlx::query(
        "INSERT INTO memory_ledger(namespace, memory_id, op_type, actor, prev_hash, entry_hash, payload, created_at)
         VALUES($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(namespace)
    .bind(memory_id)
    .bind(op_type)
    .bind(actor)
    .bind(prev_hash.as_deref())
    .bind(&entry_hash)
    .bind(payload)
    .bind(now)
    .execute(&mut *conn)
    .await?;
    Ok(entry_hash)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryLedgerEpoch {
    pub namespace: String,
    pub epoch: i64,
    pub start_entry_id: i64,
    pub start_entry_hash: String,
    pub evidence_sha256: String,
    pub prior_entry_count: i64,
    pub created_at: i64,
}

/// Atomically append the forward-only migration genesis and register its epoch.
/// Either both records commit or neither does.
pub async fn append_memory_ledger_migration(
    db: &Database,
    namespace: &str,
    actor: &str,
    payload: &str,
    expected_prev_hash: &str,
    evidence_sha256: &str,
    prior_entry_count: i64,
) -> Result<MemoryLedgerEpoch> {
    let namespace = normalize_namespace(namespace);
    match db.backend {
        Backend::Sqlite => {
            let _write_guard = sqlite_ledger_write_lock().lock().await;
            let mut conn = db.pool.acquire().await?;
            sqlx::query("BEGIN IMMEDIATE").execute(&mut *conn).await?;
            let result = async {
                let entry_hash = append_memory_ledger_on_connection(
                    &mut conn,
                    &namespace,
                    None,
                    "migration_genesis",
                    Some(actor),
                    payload,
                    Some(expected_prev_hash),
                )
                .await?;
                record_memory_ledger_epoch_on_connection(
                    &mut conn,
                    &namespace,
                    &entry_hash,
                    evidence_sha256,
                    prior_entry_count,
                )
                .await
            }
            .await;
            match result {
                Ok(epoch) => {
                    sqlx::query("COMMIT").execute(&mut *conn).await?;
                    Ok(epoch)
                }
                Err(error) => {
                    let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
                    Err(error)
                }
            }
        }
        Backend::Postgres => {
            let mut tx = db.pool.begin().await?;
            sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
                .bind(&namespace)
                .execute(&mut *tx)
                .await?;
            let entry_hash = append_memory_ledger_on_connection(
                &mut tx,
                &namespace,
                None,
                "migration_genesis",
                Some(actor),
                payload,
                Some(expected_prev_hash),
            )
            .await?;
            let epoch = record_memory_ledger_epoch_on_connection(
                &mut tx,
                &namespace,
                &entry_hash,
                evidence_sha256,
                prior_entry_count,
            )
            .await?;
            tx.commit().await?;
            Ok(epoch)
        }
    }
}

async fn record_memory_ledger_epoch_on_connection(
    conn: &mut sqlx::AnyConnection,
    namespace: &str,
    start_entry_hash: &str,
    evidence_sha256: &str,
    prior_entry_count: i64,
) -> Result<MemoryLedgerEpoch> {
    let row = sqlx::query("SELECT id FROM memory_ledger WHERE entry_hash = $1")
        .bind(start_entry_hash)
        .fetch_one(&mut *conn)
        .await?;
    let start_entry_id: i64 = row.get("id");
    let row = sqlx::query(
        "SELECT COALESCE(MAX(epoch), 0) + 1 AS next_epoch
         FROM memory_ledger_epochs WHERE namespace = $1",
    )
    .bind(namespace)
    .fetch_one(&mut *conn)
    .await?;
    let epoch: i64 = row.get("next_epoch");
    let created_at = Utc::now().timestamp();
    sqlx::query(
        "INSERT INTO memory_ledger_epochs
         (namespace,epoch,start_entry_id,start_entry_hash,evidence_sha256,prior_entry_count,created_at)
         VALUES($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(namespace)
    .bind(epoch)
    .bind(start_entry_id)
    .bind(start_entry_hash)
    .bind(evidence_sha256)
    .bind(prior_entry_count)
    .bind(created_at)
    .execute(&mut *conn)
    .await?;
    Ok(MemoryLedgerEpoch {
        namespace: namespace.to_string(),
        epoch,
        start_entry_id,
        start_entry_hash: start_entry_hash.to_string(),
        evidence_sha256: evidence_sha256.to_string(),
        prior_entry_count,
        created_at,
    })
}

pub async fn latest_memory_ledger_epoch(
    db: &Database,
    namespace: &str,
) -> Result<Option<MemoryLedgerEpoch>> {
    let row = sqlx::query(
        "SELECT namespace,epoch,start_entry_id,start_entry_hash,evidence_sha256,prior_entry_count,created_at
         FROM memory_ledger_epochs WHERE namespace = $1 ORDER BY epoch DESC LIMIT 1",
    )
    .bind(normalize_namespace(namespace))
    .fetch_optional(&db.pool)
    .await?;
    Ok(row.map(|r| MemoryLedgerEpoch {
        namespace: r.get("namespace"),
        epoch: r.get("epoch"),
        start_entry_id: r.get("start_entry_id"),
        start_entry_hash: r.get("start_entry_hash"),
        evidence_sha256: r.get("evidence_sha256"),
        prior_entry_count: r.get("prior_entry_count"),
        created_at: r.get("created_at"),
    }))
}

pub async fn latest_ledger_hash(db: &Database, namespace: &str) -> Result<Option<String>> {
    let row = sqlx::query(
        "SELECT entry_hash FROM memory_ledger
         WHERE namespace = $1
         ORDER BY id DESC LIMIT 1",
    )
    .bind(normalize_namespace(namespace))
    .fetch_optional(&db.pool)
    .await?;
    Ok(row.and_then(|r| r.try_get::<String, _>("entry_hash").ok()))
}

/// Full audit trail for one memory (id ASC). Used by the eval governance
/// cluster and exposed for lineage/compliance inspection.
pub async fn memory_ledger_for_memory(
    db: &Database,
    memory_id: i64,
) -> Result<Vec<MemoryLedgerEntry>> {
    let rows = sqlx::query(
        "SELECT id, namespace, memory_id, op_type, actor, prev_hash, entry_hash, payload, created_at
         FROM memory_ledger WHERE memory_id = $1 ORDER BY id ASC",
    )
    .bind(memory_id)
    .fetch_all(&db.pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| MemoryLedgerEntry {
            id: r.get("id"),
            namespace: r.get("namespace"),
            memory_id: r.try_get::<Option<i64>, _>("memory_id").ok().flatten(),
            op_type: r.get("op_type"),
            actor: r.try_get::<Option<String>, _>("actor").ok().flatten(),
            prev_hash: r.try_get::<Option<String>, _>("prev_hash").ok().flatten(),
            entry_hash: r.get("entry_hash"),
            payload: r.get("payload"),
            created_at: r.get("created_at"),
        })
        .collect())
}

/// All ledger entries in a namespace, ordered by insertion (id ASC). Used by
/// the compliance report's chain verification and the storage conformance
/// suite.
pub async fn memory_ledger_for_namespace(
    db: &Database,
    namespace: &str,
) -> Result<Vec<MemoryLedgerEntry>> {
    let namespace = normalize_namespace(namespace);
    let rows = sqlx::query(
        "SELECT id, namespace, memory_id, op_type, actor, prev_hash, entry_hash, payload, created_at
         FROM memory_ledger WHERE namespace = $1 ORDER BY id ASC",
    )
    .bind(&namespace)
    .fetch_all(&db.pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| MemoryLedgerEntry {
            id: r.get("id"),
            namespace: r.get("namespace"),
            memory_id: r.try_get::<Option<i64>, _>("memory_id").ok().flatten(),
            op_type: r.get("op_type"),
            actor: r.try_get::<Option<String>, _>("actor").ok().flatten(),
            prev_hash: r.try_get::<Option<String>, _>("prev_hash").ok().flatten(),
            entry_hash: r.get("entry_hash"),
            payload: r.get("payload"),
            created_at: r.get("created_at"),
        })
        .collect())
}

/// Distinct namespaces present in the ledger, insertion-ordered.
pub async fn list_ledger_namespaces(db: &Database) -> Result<Vec<String>> {
    let rows = sqlx::query("SELECT DISTINCT namespace FROM memory_ledger ORDER BY namespace ASC")
        .fetch_all(&db.pool)
        .await?;
    Ok(rows.into_iter().map(|r| r.get("namespace")).collect())
}

#[derive(Debug, Clone, Serialize)]
pub struct GovernanceInventoryRow {
    pub namespace: String,
    pub classification: String,
    pub consent_state: Option<String>,
    pub total: i64,
    pub legal_holds: i64,
    pub tombstoned: i64,
    pub with_expiry: i64,
    pub with_retention_policy: i64,
}

/// Per-(namespace, classification, consent) inventory of governed memories —
/// the counts an EU AI Act Art. 12 record-keeping section is built from.
pub async fn governance_inventory(db: &Database) -> Result<Vec<GovernanceInventoryRow>> {
    let rows = sqlx::query(
        "SELECT COALESCE(namespace, 'local') AS ns,
                COALESCE(classification, 'internal') AS cls,
                consent_state,
                COUNT(*) AS total,
                SUM(CASE WHEN legal_hold <> 0 THEN 1 ELSE 0 END) AS legal_holds,
                SUM(CASE WHEN tombstoned_at IS NOT NULL THEN 1 ELSE 0 END) AS tombstoned,
                SUM(CASE WHEN expires_at IS NOT NULL THEN 1 ELSE 0 END) AS with_expiry,
                SUM(CASE WHEN retention_policy_id IS NOT NULL THEN 1 ELSE 0 END)
                    AS with_retention_policy
         FROM memory_meta
         GROUP BY ns, cls, consent_state
         ORDER BY ns ASC, cls ASC",
    )
    .fetch_all(&db.pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| GovernanceInventoryRow {
            namespace: r.get("ns"),
            classification: r.get("cls"),
            consent_state: r
                .try_get::<Option<String>, _>("consent_state")
                .ok()
                .flatten(),
            total: r.try_get("total").unwrap_or(0),
            legal_holds: r.try_get("legal_holds").unwrap_or(0),
            tombstoned: r.try_get("tombstoned").unwrap_or(0),
            with_expiry: r.try_get("with_expiry").unwrap_or(0),
            with_retention_policy: r.try_get("with_retention_policy").unwrap_or(0),
        })
        .collect())
}

/// Store-wide evidence-lineage totals used by compliance output and migration
/// verification. Counts are derived only from memory_meta, so they are
/// identical for SQLite FTS rowids and Postgres memory ids.
pub async fn evidence_inventory(db: &Database) -> Result<EvidenceInventory> {
    let row = sqlx::query(
        "SELECT COUNT(*) AS memories,
                (SELECT COUNT(DISTINCT evidence_root_id) FROM memory_evidence_roots)
                    AS independent_roots,
                SUM(CASE WHEN derivation_depth = 0 THEN 1 ELSE 0 END) AS direct_memories,
                SUM(CASE WHEN derivation_depth > 0 THEN 1 ELSE 0 END) AS derived_memories,
                COALESCE(MAX(derivation_depth), 0) AS maximum_derivation_depth,
                SUM(CASE WHEN evidence_root_id IS NULL OR evidence_root_id = '' THEN 1 ELSE 0 END)
                    AS missing_roots
         FROM memory_meta",
    )
    .fetch_one(&db.pool)
    .await?;
    Ok(EvidenceInventory {
        memories: row.try_get("memories").unwrap_or(0),
        independent_roots: row.try_get("independent_roots").unwrap_or(0),
        direct_memories: row.try_get("direct_memories").unwrap_or(0),
        derived_memories: row.try_get("derived_memories").unwrap_or(0),
        maximum_derivation_depth: row.try_get("maximum_derivation_depth").unwrap_or(0),
        missing_roots: row.try_get("missing_roots").unwrap_or(0),
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct InjectionEventInfo {
    pub project: String,
    pub session_id: Option<String>,
    pub rank: i64,
    pub query: Option<String>,
    pub created_at: i64,
}

/// Every recorded injection of `memory_id` into an agent context — the
/// memory→action lineage half of the audit trail (the ledger is the write
/// half). Most recent first.
pub async fn injection_events_for_memory(
    db: &Database,
    memory_id: i64,
    limit: i64,
) -> Result<Vec<InjectionEventInfo>> {
    let rows = sqlx::query(
        "SELECT project, session_id, rank, query, created_at
         FROM injection_events WHERE memory_id = $1
         ORDER BY created_at DESC, id DESC LIMIT $2",
    )
    .bind(memory_id)
    .bind(limit)
    .fetch_all(&db.pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| InjectionEventInfo {
            project: r.get("project"),
            session_id: r.try_get::<Option<String>, _>("session_id").ok().flatten(),
            rank: r.try_get("rank").unwrap_or(0),
            query: r.try_get::<Option<String>, _>("query").ok().flatten(),
            created_at: r.try_get("created_at").unwrap_or(0),
        })
        .collect())
}

pub async fn get_memory_by_id_any_namespace(db: &Database, id: i64) -> Result<Option<Memory>> {
    let query_str = match db.backend {
        Backend::Sqlite => {
            "SELECT rowid as id, project, session_id, summary, tags, created_at
             FROM memories WHERE rowid = $1"
        }
        Backend::Postgres => {
            "SELECT id, project, session_id, summary, tags, created_at
             FROM memories WHERE id = $1"
        }
    };
    let row: Option<sqlx::any::AnyRow> = sqlx::query(query_str)
        .bind(id)
        .fetch_optional(&db.pool)
        .await?;
    Ok(row.map(|r| Memory {
        id: r.get("id"),
        project: r.get("project"),
        session_id: r.get("session_id"),
        summary: r.get("summary"),
        tags: r.try_get("tags").ok().flatten(),
        created_at: r.get("created_at"),
    }))
}

/// Memory ids whose recorded `event_time` contains `needle` (typically a year),
/// scoped to `project` when given, most-recent first and capped at `limit`.
/// Undated memories (NULL event_time) never match, so this signal is purely
/// additive to keyword/vector retrieval. Powers the time-aware retrieval boost.
pub async fn memories_by_event_time(
    db: &Database,
    project: Option<&str>,
    needle: &str,
    limit: usize,
) -> Result<Vec<i64>> {
    let id_col = match db.backend {
        Backend::Sqlite => "m.rowid",
        Backend::Postgres => "m.id",
    };
    let like = format!("%{needle}%");
    let rows: Vec<sqlx::any::AnyRow> = match project {
        Some(p) => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT {id_col} AS id FROM memories m
                 JOIN memory_meta mm ON mm.memory_id = {id_col}
                 WHERE mm.event_time LIKE $1 AND m.project = $2
                 ORDER BY m.created_at DESC LIMIT $3"
            )))
            .bind(&like)
            .bind(p)
            .bind(limit as i64)
            .fetch_all(&db.pool)
            .await?
        }
        None => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT {id_col} AS id FROM memories m
                 JOIN memory_meta mm ON mm.memory_id = {id_col}
                 WHERE mm.event_time LIKE $1
                 ORDER BY m.created_at DESC LIMIT $2"
            )))
            .bind(&like)
            .bind(limit as i64)
            .fetch_all(&db.pool)
            .await?
        }
    };
    Ok(rows.into_iter().map(|r| r.get::<i64, _>("id")).collect())
}

/// Date-bearing memories for temporal event lookup. Unlike
/// [`memories_by_event_time`], this does not require the query to name a year:
/// LoCoMo-style questions usually ask "when did event X happen?", so the answer
/// date lives in the memory, not the query. Retrieval scores these rows by event
/// term overlap and kind.
pub async fn dated_memories(
    db: &Database,
    project: Option<&str>,
    limit: usize,
) -> Result<Vec<DatedMemory>> {
    let id_col = match db.backend {
        Backend::Sqlite => "m.rowid",
        Backend::Postgres => "m.id",
    };
    let select = format!(
        "SELECT {id_col} AS id, m.project, m.session_id, m.summary, m.tags,
                m.created_at, COALESCE(mm.kind, 'session') AS kind,
                mm.event_time AS event_time
         FROM memories m
         JOIN memory_meta mm ON mm.memory_id = {id_col}
         WHERE mm.event_time IS NOT NULL AND TRIM(mm.event_time) <> ''"
    );
    let rows: Vec<sqlx::any::AnyRow> = match project {
        Some(p) => {
            let sql = format!("{select} AND m.project = $1 ORDER BY m.created_at DESC LIMIT $2");
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(p)
                .bind(limit as i64)
                .fetch_all(&db.pool)
                .await?
        }
        None => {
            let sql = format!("{select} ORDER BY m.created_at DESC LIMIT $1");
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(limit as i64)
                .fetch_all(&db.pool)
                .await?
        }
    };
    Ok(rows
        .into_iter()
        .map(|r| DatedMemory {
            memory: Memory {
                id: r.get("id"),
                project: r.get("project"),
                session_id: r.get("session_id"),
                summary: r.get("summary"),
                tags: r.try_get("tags").ok().flatten(),
                created_at: r.get("created_at"),
            },
            kind: r
                .try_get::<Option<String>, _>("kind")
                .ok()
                .flatten()
                .unwrap_or_else(|| "session".to_string()),
            event_time: r
                .try_get::<Option<String>, _>("event_time")
                .ok()
                .flatten()
                .unwrap_or_default(),
        })
        .collect())
}

/// Index a memory under an entity (proper noun). The entity is split into word
/// tokens, lowercased, and stored one row per token (≥3 chars) so a single-token
/// query resolves any token of a multi-word entity ("York" of "New York").
/// Duplicate tokens within one call are collapsed.
pub async fn insert_memory_entity(db: &Database, memory_id: i64, entity: &str) -> Result<()> {
    let result = async {
        let mut seen = std::collections::HashSet::new();
        for tok in entity.split(|c: char| !c.is_alphanumeric()) {
            let t = tok.to_lowercase();
            if t.chars().count() < 3 || !seen.insert(t.clone()) {
                continue;
            }
            sqlx::query("INSERT INTO memory_entities(memory_id, entity) VALUES($1, $2)")
                .bind(memory_id)
                .bind(&t)
                .execute(&db.pool)
                .await?;
        }
        Ok(())
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

/// Memory ids indexed under `entity` (matched case-insensitively against a single
/// normalized token), scoped to `project` when given, most-recent first and
/// capped at `limit`. Powers the entity-aware retrieval signal.
pub async fn memories_for_entity(
    db: &Database,
    project: Option<&str>,
    entity: &str,
    limit: usize,
) -> Result<Vec<i64>> {
    let ordinary = crate::reliability::scope("m.project");
    let needle = entity.trim().to_lowercase();
    if needle.chars().count() < 3 {
        return Ok(Vec::new());
    }
    let id_col = match db.backend {
        Backend::Sqlite => "m.rowid",
        Backend::Postgres => "m.id",
    };
    let rows: Vec<sqlx::any::AnyRow> = match project {
        Some(p) => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT {id_col} AS id, m.created_at AS ca
                 FROM memories m JOIN memory_entities me ON me.memory_id = {id_col}
                 WHERE {ordinary} AND me.entity = $1 AND m.project = $2
                 GROUP BY {id_col}, m.created_at
                 ORDER BY ca DESC LIMIT $3"
            )))
            .bind(&needle)
            .bind(p)
            .bind(limit as i64)
            .fetch_all(&db.pool)
            .await?
        }
        None => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT {id_col} AS id, m.created_at AS ca
                 FROM memories m JOIN memory_entities me ON me.memory_id = {id_col}
                 WHERE {ordinary} AND me.entity = $1
                 GROUP BY {id_col}, m.created_at
                 ORDER BY ca DESC LIMIT $2"
            )))
            .bind(&needle)
            .bind(limit as i64)
            .fetch_all(&db.pool)
            .await?
        }
    };
    Ok(rows.into_iter().map(|r| r.get::<i64, _>("id")).collect())
}

fn normalize_graph_text(value: &str) -> String {
    value
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(|t| t.to_lowercase())
        .collect::<Vec<_>>()
        .join(" ")
}

fn normalize_relation(value: &str) -> String {
    normalize_graph_text(value).replace(' ', "_")
}

fn is_current_state_relation(relation_norm: &str) -> bool {
    relation_norm.starts_with("current_")
        || matches!(
            relation_norm,
            "is" | "status"
                | "state"
                | "role"
                | "location"
                | "works_at"
                | "lives_at"
                | "assigned_to"
                | "owner"
                | "primary"
        )
}

fn memory_edge_from_row(r: sqlx::any::AnyRow) -> MemoryEdge {
    MemoryEdge {
        id: r.get("id"),
        project: r.get("project"),
        memory_id: r.get("memory_id"),
        source: r.get("source"),
        relation: r.get("relation"),
        target: r.get("target"),
        valid_from: r.try_get("valid_from").ok().flatten(),
        valid_until: r.try_get("valid_until").ok().flatten(),
        observed_at: r.get("observed_at"),
        confidence: r.try_get::<f64, _>("confidence").unwrap_or(0.5),
        superseded_by: r.try_get("superseded_by").ok().flatten(),
        superseded_reason: r.try_get("superseded_reason").ok().flatten(),
        created_at: r.get("created_at"),
    }
}

/// Insert a temporal graph edge derived from a memory/fact and reconcile older
/// active edges in-place. Reconciliation never deletes history:
/// - exact older duplicates are marked `duplicate`;
/// - older active current-state edges for the same source+relation but a
///   different target are marked `current_state_update` and closed with
///   `valid_until`.
pub async fn insert_memory_edge(db: &Database, edge: &NewMemoryEdge) -> Result<i64> {
    let result = async {
        let source_norm = normalize_graph_text(&edge.source);
        let relation_norm = normalize_relation(&edge.relation);
        let target_norm = normalize_graph_text(&edge.target);
        if source_norm.is_empty() || relation_norm.is_empty() || target_norm.is_empty() {
            anyhow::bail!("memory edge source, relation, and target must not be empty");
        }

        let now = Utc::now().timestamp();
        let confidence = edge.confidence.clamp(0.0, 1.0);
        let id = match db.backend {
            Backend::Sqlite => {
                let mut conn = db.pool.acquire().await?;
                sqlx::query(
                    "INSERT INTO memory_edges
                 (project, memory_id, source, source_norm, relation, relation_norm,
                  target, target_norm, valid_from, valid_until, observed_at,
                  confidence, created_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
                )
                .bind(&edge.project)
                .bind(edge.memory_id)
                .bind(edge.source.trim())
                .bind(&source_norm)
                .bind(edge.relation.trim())
                .bind(&relation_norm)
                .bind(edge.target.trim())
                .bind(&target_norm)
                .bind(edge.valid_from.as_deref())
                .bind(edge.valid_until.as_deref())
                .bind(now)
                .bind(confidence)
                .bind(now)
                .execute(&mut *conn)
                .await?;

                let row: sqlx::any::AnyRow = sqlx::query("SELECT last_insert_rowid() AS id")
                    .fetch_one(&mut *conn)
                    .await?;
                row.get("id")
            }
            Backend::Postgres => {
                let row: sqlx::any::AnyRow = sqlx::query(
                    "INSERT INTO memory_edges
                 (project, memory_id, source, source_norm, relation, relation_norm,
                  target, target_norm, valid_from, valid_until, observed_at,
                  confidence, created_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
                 RETURNING id",
                )
                .bind(&edge.project)
                .bind(edge.memory_id)
                .bind(edge.source.trim())
                .bind(&source_norm)
                .bind(edge.relation.trim())
                .bind(&relation_norm)
                .bind(edge.target.trim())
                .bind(&target_norm)
                .bind(edge.valid_from.as_deref())
                .bind(edge.valid_until.as_deref())
                .bind(now)
                .bind(confidence)
                .bind(now)
                .fetch_one(&db.pool)
                .await?;
                row.get("id")
            }
        };

        reconcile_inserted_memory_edge(
            db,
            id,
            edge,
            &source_norm,
            &relation_norm,
            &target_norm,
            now,
        )
        .await?;
        Ok(id)
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

async fn reconcile_inserted_memory_edge(
    db: &Database,
    new_id: i64,
    edge: &NewMemoryEdge,
    source_norm: &str,
    relation_norm: &str,
    target_norm: &str,
    observed_at: i64,
) -> Result<()> {
    detect_graph_contradiction(db, edge, source_norm, relation_norm, target_norm).await?;
    sqlx::query(
        "UPDATE memory_edges
         SET superseded_by = $1, superseded_reason = 'duplicate'
         WHERE project = $2
           AND source_norm = $3
           AND relation_norm = $4
           AND target_norm = $5
           AND COALESCE(valid_from, '') = COALESCE($6, '')
           AND id <> $1
           AND superseded_by IS NULL",
    )
    .bind(new_id)
    .bind(&edge.project)
    .bind(source_norm)
    .bind(relation_norm)
    .bind(target_norm)
    .bind(edge.valid_from.as_deref())
    .execute(&db.pool)
    .await?;

    if edge.valid_until.is_none() && is_current_state_relation(relation_norm) {
        let closes_at = edge
            .valid_from
            .clone()
            .unwrap_or_else(|| observed_at.to_string());
        sqlx::query(
            "UPDATE memory_edges
             SET superseded_by = $1,
                 superseded_reason = 'current_state_update',
                 valid_until = COALESCE(valid_until, $2)
             WHERE project = $3
               AND source_norm = $4
               AND relation_norm = $5
               AND target_norm <> $6
               AND id <> $1
               AND superseded_by IS NULL",
        )
        .bind(new_id)
        .bind(closes_at)
        .bind(&edge.project)
        .bind(source_norm)
        .bind(relation_norm)
        .bind(target_norm)
        .execute(&db.pool)
        .await?;
    }

    Ok(())
}

async fn detect_graph_contradiction(
    db: &Database,
    edge: &NewMemoryEdge,
    source_norm: &str,
    relation_norm: &str,
    target_norm: &str,
) -> Result<()> {
    if crate::contradiction::relation_cardinality(relation_norm)
        != Some(crate::contradiction::ClaimCardinality::Single)
        || edge.valid_until.is_some()
    {
        return Ok(());
    }
    let owner = sqlx::query("SELECT namespace, scope FROM memory_meta WHERE memory_id=$1")
        .bind(edge.memory_id)
        .fetch_optional(&db.pool)
        .await?;
    let Some(owner) = owner else {
        return Ok(());
    };
    let namespace: String = owner.get("namespace");
    let scope: String = owner.get("scope");
    let rows = sqlx::query(
        "SELECT DISTINCT me.memory_id
           FROM memory_edges me
           JOIN memory_meta mm ON mm.memory_id = me.memory_id
          WHERE me.project=$1 AND me.source_norm=$2 AND me.relation_norm=$3
            AND me.target_norm<>$4 AND me.superseded_by IS NULL
            AND mm.namespace=$5 AND mm.scope=$6",
    )
    .bind(&edge.project)
    .bind(source_norm)
    .bind(relation_norm)
    .bind(target_norm)
    .bind(&namespace)
    .bind(&scope)
    .fetch_all(&db.pool)
    .await?;
    if rows.is_empty() {
        return Ok(());
    }
    let mut memory_ids = rows
        .into_iter()
        .map(|row| row.get::<i64, _>("memory_id"))
        .collect::<BTreeSet<_>>();
    memory_ids.insert(edge.memory_id);
    let claim_key =
        crate::contradiction::canonical_claim_key(&format!("{}.{}", source_norm, relation_norm))?;
    let (realm, project) = if scope == "user" {
        ("user", None)
    } else {
        ("project", Some(edge.project.as_str()))
    };
    ensure_graph_contradiction_set(
        db,
        &namespace,
        realm,
        project,
        &claim_key,
        &memory_ids.into_iter().collect::<Vec<_>>(),
    )
    .await?;
    Ok(())
}

/// Query graph edges by entity. By default this returns active/current edges
/// only; set `include_superseded=true` to inspect provenance history.
pub async fn memory_edges_for_entity(
    db: &Database,
    project: Option<&str>,
    entity: &str,
    include_superseded: bool,
    limit: usize,
) -> Result<Vec<MemoryEdge>> {
    let ordinary = crate::reliability::scope("project");
    let entity_norm = normalize_graph_text(entity);
    if entity_norm.is_empty() {
        return Ok(Vec::new());
    }
    let mut sql = format!(
        "SELECT id, project, memory_id, source, relation, target, valid_from, valid_until,
                          observed_at, confidence, superseded_by, superseded_reason, created_at
                   FROM memory_edges
                   WHERE {ordinary} AND (source_norm = $1 OR target_norm = $1)"
    );
    if !include_superseded {
        sql.push_str(" AND superseded_by IS NULL");
    }
    let limit_ph = if project.is_some() {
        sql.push_str(" AND project = $2");
        "$3"
    } else {
        "$2"
    };
    sql.push_str(&format!(
        " ORDER BY observed_at DESC, id DESC LIMIT {limit_ph}"
    ));

    let mut q = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(&entity_norm);
    if let Some(p) = project {
        q = q.bind(p);
    }
    let rows: Vec<sqlx::any::AnyRow> = q.bind(limit as i64).fetch_all(&db.pool).await?;
    Ok(rows.into_iter().map(memory_edge_from_row).collect())
}

/// Query graph edges by entity at a valid-time instant. `at_time` must be a
/// YYYY-MM-DD string validated by the caller/parser. When absent, this behaves
/// like [`memory_edges_for_entity`].
pub async fn memory_edges_for_entity_at(
    db: &Database,
    project: Option<&str>,
    entity: &str,
    include_superseded: bool,
    at_time: Option<&str>,
    limit: usize,
) -> Result<Vec<MemoryEdge>> {
    let ordinary = crate::reliability::scope("project");
    let entity_norm = normalize_graph_text(entity);
    if entity_norm.is_empty() {
        return Ok(Vec::new());
    }
    let mut sql = format!(
        "SELECT id, project, memory_id, source, relation, target, valid_from, valid_until,
                          observed_at, confidence, superseded_by, superseded_reason, created_at
                   FROM memory_edges
                   WHERE {ordinary} AND (source_norm = $1 OR target_norm = $1)"
    );
    if !include_superseded {
        sql.push_str(" AND superseded_by IS NULL");
    }

    let mut next = 2;
    let at_ph = if at_time.is_some() {
        let ph = format!("${next}");
        next += 1;
        sql.push_str(&format!(
            " AND (valid_from IS NULL OR valid_from <= {ph})
              AND (valid_until IS NULL OR {ph} < valid_until)"
        ));
        Some(ph)
    } else {
        None
    };
    let project_ph = if project.is_some() {
        let ph = format!("${next}");
        next += 1;
        sql.push_str(&format!(" AND project = {ph}"));
        Some(ph)
    } else {
        None
    };
    let limit_ph = format!("${next}");
    let _ = at_ph;
    let _ = project_ph;
    sql.push_str(&format!(
        " ORDER BY observed_at DESC, id DESC LIMIT {limit_ph}"
    ));

    let mut q = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(&entity_norm);
    if let Some(at) = at_time {
        q = q.bind(at);
    }
    if let Some(p) = project {
        q = q.bind(p);
    }
    let rows: Vec<sqlx::any::AnyRow> = q.bind(limit as i64).fetch_all(&db.pool).await?;
    Ok(rows.into_iter().map(memory_edge_from_row).collect())
}

/// Return a bounded, newest-first graph window for interactive exploration.
/// Unlike entity lookup, this can browse recent edges globally and optionally
/// filter across source, relation, and target text.
pub async fn memory_graph_window(
    db: &Database,
    project: Option<&str>,
    query: Option<&str>,
    include_superseded: bool,
    at_time: Option<&str>,
    limit: usize,
) -> Result<Vec<MemoryEdge>> {
    let ordinary = crate::reliability::scope("project");
    let query_pattern = query
        .map(normalize_graph_text)
        .filter(|value| !value.is_empty())
        .map(|value| format!("%{value}%"));
    let mut sql = format!(
        "SELECT id, project, memory_id, source, relation, target, valid_from, valid_until,
                observed_at, confidence, superseded_by, superseded_reason, created_at
         FROM memory_edges
         WHERE {ordinary} AND 1 = 1"
    );
    if !include_superseded {
        sql.push_str(" AND superseded_by IS NULL");
    }

    let mut next = 1;
    if query_pattern.is_some() {
        let ph = format!("${next}");
        next += 1;
        sql.push_str(&format!(
            " AND (source_norm LIKE {ph}
                   OR target_norm LIKE {ph}
                   OR REPLACE(relation_norm, '_', ' ') LIKE {ph})"
        ));
    }
    if at_time.is_some() {
        let ph = format!("${next}");
        next += 1;
        sql.push_str(&format!(
            " AND (valid_from IS NULL OR valid_from <= {ph})
              AND (valid_until IS NULL OR {ph} < valid_until)"
        ));
    }
    if project.is_some() {
        let ph = format!("${next}");
        next += 1;
        sql.push_str(&format!(" AND project = {ph}"));
    }
    sql.push_str(&format!(
        " ORDER BY observed_at DESC, id DESC LIMIT ${next}"
    ));

    let mut statement = sqlx::query(sqlx::AssertSqlSafe(sql));
    if let Some(pattern) = query_pattern {
        statement = statement.bind(pattern);
    }
    if let Some(at) = at_time {
        statement = statement.bind(at);
    }
    if let Some(project) = project {
        statement = statement.bind(project);
    }
    let rows: Vec<sqlx::any::AnyRow> = statement
        .bind(limit.max(1) as i64)
        .fetch_all(&db.pool)
        .await?;
    Ok(rows.into_iter().map(memory_edge_from_row).collect())
}

pub async fn all_memory_edges(db: &Database, project: Option<&str>) -> Result<Vec<MemoryEdge>> {
    let mut sql =
        "SELECT id, project, memory_id, source, relation, target, valid_from, valid_until,
                observed_at, confidence, superseded_by, superseded_reason, created_at
         FROM memory_edges"
            .to_string();
    if project.is_some() {
        sql.push_str(" WHERE project = $1");
    }
    sql.push_str(" ORDER BY project ASC, source ASC, relation ASC, observed_at ASC, id ASC");
    let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
    if let Some(p) = project {
        q = q.bind(p);
    }
    let rows: Vec<sqlx::any::AnyRow> = q.fetch_all(&db.pool).await?;
    Ok(rows.into_iter().map(memory_edge_from_row).collect())
}

fn edge_exact_key(edge: &MemoryEdge) -> String {
    format!(
        "{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}",
        edge.project,
        normalize_graph_text(&edge.source),
        normalize_relation(&edge.relation),
        normalize_graph_text(&edge.target),
        edge.valid_from.clone().unwrap_or_default()
    )
}

fn edge_state_key(edge: &MemoryEdge) -> String {
    format!(
        "{}\u{1f}{}\u{1f}{}",
        edge.project,
        normalize_graph_text(&edge.source),
        normalize_relation(&edge.relation)
    )
}

fn edge_sort_newest(edges: &mut [&MemoryEdge]) {
    edges.sort_by(|a, b| {
        b.observed_at
            .cmp(&a.observed_at)
            .then_with(|| b.created_at.cmp(&a.created_at))
            .then_with(|| b.id.cmp(&a.id))
    });
}

/// Re-run graph reconciliation over existing rows. This is useful after imports,
/// migrations, or older databases that predate insert-time reconciliation.
pub async fn reconcile_memory_graph(
    db: &Database,
    project: Option<&str>,
    dry_run: bool,
) -> Result<ReconcileReport> {
    let result = async {
        let edges = all_memory_edges(db, project).await?;
        let scanned = edges.len();

        let mut exact: HashMap<String, Vec<&MemoryEdge>> = HashMap::new();
        for edge in edges.iter().filter(|e| e.superseded_by.is_none()) {
            exact.entry(edge_exact_key(edge)).or_default().push(edge);
        }

        let mut duplicate_updates: Vec<(i64, i64)> = Vec::new();
        for group in exact.values_mut() {
            if group.len() <= 1 {
                continue;
            }
            edge_sort_newest(group);
            let winner = group[0].id;
            for duplicate in group.iter().skip(1) {
                duplicate_updates.push((duplicate.id, winner));
            }
        }

        let mut active_after_duplicates: Vec<&MemoryEdge> = edges
            .iter()
            .filter(|e| e.superseded_by.is_none())
            .filter(|e| !duplicate_updates.iter().any(|(id, _)| *id == e.id))
            .collect();

        let mut state_groups: HashMap<String, Vec<&MemoryEdge>> = HashMap::new();
        for edge in active_after_duplicates.drain(..) {
            let relation_norm = normalize_relation(&edge.relation);
            if is_current_state_relation(&relation_norm) && edge.valid_until.is_none() {
                state_groups
                    .entry(edge_state_key(edge))
                    .or_default()
                    .push(edge);
            }
        }

        let mut state_updates: Vec<(i64, i64, String)> = Vec::new();
        for group in state_groups.values_mut() {
            if group.len() <= 1 {
                continue;
            }
            edge_sort_newest(group);
            let winner = group[0];
            let winner_target = normalize_graph_text(&winner.target);
            let closes_at = winner
                .valid_from
                .clone()
                .unwrap_or_else(|| winner.observed_at.to_string());
            for older in group.iter().skip(1) {
                if normalize_graph_text(&older.target) != winner_target {
                    state_updates.push((older.id, winner.id, closes_at.clone()));
                }
            }
        }

        if !dry_run {
            for (id, winner) in &duplicate_updates {
                sqlx::query(
                    "UPDATE memory_edges
                 SET superseded_by = $1, superseded_reason = 'duplicate'
                 WHERE id = $2 AND superseded_by IS NULL",
                )
                .bind(winner)
                .bind(id)
                .execute(&db.pool)
                .await?;
            }
            for (id, winner, closes_at) in &state_updates {
                sqlx::query(
                    "UPDATE memory_edges
                 SET superseded_by = $1,
                     superseded_reason = 'current_state_update',
                     valid_until = COALESCE(valid_until, $2)
                 WHERE id = $3 AND superseded_by IS NULL",
                )
                .bind(winner)
                .bind(closes_at)
                .bind(id)
                .execute(&db.pool)
                .await?;
            }
        }

        let active_edges = if dry_run {
            scanned
                .saturating_sub(duplicate_updates.len())
                .saturating_sub(state_updates.len())
        } else {
            count_active_memory_edges(db, project).await?
        };

        Ok(ReconcileReport {
            scanned,
            duplicates: duplicate_updates.len(),
            current_state_updates: state_updates.len(),
            active_edges,
            dry_run,
        })
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

pub async fn count_active_memory_edges(db: &Database, project: Option<&str>) -> Result<usize> {
    let row: sqlx::any::AnyRow = if let Some(p) = project {
        sqlx::query(
            "SELECT COUNT(*) AS cnt FROM memory_edges WHERE superseded_by IS NULL AND project = $1",
        )
        .bind(p)
        .fetch_one(&db.pool)
        .await?
    } else {
        sqlx::query("SELECT COUNT(*) AS cnt FROM memory_edges WHERE superseded_by IS NULL")
            .fetch_one(&db.pool)
            .await?
    };
    Ok(row.get::<i64, _>("cnt").max(0) as usize)
}

/// Existing memories that have no graph edges yet, newest first. Used by
/// graph-backfill. Summaries are not mutated; returned ids become edge provenance.
pub async fn memories_without_edges(
    db: &Database,
    project: Option<&str>,
    limit: usize,
) -> Result<Vec<Memory>> {
    let id_col = match db.backend {
        Backend::Sqlite => "m.rowid",
        Backend::Postgres => "m.id",
    };
    let rows: Vec<sqlx::any::AnyRow> = match project {
        Some(p) => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT {id_col} AS id, m.project, m.session_id, m.summary, m.tags, m.created_at
                 FROM memories m
                 WHERE m.project = $1
                   AND NOT EXISTS (SELECT 1 FROM memory_edges e WHERE e.memory_id = {id_col})
                 ORDER BY m.created_at DESC LIMIT $2"
            )))
            .bind(p)
            .bind(limit as i64)
            .fetch_all(&db.pool)
            .await?
        }
        None => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT {id_col} AS id, m.project, m.session_id, m.summary, m.tags, m.created_at
                 FROM memories m
                 WHERE NOT EXISTS (SELECT 1 FROM memory_edges e WHERE e.memory_id = {id_col})
                 ORDER BY m.created_at DESC LIMIT $1"
            )))
            .bind(limit as i64)
            .fetch_all(&db.pool)
            .await?
        }
    };
    Ok(rows
        .into_iter()
        .map(|r| Memory {
            id: r.get("id"),
            project: r.get("project"),
            session_id: r.get("session_id"),
            summary: r.get("summary"),
            tags: r.try_get("tags").ok().flatten(),
            created_at: r.get("created_at"),
        })
        .collect())
}

#[cfg(test)]
pub async fn memory_edges_for_memory(db: &Database, memory_id: i64) -> Result<Vec<MemoryEdge>> {
    let rows: Vec<sqlx::any::AnyRow> = sqlx::query(
        "SELECT id, project, memory_id, source, relation, target, valid_from, valid_until,
                observed_at, confidence, superseded_by, superseded_reason, created_at
         FROM memory_edges
         WHERE memory_id = $1
         ORDER BY id ASC",
    )
    .bind(memory_id)
    .fetch_all(&db.pool)
    .await?;
    Ok(rows.into_iter().map(memory_edge_from_row).collect())
}

/// Batch-fetch active/current graph edges for candidate memories. Used by
/// structured reranking so the scorer sees relationship evidence, not just the
/// leading memory summary. Ids are DB-generated integers and safe to inline.
pub async fn memory_edges_for_memories(
    db: &Database,
    memory_ids: &[i64],
) -> Result<HashMap<i64, Vec<MemoryEdge>>> {
    let mut out: HashMap<i64, Vec<MemoryEdge>> = HashMap::new();
    if memory_ids.is_empty() {
        return Ok(out);
    }
    let in_list = memory_ids
        .iter()
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT id, project, memory_id, source, relation, target, valid_from, valid_until,
                observed_at, confidence, superseded_by, superseded_reason, created_at
         FROM memory_edges
         WHERE superseded_by IS NULL AND memory_id IN ({in_list})
         ORDER BY memory_id ASC, confidence DESC, observed_at DESC, id DESC"
    );
    let rows: Vec<sqlx::any::AnyRow> = sqlx::query(sqlx::AssertSqlSafe(sql))
        .fetch_all(&db.pool)
        .await?;
    for row in rows {
        let edge = memory_edge_from_row(row);
        out.entry(edge.memory_id).or_default().push(edge);
    }
    Ok(out)
}

pub async fn delete_memory_edges(db: &Database, memory_id: i64) -> Result<()> {
    let result = async {
        sqlx::query("DELETE FROM memory_edges WHERE memory_id = $1")
            .bind(memory_id)
            .execute(&db.pool)
            .await?;
        Ok(())
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

fn clamp_chunk_density(density: &str) -> &'static str {
    match density.trim().to_ascii_lowercase().as_str() {
        "high" => "high",
        "medium" => "medium",
        "low" => "low",
        _ => "medium",
    }
}

fn memory_chunk_from_row(r: sqlx::any::AnyRow) -> MemoryChunk {
    MemoryChunk {
        id: r.get("id"),
        chunk_id: r.get("chunk_id"),
        project: r.get("project"),
        memory_id: r.get("memory_id"),
        session_id: r.get("session_id"),
        ordinal: r.get("ordinal"),
        density: r.get("density"),
        kind: r.get("kind"),
        title: r.get("title"),
        summary: r.get("summary"),
        source_hash: r.try_get::<Option<String>, _>("source_hash").ok().flatten(),
        source_start: r.try_get::<Option<i64>, _>("source_start").ok().flatten(),
        source_end: r.try_get::<Option<i64>, _>("source_end").ok().flatten(),
        token_estimate: r.get("token_estimate"),
        created_at: r.get("created_at"),
    }
}

/// Replace a memory's working-context chunk map. Called after compression so
/// agents can skim high-signal chunks before expanding exact originals.
pub async fn replace_memory_chunks(
    db: &Database,
    memory_id: i64,
    chunks: &[NewMemoryChunk],
) -> Result<()> {
    let result = async {
        sqlx::query("DELETE FROM memory_chunks WHERE memory_id = $1")
            .bind(memory_id)
            .execute(&db.pool)
            .await?;
        let now = Utc::now().timestamp();
        for chunk in chunks {
            sqlx::query(
                "INSERT INTO memory_chunks
             (chunk_id, project, memory_id, session_id, ordinal, density, kind, title, summary,
              source_hash, source_start, source_end, token_estimate, created_at)
             VALUES($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
            )
            .bind(&chunk.chunk_id)
            .bind(&chunk.project)
            .bind(chunk.memory_id)
            .bind(&chunk.session_id)
            .bind(chunk.ordinal)
            .bind(clamp_chunk_density(&chunk.density))
            .bind(clamp_kind(&chunk.kind))
            .bind(&chunk.title)
            .bind(&chunk.summary)
            .bind(chunk.source_hash.as_deref())
            .bind(chunk.source_start)
            .bind(chunk.source_end)
            .bind(chunk.token_estimate)
            .bind(now)
            .execute(&db.pool)
            .await?;
        }
        Ok(())
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

pub async fn delete_memory_chunks(db: &Database, memory_id: i64) -> Result<()> {
    let result = async {
        sqlx::query("DELETE FROM memory_chunks WHERE memory_id = $1")
            .bind(memory_id)
            .execute(&db.pool)
            .await?;
        Ok(())
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

pub async fn get_memory_chunk(db: &Database, chunk_id: &str) -> Result<Option<MemoryChunk>> {
    let row = sqlx::query(
        "SELECT id, chunk_id, project, memory_id, session_id, ordinal, density, kind, title,
                summary, source_hash, source_start, source_end, token_estimate, created_at
         FROM memory_chunks
         WHERE chunk_id = $1",
    )
    .bind(chunk_id)
    .fetch_optional(&db.pool)
    .await?;
    Ok(row.map(memory_chunk_from_row))
}

pub async fn memory_ids_for_original_reference(
    db: &Database,
    observation_id: Option<i64>,
    memory_id: Option<i64>,
    hash: Option<&str>,
    chunk_id: Option<&str>,
) -> Result<Vec<i64>> {
    let mut ids = std::collections::BTreeSet::new();
    if let Some(memory_id) = memory_id {
        ids.insert(memory_id);
    }
    if let Some(chunk_id) = chunk_id {
        if let Some(chunk) = get_memory_chunk(db, chunk_id).await? {
            ids.insert(chunk.memory_id);
        }
    }
    let id_col = match db.backend {
        Backend::Sqlite => "rowid",
        Backend::Postgres => "id",
    };
    if let Some(observation_id) = observation_id {
        let sql = format!(
            "SELECT m.{id_col} AS memory_id
               FROM observations o
               JOIN memories m ON m.session_id = o.session_id
              WHERE o.id = $1"
        );
        for row in sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(observation_id)
            .fetch_all(&db.pool)
            .await?
        {
            ids.insert(row.get("memory_id"));
        }
    }
    if let Some(hash) = hash {
        for row in sqlx::query(
            "SELECT memory_id FROM memory_meta WHERE session_blob = $1
             UNION SELECT memory_id FROM memory_chunks WHERE source_hash = $1",
        )
        .bind(hash)
        .fetch_all(&db.pool)
        .await?
        {
            ids.insert(row.get("memory_id"));
        }
        let sql = format!(
            "SELECT m.{id_col} AS memory_id
               FROM observations o
               JOIN memories m ON m.session_id = o.session_id
              WHERE o.output_blob = $1"
        );
        for row in sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(hash)
            .fetch_all(&db.pool)
            .await?
        {
            ids.insert(row.get("memory_id"));
        }
    }
    Ok(ids.into_iter().collect())
}

pub async fn chunks_for_memories(
    db: &Database,
    memory_ids: &[i64],
) -> Result<std::collections::HashMap<i64, Vec<MemoryChunk>>> {
    let mut out: std::collections::HashMap<i64, Vec<MemoryChunk>> =
        std::collections::HashMap::new();
    if memory_ids.is_empty() {
        return Ok(out);
    }
    let in_list = memory_ids
        .iter()
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT id, chunk_id, project, memory_id, session_id, ordinal, density, kind, title,
                summary, source_hash, source_start, source_end, token_estimate, created_at
         FROM memory_chunks
         WHERE memory_id IN ({in_list})
         ORDER BY memory_id ASC, ordinal ASC"
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .fetch_all(&db.pool)
        .await?;
    for row in rows {
        let chunk = memory_chunk_from_row(row);
        out.entry(chunk.memory_id).or_default().push(chunk);
    }
    Ok(out)
}

#[allow(dead_code)]
pub async fn recent_memory_chunks(
    db: &Database,
    project: Option<&str>,
    limit: i64,
) -> Result<Vec<MemoryChunk>> {
    recent_memory_chunks_in_namespace(db, DEFAULT_NAMESPACE, project, limit).await
}

pub async fn recent_memory_chunks_in_namespace(
    db: &Database,
    namespace: &str,
    project: Option<&str>,
    limit: i64,
) -> Result<Vec<MemoryChunk>> {
    let ordinary = crate::reliability::scope("mc.project");
    let namespace = normalize_namespace(namespace);
    let now = Utc::now().timestamp();
    let rows =
        match project {
            Some(p) => {
                sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT mc.id, mc.chunk_id, mc.project, mc.memory_id, mc.session_id, mc.ordinal,
                        mc.density, mc.kind, mc.title, mc.summary, mc.source_hash,
                        mc.source_start, mc.source_end, mc.token_estimate, mc.created_at
                 FROM memory_chunks mc
                 LEFT JOIN memory_meta mm ON mm.memory_id = mc.memory_id
                 WHERE mc.project = $1
                   AND COALESCE(mm.namespace, 'local') = $2
                   AND {ordinary} AND mm.tombstoned_at IS NULL
                   AND (mm.expires_at IS NULL OR mm.expires_at > $3)
                 ORDER BY mc.created_at DESC, mc.memory_id DESC, mc.ordinal ASC
                 LIMIT $4")))
                .bind(p)
                .bind(&namespace)
                .bind(now)
                .bind(limit)
                .fetch_all(&db.pool)
                .await?
            }
            None => {
                sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT mc.id, mc.chunk_id, mc.project, mc.memory_id, mc.session_id, mc.ordinal,
                        mc.density, mc.kind, mc.title, mc.summary, mc.source_hash,
                        mc.source_start, mc.source_end, mc.token_estimate, mc.created_at
                 FROM memory_chunks mc
                 LEFT JOIN memory_meta mm ON mm.memory_id = mc.memory_id
                 WHERE COALESCE(mm.namespace, 'local') = $1
                   AND {ordinary} AND mm.tombstoned_at IS NULL
                   AND (mm.expires_at IS NULL OR mm.expires_at > $2)
                 ORDER BY mc.created_at DESC, mc.memory_id DESC, mc.ordinal ASC
                 LIMIT $3")))
                .bind(&namespace)
                .bind(now)
                .bind(limit)
                .fetch_all(&db.pool)
                .await?
            }
        };
    Ok(rows.into_iter().map(memory_chunk_from_row).collect())
}

/// Rank parent memories by lexical overlap between `terms` and their chunks'
/// title+summary (the skim layer). Returns parent memory ids, best-first.
/// Chunk-level recall catches paraphrase/detail hits the memory-level FTS
/// misses; fused as an RRF signal for open-domain queries.
pub async fn search_memory_chunk_parents_in_namespace(
    db: &Database,
    namespace: &str,
    project: Option<&str>,
    terms: &[String],
    limit: usize,
) -> Result<Vec<i64>> {
    let ordinary = crate::reliability::scope("mc.project");
    let namespace = normalize_namespace(namespace);
    let now = Utc::now().timestamp();
    let terms: Vec<String> = terms
        .iter()
        .map(|t| t.trim().to_lowercase())
        .filter(|t| t.chars().count() >= 3)
        .take(8)
        .collect();
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    // One CASE per term so multi-term matches outrank single-term ones. Terms
    // are bound (never inlined); LIKE special chars in user text are harmless
    // here because a false positive only adds a candidate to RRF fusion.
    let score_expr = (0..terms.len())
        .map(|i| {
            format!(
                "CASE WHEN LOWER(mc.title || ' ' || mc.summary) LIKE ${} THEN 1 ELSE 0 END",
                i + 1
            )
        })
        .collect::<Vec<_>>()
        .join(" + ");
    let mut param = terms.len();
    let ns_param = {
        param += 1;
        param
    };
    let now_param = {
        param += 1;
        param
    };
    let project_clause = if project.is_some() {
        param += 1;
        format!("AND mc.project = ${param}")
    } else {
        String::new()
    };
    let limit_param = param + 1;
    let sql = format!(
        "SELECT mc.memory_id, MAX({score_expr}) AS score, MAX(mc.created_at) AS ca
         FROM memory_chunks mc
         LEFT JOIN memory_meta mm ON mm.memory_id = mc.memory_id
         WHERE COALESCE(mm.namespace, 'local') = ${ns_param}
           AND {ordinary} AND mm.tombstoned_at IS NULL
           AND (mm.expires_at IS NULL OR mm.expires_at > ${now_param})
           {project_clause}
         GROUP BY mc.memory_id
         HAVING MAX({score_expr}) > 0
         ORDER BY score DESC, ca DESC, mc.memory_id DESC
         LIMIT ${limit_param}"
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
    for term in &terms {
        query = query.bind(format!("%{term}%"));
    }
    query = query.bind(&namespace).bind(now);
    if let Some(p) = project {
        query = query.bind(p);
    }
    query = query.bind(limit as i64);
    let rows: Vec<sqlx::any::AnyRow> = query.fetch_all(&db.pool).await?;
    Ok(rows.into_iter().map(|r| r.get("memory_id")).collect())
}

/// Like `memory_edges_for_memories` but including superseded edges, so ranking
/// can tell a candidate whose only support is stale from one holding the live
/// edge for the same (source, relation).
pub async fn memory_edges_for_memories_with_history(
    db: &Database,
    memory_ids: &[i64],
) -> Result<HashMap<i64, Vec<MemoryEdge>>> {
    let mut out: HashMap<i64, Vec<MemoryEdge>> = HashMap::new();
    if memory_ids.is_empty() {
        return Ok(out);
    }
    let in_list = memory_ids
        .iter()
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT id, project, memory_id, source, relation, target, valid_from, valid_until,
                observed_at, confidence, superseded_by, superseded_reason, created_at
         FROM memory_edges
         WHERE memory_id IN ({in_list})
         ORDER BY memory_id ASC, confidence DESC, observed_at DESC, id DESC"
    );
    let rows: Vec<sqlx::any::AnyRow> = sqlx::query(sqlx::AssertSqlSafe(sql))
        .fetch_all(&db.pool)
        .await?;
    for row in rows {
        let edge = memory_edge_from_row(row);
        out.entry(edge.memory_id).or_default().push(edge);
    }
    Ok(out)
}

pub fn clamp_maturity(maturity: &str) -> &'static str {
    match maturity.trim().to_lowercase().as_str() {
        "core" => "core",
        "stable" => "stable",
        _ => "draft",
    }
}

/// Multiplier a maturity tier contributes to activation scoring: memories that
/// survived promotion carry more authority than fresh drafts.
pub fn maturity_multiplier(maturity: Option<&str>) -> f64 {
    match maturity.map(clamp_maturity) {
        Some("core") => 1.3,
        Some("stable") => 1.15,
        _ => 1.0,
    }
}

pub async fn set_memory_maturity(db: &Database, memory_id: i64, maturity: &str) -> Result<()> {
    let result = async {
        sqlx::query("UPDATE memory_meta SET maturity = $1 WHERE memory_id = $2")
            .bind(clamp_maturity(maturity))
            .bind(memory_id)
            .execute(&db.pool)
            .await?;
        Ok(())
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

#[derive(Debug, Clone, Default)]
pub struct ActivationMeta {
    pub importance: f64,
    pub maturity: Option<String>,
    pub created_at: i64,
}

/// Batch-fetch the activation-scoring inputs (importance, maturity, age) for
/// candidate ids. Ids are DB-controlled integers, so the inlined IN-list is
/// injection-safe (mirrors `score_adjustments_for_memories`).
pub async fn activation_meta_for(
    db: &Database,
    ids: &[i64],
) -> Result<HashMap<i64, ActivationMeta>> {
    let mut out = HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    let id_col = match db.backend {
        Backend::Sqlite => "m.rowid",
        Backend::Postgres => "m.id",
    };
    let in_list = ids
        .iter()
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT {id_col} AS id, m.created_at AS ca,
                COALESCE(mm.importance, 0.5) AS importance, mm.maturity AS maturity
         FROM memories m
         LEFT JOIN memory_meta mm ON mm.memory_id = {id_col}
         WHERE {id_col} IN ({in_list})"
    );
    for r in sqlx::query(sqlx::AssertSqlSafe(sql))
        .fetch_all(&db.pool)
        .await?
    {
        let id: i64 = r.get("id");
        out.insert(
            id,
            ActivationMeta {
                importance: r.try_get::<f64, _>("importance").unwrap_or(0.5),
                maturity: r.try_get::<Option<String>, _>("maturity").ok().flatten(),
                created_at: r.try_get::<i64, _>("ca").unwrap_or(0),
            },
        );
    }
    Ok(out)
}

/// Dream-sweep maturity promotion (deterministic, idempotent):
/// draft → stable once a memory has been injected ≥ 3 times;
/// stable → core once its net feedback reaches ≥ 2.0.
/// Returns the number of promoted rows.
pub async fn promote_memories_maturity(db: &Database) -> Result<usize> {
    let result = async {
        let stable = sqlx::query(
            "UPDATE memory_meta SET maturity = 'stable'
         WHERE (maturity IS NULL OR maturity = 'draft')
           AND tombstoned_at IS NULL
           AND memory_id IN (
               SELECT memory_id FROM injection_events
               GROUP BY memory_id HAVING COUNT(*) >= 3
           )",
        )
        .execute(&db.pool)
        .await?
        .rows_affected();
        let core = sqlx::query(
            "UPDATE memory_meta SET maturity = 'core'
         WHERE maturity = 'stable'
           AND tombstoned_at IS NULL
           AND memory_id IN (
               SELECT memory_id FROM memory_feedback
               GROUP BY memory_id HAVING SUM(weight) >= 2.0
           )",
        )
        .execute(&db.pool)
        .await?
        .rows_affected();
        Ok((stable + core) as usize)
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

// ── Feedback, decay, and usage reinforcement ────────────────────────────────

pub async fn record_injection_events(
    db: &Database,
    project: &str,
    session_id: Option<&str>,
    query: Option<&str>,
    memories: &[Memory],
) -> Result<()> {
    let mut tx = db.pool.begin().await?;
    let now = Utc::now().timestamp();
    for (idx, memory) in memories.iter().enumerate() {
        sqlx::query(
            "INSERT INTO injection_events(project, session_id, memory_id, rank, query, created_at)
             VALUES($1, $2, $3, $4, $5, $6)",
        )
        .bind(project)
        .bind(session_id)
        .bind(memory.id)
        .bind(idx as i64 + 1)
        .bind(query)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn record_memory_feedback(
    db: &Database,
    memory_id: i64,
    project: &str,
    signal: &str,
    weight: f64,
    detail: Option<&str>,
) -> Result<i64> {
    let result = async {
        let now = Utc::now().timestamp();
        anyhow::ensure!(
            (-2.0..=2.0).contains(&weight),
            "weight must be between -2 and 2"
        );
        let id: i64 = match db.backend {
            Backend::Sqlite => {
                let mut conn = db.pool.acquire().await?;
                sqlx::query(
                "INSERT INTO memory_feedback(memory_id, project, signal, weight, detail, created_at)
                 VALUES($1, $2, $3, $4, $5, $6)",
            )
            .bind(memory_id)
            .bind(project)
            .bind(signal.trim())
            .bind(weight)
            .bind(detail)
            .bind(now)
            .execute(&mut *conn)
            .await?;
                let row: sqlx::any::AnyRow = sqlx::query("SELECT last_insert_rowid() AS id")
                    .fetch_one(&mut *conn)
                    .await?;
                row.get("id")
            }
            Backend::Postgres => {
                let row: sqlx::any::AnyRow = sqlx::query(
                "INSERT INTO memory_feedback(memory_id, project, signal, weight, detail, created_at)
                 VALUES($1, $2, $3, $4, $5, $6) RETURNING id",
            )
            .bind(memory_id)
            .bind(project)
            .bind(signal.trim())
            .bind(weight)
            .bind(detail)
            .bind(now)
            .fetch_one(&db.pool)
            .await?;
                row.get("id")
            }
        };

        // Receipt-confirmed reference: positive feedback is evidence the memory was
        // actually used and useful, so advance its trust trajectory (paper Finding 4:
        // trust earned over time as a first-class, temporally-grounded signal).
        if weight > 0.0 {
            let _ = sqlx::query(
                "UPDATE memory_meta
             SET trust_ref_count = trust_ref_count + 1, trust_last_validated_at = $1
             WHERE memory_id = $2",
            )
            .bind(now)
            .bind(memory_id)
            .execute(&db.pool)
            .await;
        }

        Ok(id)
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

#[allow(dead_code)]
pub async fn feedback_for_memory(db: &Database, memory_id: i64) -> Result<Vec<MemoryFeedback>> {
    let rows: Vec<sqlx::any::AnyRow> = sqlx::query(
        "SELECT id, memory_id, project, signal, weight, detail, created_at
         FROM memory_feedback WHERE memory_id = $1 ORDER BY created_at DESC, id DESC",
    )
    .bind(memory_id)
    .fetch_all(&db.pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| MemoryFeedback {
            id: r.get("id"),
            memory_id: r.get("memory_id"),
            project: r.get("project"),
            signal: r.get("signal"),
            weight: r.try_get::<f64, _>("weight").unwrap_or(0.0),
            detail: r.try_get("detail").ok().flatten(),
            created_at: r.get("created_at"),
        })
        .collect())
}

pub async fn score_adjustments_for_memories(
    db: &Database,
    ids: &[i64],
) -> Result<HashMap<i64, MemoryScoreAdjustment>> {
    let mut out = HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    let in_list = ids
        .iter()
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let feedback_sql = format!(
        "SELECT memory_id, COALESCE(SUM(weight), 0.0) AS score
         FROM memory_feedback WHERE memory_id IN ({in_list}) GROUP BY memory_id"
    );
    for r in sqlx::query(sqlx::AssertSqlSafe(feedback_sql))
        .fetch_all(&db.pool)
        .await?
    {
        let id: i64 = r.get("memory_id");
        out.entry(id)
            .or_insert_with(|| MemoryScoreAdjustment {
                memory_id: id,
                ..Default::default()
            })
            .feedback_score = r.try_get::<f64, _>("score").unwrap_or(0.0);
    }
    let injection_sql = format!(
        "SELECT memory_id, COUNT(*) AS cnt
         FROM injection_events WHERE memory_id IN ({in_list}) GROUP BY memory_id"
    );
    for r in sqlx::query(sqlx::AssertSqlSafe(injection_sql))
        .fetch_all(&db.pool)
        .await?
    {
        let id: i64 = r.get("memory_id");
        out.entry(id)
            .or_insert_with(|| MemoryScoreAdjustment {
                memory_id: id,
                ..Default::default()
            })
            .injection_count = r.get("cnt");
    }
    Ok(out)
}

/// Batch-fetch the #5 temporal-trust columns for a set of candidate ids:
/// memory_id -> (trust_ref_count, trust_last_validated_at). Rows without meta are
/// simply absent → callers treat them as zero-trust. `ids` are DB-controlled
/// integers, so the inlined IN-list is injection-safe (mirrors
/// `score_adjustments_for_memories`).
pub async fn trust_meta_for(
    db: &Database,
    ids: &[i64],
) -> Result<HashMap<i64, (i64, Option<i64>)>> {
    let mut out = HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    let in_list = ids
        .iter()
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT memory_id, trust_ref_count, trust_last_validated_at
         FROM memory_meta WHERE memory_id IN ({in_list})"
    );
    for r in sqlx::query(sqlx::AssertSqlSafe(sql))
        .fetch_all(&db.pool)
        .await?
    {
        let id: i64 = r.get("memory_id");
        let rc: i64 = r.try_get::<i64, _>("trust_ref_count").unwrap_or(0);
        let lv: Option<i64> = r
            .try_get::<Option<i64>, _>("trust_last_validated_at")
            .unwrap_or(None);
        out.insert(id, (rc, lv));
    }
    Ok(out)
}

pub fn reinforcement_multiplier(feedback_score: f64, injection_count: i64) -> f64 {
    let positive = (feedback_score.max(0.0) * 0.08).min(0.45);
    let negative = (feedback_score.min(0.0).abs() * 0.12).min(0.65);
    let ignored = if injection_count >= 5 && feedback_score <= 0.0 {
        ((injection_count - 4) as f64 * 0.015).min(0.25)
    } else {
        0.0
    };
    (1.0 + positive - negative - ignored).clamp(0.2, 1.6)
}

// ── Graph curation ───────────────────────────────────────────────────────────

#[allow(dead_code)]
pub async fn memory_edge_by_id(db: &Database, edge_id: i64) -> Result<Option<MemoryEdge>> {
    let row = sqlx::query(
        "SELECT id, project, memory_id, source, relation, target, valid_from, valid_until,
                observed_at, confidence, superseded_by, superseded_reason, created_at
         FROM memory_edges WHERE id = $1",
    )
    .bind(edge_id)
    .fetch_optional(&db.pool)
    .await?;
    Ok(row.map(memory_edge_from_row))
}

pub async fn curate_memory_edge_delete(db: &Database, edge_id: i64) -> Result<bool> {
    let result = async {
        let result = sqlx::query(
            "UPDATE memory_edges
         SET superseded_by = id, superseded_reason = 'user_deleted'
         WHERE id = $1 AND superseded_by IS NULL",
        )
        .bind(edge_id)
        .execute(&db.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

#[allow(clippy::too_many_arguments)]
pub async fn curate_memory_edge_update(
    db: &Database,
    edge_id: i64,
    source: &str,
    relation: &str,
    target: &str,
    valid_from: Option<&str>,
    valid_until: Option<&str>,
    confidence: f64,
) -> Result<bool> {
    let result = async {
        anyhow::ensure!(
            (0.0..=1.0).contains(&confidence),
            "confidence must be between 0 and 1"
        );
        anyhow::ensure!(
            !matches!((valid_from, valid_until), (Some(start), Some(end)) if end < start),
            "valid_until precedes valid_from"
        );
        let source_norm = normalize_graph_text(source);
        let relation_norm = normalize_relation(relation);
        let target_norm = normalize_graph_text(target);
        if source_norm.is_empty() || relation_norm.is_empty() || target_norm.is_empty() {
            anyhow::bail!("source, relation, and target must not be empty");
        }
        let result = sqlx::query(
            "UPDATE memory_edges
         SET source = $1, source_norm = $2, relation = $3, relation_norm = $4,
             target = $5, target_norm = $6, valid_from = $7, valid_until = $8,
             confidence = $9, superseded_by = NULL, superseded_reason = NULL
         WHERE id = $10",
        )
        .bind(source.trim())
        .bind(source_norm)
        .bind(relation.trim())
        .bind(relation_norm)
        .bind(target.trim())
        .bind(target_norm)
        .bind(valid_from)
        .bind(valid_until)
        .bind(confidence)
        .bind(edge_id)
        .execute(&db.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

// ── AST-bound code anchors ───────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
pub async fn upsert_code_anchor(
    db: &Database,
    project: &str,
    memory_id: i64,
    path: &str,
    language: &str,
    symbol_kind: &str,
    symbol_name: &str,
    ast_hash: &str,
    context_hash: &str,
    start_byte: i64,
    end_byte: i64,
) -> Result<i64> {
    let result = async {
        let now = Utc::now().timestamp();
        sqlx::query(
            "DELETE FROM code_anchors
         WHERE project = $1 AND memory_id = $2 AND language = $3 AND symbol_name = $4",
        )
        .bind(project)
        .bind(memory_id)
        .bind(language)
        .bind(symbol_name)
        .execute(&db.pool)
        .await?;

        match db.backend {
            Backend::Sqlite => {
                let mut conn = db.pool.acquire().await?;
                sqlx::query(
                    "INSERT INTO code_anchors
                 (project, memory_id, path, language, symbol_kind, symbol_name, ast_hash,
                  context_hash, start_byte, end_byte, created_at, updated_at)
                 VALUES($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
                )
                .bind(project)
                .bind(memory_id)
                .bind(path)
                .bind(language)
                .bind(symbol_kind)
                .bind(symbol_name)
                .bind(ast_hash)
                .bind(context_hash)
                .bind(start_byte)
                .bind(end_byte)
                .bind(now)
                .bind(now)
                .execute(&mut *conn)
                .await?;
                let row: sqlx::any::AnyRow = sqlx::query("SELECT last_insert_rowid() AS id")
                    .fetch_one(&mut *conn)
                    .await?;
                Ok(row.get("id"))
            }
            Backend::Postgres => {
                let row: sqlx::any::AnyRow = sqlx::query(
                    "INSERT INTO code_anchors
                 (project, memory_id, path, language, symbol_kind, symbol_name, ast_hash,
                  context_hash, start_byte, end_byte, created_at, updated_at)
                 VALUES($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
                 RETURNING id",
                )
                .bind(project)
                .bind(memory_id)
                .bind(path)
                .bind(language)
                .bind(symbol_kind)
                .bind(symbol_name)
                .bind(ast_hash)
                .bind(context_hash)
                .bind(start_byte)
                .bind(end_byte)
                .bind(now)
                .bind(now)
                .fetch_one(&db.pool)
                .await?;
                Ok(row.get("id"))
            }
        }
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

fn code_anchor_from_row(r: sqlx::any::AnyRow) -> CodeAnchor {
    CodeAnchor {
        id: r.get("id"),
        project: r.get("project"),
        memory_id: r.get("memory_id"),
        path: r.get("path"),
        language: r.get("language"),
        symbol_kind: r.get("symbol_kind"),
        symbol_name: r.get("symbol_name"),
        ast_hash: r.get("ast_hash"),
        context_hash: r.get("context_hash"),
        start_byte: r.get("start_byte"),
        end_byte: r.get("end_byte"),
        created_at: r.get("created_at"),
        updated_at: r.get("updated_at"),
    }
}

pub async fn code_anchors_for_project(db: &Database, project: &str) -> Result<Vec<CodeAnchor>> {
    let rows = sqlx::query(
        "SELECT id, project, memory_id, path, language, symbol_kind, symbol_name, ast_hash,
                context_hash, start_byte, end_byte, created_at, updated_at
         FROM code_anchors WHERE project = $1 ORDER BY updated_at DESC, id DESC",
    )
    .bind(project)
    .fetch_all(&db.pool)
    .await?;
    Ok(rows.into_iter().map(code_anchor_from_row).collect())
}

pub async fn update_code_anchor_location(
    db: &Database,
    anchor_id: i64,
    path: &str,
    start_byte: i64,
    end_byte: i64,
    context_hash: &str,
) -> Result<bool> {
    let result = async {
        let now = Utc::now().timestamp();
        let result = sqlx::query(
            "UPDATE code_anchors
         SET path = $1, start_byte = $2, end_byte = $3, context_hash = $4, updated_at = $5
         WHERE id = $6",
        )
        .bind(path)
        .bind(start_byte)
        .bind(end_byte)
        .bind(context_hash)
        .bind(now)
        .bind(anchor_id)
        .execute(&db.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

// ── Reflection/consolidation proposals ──────────────────────────────────────

fn proposal_ids_to_json(ids: &[i64]) -> String {
    serde_json::to_string(ids).unwrap_or_else(|_| "[]".to_string())
}

fn proposal_ids_from_json(raw: &str) -> Vec<i64> {
    serde_json::from_str(raw).unwrap_or_default()
}

pub async fn already_consolidated(
    db: &Database,
    project: &str,
    kind: &str,
    ids: &[i64],
) -> Result<bool> {
    Ok(sqlx::query("SELECT id FROM reflection_proposals WHERE project=$1 AND kind=$2 AND status='applied' AND source_memory_ids=$3 LIMIT 1")
        .bind(project).bind(kind).bind(proposal_ids_to_json(ids)).fetch_optional(&db.pool).await?.is_some())
}

pub async fn insert_reflection_proposal(
    db: &Database,
    project: &str,
    kind: &str,
    source_memory_ids: &[i64],
    proposed_summary: &str,
) -> Result<i64> {
    let now = Utc::now().timestamp();
    let ids = proposal_ids_to_json(source_memory_ids);
    match db.backend {
        Backend::Sqlite => {
            let mut conn = db.pool.acquire().await?;
            sqlx::query(
                "INSERT INTO reflection_proposals
                 (project, kind, source_memory_ids, proposed_summary, status, created_at)
                 VALUES($1, $2, $3, $4, 'proposed', $5)",
            )
            .bind(project)
            .bind(clamp_kind(kind))
            .bind(ids)
            .bind(proposed_summary)
            .bind(now)
            .execute(&mut *conn)
            .await?;
            let row: sqlx::any::AnyRow = sqlx::query("SELECT last_insert_rowid() AS id")
                .fetch_one(&mut *conn)
                .await?;
            Ok(row.get("id"))
        }
        Backend::Postgres => {
            let row: sqlx::any::AnyRow = sqlx::query(
                "INSERT INTO reflection_proposals
                 (project, kind, source_memory_ids, proposed_summary, status, created_at)
                 VALUES($1, $2, $3, $4, 'proposed', $5) RETURNING id",
            )
            .bind(project)
            .bind(clamp_kind(kind))
            .bind(ids)
            .bind(proposed_summary)
            .bind(now)
            .fetch_one(&db.pool)
            .await?;
            Ok(row.get("id"))
        }
    }
}

fn reflection_proposal_from_row(r: sqlx::any::AnyRow) -> ReflectionProposal {
    ReflectionProposal {
        id: r.get("id"),
        project: r.get("project"),
        kind: r.get("kind"),
        source_memory_ids: proposal_ids_from_json(&r.get::<String, _>("source_memory_ids")),
        proposed_summary: r.get("proposed_summary"),
        status: r.get("status"),
        created_at: r.get("created_at"),
        applied_at: r.try_get("applied_at").ok().flatten(),
    }
}

pub async fn reflection_proposals(
    db: &Database,
    project: Option<&str>,
    status: Option<&str>,
    limit: i64,
) -> Result<Vec<ReflectionProposal>> {
    let mut sql =
        "SELECT id, project, kind, source_memory_ids, proposed_summary, status, created_at, applied_at
         FROM reflection_proposals"
            .to_string();
    let mut clauses = Vec::new();
    if project.is_some() {
        clauses.push("project = $1");
    }
    if status.is_some() {
        clauses.push(if project.is_some() {
            "status = $2"
        } else {
            "status = $1"
        });
    }
    if !clauses.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&clauses.join(" AND "));
    }
    let limit_ph = match (project.is_some(), status.is_some()) {
        (true, true) => "$3",
        (true, false) | (false, true) => "$2",
        (false, false) => "$1",
    };
    sql.push_str(&format!(
        " ORDER BY created_at DESC, id DESC LIMIT {limit_ph}"
    ));
    let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
    if let Some(p) = project {
        q = q.bind(p);
    }
    if let Some(s) = status {
        q = q.bind(s);
    }
    let rows = q.bind(limit).fetch_all(&db.pool).await?;
    Ok(rows.into_iter().map(reflection_proposal_from_row).collect())
}

pub async fn mark_reflection_proposal_applied(db: &Database, proposal_id: i64) -> Result<()> {
    let now = Utc::now().timestamp();
    sqlx::query(
        "UPDATE reflection_proposals SET status = 'applied', applied_at = $1 WHERE id = $2",
    )
    .bind(now)
    .bind(proposal_id)
    .execute(&db.pool)
    .await?;
    Ok(())
}

// ── Brain snapshots and sync event log ───────────────────────────────────────

pub async fn insert_brain_snapshot(
    db: &Database,
    id: &str,
    label: Option<&str>,
    project: Option<&str>,
    memory_count: i64,
    edge_count: i64,
    blob_hash: &str,
) -> Result<()> {
    let mut tx = begin_write(db).await?;
    let now = Utc::now().timestamp();
    sqlx::query(
        "INSERT INTO brain_snapshots(id, label, project, memory_count, edge_count, blob_hash, created_at)
         VALUES($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(label)
    .bind(project)
    .bind(memory_count)
    .bind(edge_count)
    .bind(blob_hash)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO checkpoint_objects(hash) VALUES($1) ON CONFLICT(hash) DO NOTHING")
        .bind(blob_hash)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn list_brain_snapshots(db: &Database, limit: i64) -> Result<Vec<BrainSnapshot>> {
    let rows = sqlx::query(
        "SELECT id, label, project, memory_count, edge_count, blob_hash, created_at
         FROM brain_snapshots ORDER BY created_at DESC LIMIT $1",
    )
    .bind(limit)
    .fetch_all(&db.pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| BrainSnapshot {
            id: r.get("id"),
            label: r.try_get("label").ok().flatten(),
            project: r.try_get("project").ok().flatten(),
            memory_count: r.get("memory_count"),
            edge_count: r.get("edge_count"),
            blob_hash: r.get("blob_hash"),
            created_at: r.get("created_at"),
        })
        .collect())
}

pub async fn brain_snapshot(db: &Database, id: &str) -> Result<Option<BrainSnapshot>> {
    let row = sqlx::query(
        "SELECT id, label, project, memory_count, edge_count, blob_hash, created_at
         FROM brain_snapshots WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&db.pool)
    .await?;
    Ok(row.map(|r| BrainSnapshot {
        id: r.get("id"),
        label: r.try_get("label").ok().flatten(),
        project: r.try_get("project").ok().flatten(),
        memory_count: r.get("memory_count"),
        edge_count: r.get("edge_count"),
        blob_hash: r.get("blob_hash"),
        created_at: r.get("created_at"),
    }))
}

pub async fn insert_sync_event(
    db: &Database,
    event_id: &str,
    node_id: &str,
    project: Option<&str>,
    lamport: i64,
    op_type: &str,
    payload: &str,
) -> Result<bool> {
    let now = Utc::now().timestamp();
    let payload_hash = crate::governance::sha256_hex(payload.as_bytes());
    let prev_hash = latest_sync_event_hash(db, project).await?;
    let event_hash = crate::governance::sha256_hex(
        serde_json::json!({
            "event_id": event_id,
            "lamport": lamport,
            "node_id": node_id,
            "op_type": op_type,
            "payload_hash": payload_hash,
            "prev_hash": prev_hash,
            "project": project,
            "signer": node_id,
        })
        .to_string()
        .as_bytes(),
    );
    let result = sqlx::query(
        "INSERT INTO sync_events(event_id, node_id, project, lamport, op_type, payload, created_at,
                                 payload_hash, prev_hash, event_hash, signer)
         VALUES($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
         ON CONFLICT(event_id) DO NOTHING",
    )
    .bind(event_id)
    .bind(node_id)
    .bind(project)
    .bind(lamport)
    .bind(op_type)
    .bind(payload)
    .bind(now)
    .bind(&payload_hash)
    .bind(prev_hash.as_deref())
    .bind(&event_hash)
    .bind(node_id)
    .execute(&db.pool)
    .await?;
    Ok(result.rows_affected() > 0)
}

pub async fn latest_sync_event_hash(
    db: &Database,
    project: Option<&str>,
) -> Result<Option<String>> {
    let row = match project {
        Some(p) => {
            sqlx::query(
                "SELECT event_hash FROM sync_events
                 WHERE project = $1 AND event_hash IS NOT NULL
                 ORDER BY lamport DESC, created_at DESC LIMIT 1",
            )
            .bind(p)
            .fetch_optional(&db.pool)
            .await?
        }
        None => {
            sqlx::query(
                "SELECT event_hash FROM sync_events
                 WHERE project IS NULL AND event_hash IS NOT NULL
                 ORDER BY lamport DESC, created_at DESC LIMIT 1",
            )
            .fetch_optional(&db.pool)
            .await?
        }
    };
    Ok(row.and_then(|r| r.try_get::<Option<String>, _>("event_hash").ok().flatten()))
}

pub async fn list_sync_events(
    db: &Database,
    project: Option<&str>,
    after_lamport: i64,
    limit: i64,
) -> Result<Vec<SyncEvent>> {
    let rows = match project {
        Some(p) => {
            sqlx::query(
                "SELECT event_id, node_id, project, lamport, op_type, payload,
                    payload_hash, prev_hash, event_hash, signer, created_at, applied_at
                 FROM sync_events
                 WHERE project = $1 AND lamport > $2
                 ORDER BY lamport ASC, created_at ASC LIMIT $3",
            )
            .bind(p)
            .bind(after_lamport)
            .bind(limit)
            .fetch_all(&db.pool)
            .await?
        }
        None => {
            sqlx::query(
                "SELECT event_id, node_id, project, lamport, op_type, payload,
                    payload_hash, prev_hash, event_hash, signer, created_at, applied_at
                 FROM sync_events
                 WHERE lamport > $1
                 ORDER BY lamport ASC, created_at ASC LIMIT $2",
            )
            .bind(after_lamport)
            .bind(limit)
            .fetch_all(&db.pool)
            .await?
        }
    };
    Ok(rows
        .into_iter()
        .map(|r| SyncEvent {
            event_id: r.get("event_id"),
            node_id: r.get("node_id"),
            project: r.try_get("project").ok().flatten(),
            lamport: r.get("lamport"),
            op_type: r.get("op_type"),
            payload: r.get("payload"),
            payload_hash: r
                .try_get::<Option<String>, _>("payload_hash")
                .ok()
                .flatten(),
            prev_hash: r.try_get::<Option<String>, _>("prev_hash").ok().flatten(),
            event_hash: r.try_get::<Option<String>, _>("event_hash").ok().flatten(),
            signer: r.try_get::<Option<String>, _>("signer").ok().flatten(),
            created_at: r.get("created_at"),
            applied_at: r.try_get("applied_at").ok().flatten(),
        })
        .collect())
}

/// Kind for each of `ids`, in one query. Ids absent from `memory_meta` (legacy
/// rows / no meta) are simply omitted — callers treat a missing id as a narrative
/// (non-fact) default. Used by the retrieval narrative-reserve quota.
pub async fn kinds_for_memories(
    db: &Database,
    ids: &[i64],
) -> Result<std::collections::HashMap<i64, String>> {
    let mut out = std::collections::HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    // i64 values are safe to inline; avoids per-backend variadic IN binding.
    let in_list = ids
        .iter()
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!("SELECT memory_id, kind FROM memory_meta WHERE memory_id IN ({in_list})");
    let rows: Vec<sqlx::any::AnyRow> = sqlx::query(sqlx::AssertSqlSafe(sql))
        .fetch_all(&db.pool)
        .await?;
    for r in rows {
        let id: i64 = r.get("memory_id");
        if let Some(kind) = r.try_get::<Option<String>, _>("kind").ok().flatten() {
            out.insert(id, kind);
        }
    }
    Ok(out)
}

/// Writer trust-tier per memory id (the #1 governed-retrieval-router signal).
/// Mirrors `kinds_for_memories`; reads the `trust_tier` column recorded at write
/// time. Rows with no meta are omitted (the caller treats a missing tier as
/// `Medium`, the neutral default). String values map via `parse_trust_tier`.
pub async fn trust_tiers_for(
    db: &Database,
    ids: &[i64],
) -> Result<std::collections::HashMap<i64, String>> {
    let mut out = std::collections::HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    let in_list = ids
        .iter()
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let sql =
        format!("SELECT memory_id, trust_tier FROM memory_meta WHERE memory_id IN ({in_list})");
    let rows: Vec<sqlx::any::AnyRow> = sqlx::query(sqlx::AssertSqlSafe(sql))
        .fetch_all(&db.pool)
        .await?;
    for r in rows {
        let id: i64 = r.get("memory_id");
        if let Some(tier) = r.try_get::<Option<String>, _>("trust_tier").ok().flatten() {
            out.insert(id, tier);
        }
    }
    Ok(out)
}

/// Event date (`event_time`) per memory id (the W3.3 temporal-grounding signal).
/// Mirrors `kinds_for_memories`. Date-stamped at extraction (`compress.rs`); the
/// `/context` endpoint surfaces it as a field so the answerer reasons over the
/// actual event date instead of inferring it from prose. Null/empty are omitted.
pub async fn event_times_for(
    db: &Database,
    ids: &[i64],
) -> Result<std::collections::HashMap<i64, String>> {
    let mut out = std::collections::HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    let in_list = ids
        .iter()
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let sql =
        format!("SELECT memory_id, event_time FROM memory_meta WHERE memory_id IN ({in_list})");
    let rows: Vec<sqlx::any::AnyRow> = sqlx::query(sqlx::AssertSqlSafe(sql))
        .fetch_all(&db.pool)
        .await?;
    for r in rows {
        let id: i64 = r.get("memory_id");
        if let Some(et) = r.try_get::<Option<String>, _>("event_time").ok().flatten() {
            if !et.trim().is_empty() {
                out.insert(id, et);
            }
        }
    }
    Ok(out)
}

/// Recent memories filtered by scope. `user`-scope memories are global (the
/// `project` argument is ignored); `project`-scope returns the project's
/// memories — including legacy rows with no meta or a null scope, which read as
/// `project` via COALESCE so existing data keeps surfacing.
pub async fn get_recent_memories_scoped(
    db: &Database,
    scope: &str,
    project: Option<&str>,
    limit: i64,
) -> Result<Vec<Memory>> {
    get_recent_memories_scoped_in_namespace(db, DEFAULT_NAMESPACE, scope, project, limit).await
}

pub async fn get_recent_memories_scoped_in_namespace(
    db: &Database,
    namespace: &str,
    scope: &str,
    project: Option<&str>,
    limit: i64,
) -> Result<Vec<Memory>> {
    let ordinary = crate::reliability::scope("m.project");
    let id_col = match db.backend {
        Backend::Sqlite => "m.rowid",
        Backend::Postgres => "m.id",
    };
    let namespace = normalize_namespace(namespace);
    let now = Utc::now().timestamp();
    let mut sql = format!(
        "SELECT {id_col} AS id, m.project, m.session_id, m.summary, m.tags, m.created_at
         FROM memories m
         LEFT JOIN memory_meta mm ON mm.memory_id = {id_col}
         WHERE COALESCE(mm.scope, 'project') = $1
           AND COALESCE(mm.namespace, 'local') = $2
           AND {ordinary} AND mm.tombstoned_at IS NULL
           AND (mm.expires_at IS NULL OR mm.expires_at > $3)"
    );
    let limit_ph = if project.is_some() {
        sql.push_str(" AND m.project = $4");
        "$5"
    } else {
        "$4"
    };
    sql.push_str(&format!(" ORDER BY m.created_at DESC LIMIT {limit_ph}"));

    let mut q = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(clamp_scope(scope))
        .bind(namespace)
        .bind(now);
    if let Some(p) = project {
        q = q.bind(p);
    }
    let rows: Vec<sqlx::any::AnyRow> = q.bind(limit).fetch_all(&db.pool).await?;

    Ok(rows
        .into_iter()
        .map(|r: sqlx::any::AnyRow| Memory {
            id: r.get("id"),
            project: r.get("project"),
            session_id: r.get("session_id"),
            summary: r.get("summary"),
            tags: r.try_get("tags").ok().flatten(),
            created_at: r.get("created_at"),
        })
        .collect())
}

/// The singleton user profile memory (scope=user, kind=profile), newest first if
/// duplicates somehow exist. `None` when no profile has been generated yet.
pub async fn get_profile_memory(db: &Database) -> Result<Option<Memory>> {
    let ordinary = crate::reliability::scope("m.project");
    let id_col = match db.backend {
        Backend::Sqlite => "m.rowid",
        Backend::Postgres => "m.id",
    };
    let sql = format!(
        "SELECT {id_col} AS id, m.project, m.session_id, m.summary, m.tags, m.created_at
         FROM memories m
         JOIN memory_meta mm ON mm.memory_id = {id_col}
         WHERE mm.scope = 'user'
           AND mm.kind = 'profile'
           AND COALESCE(mm.namespace, 'local') = 'local'
           AND {ordinary} AND mm.tombstoned_at IS NULL
           AND (mm.expires_at IS NULL OR mm.expires_at > $1)
         ORDER BY m.created_at DESC LIMIT 1"
    );
    let row: Option<sqlx::any::AnyRow> = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(Utc::now().timestamp())
        .fetch_optional(&db.pool)
        .await?;
    Ok(row.map(|r: sqlx::any::AnyRow| Memory {
        id: r.get("id"),
        project: r.get("project"),
        session_id: r.get("session_id"),
        summary: r.get("summary"),
        tags: r.try_get("tags").ok().flatten(),
        created_at: r.get("created_at"),
    }))
}

/// Count user-scoped memories that are NOT the profile itself — the signal for
/// when to regenerate the profile.
pub async fn count_user_memories(db: &Database) -> Result<i64> {
    let ordinary = crate::reliability::scope("m.project");
    let id_col = match db.backend {
        Backend::Sqlite => "m.rowid",
        Backend::Postgres => "m.id",
    };
    let sql = format!(
        "SELECT COUNT(*) AS cnt
         FROM memories m
         JOIN memory_meta mm ON mm.memory_id = {id_col}
         WHERE mm.scope = 'user'
           AND mm.kind <> 'profile'
           AND COALESCE(mm.namespace, 'local') = 'local'
           AND {ordinary} AND mm.tombstoned_at IS NULL
           AND (mm.expires_at IS NULL OR mm.expires_at > $1)"
    );
    let row: sqlx::any::AnyRow = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(Utc::now().timestamp())
        .fetch_one(&db.pool)
        .await?;
    Ok(row.get("cnt"))
}

/// Recent memories of a given `kind` (clamped), newest first. With `project`
/// set, restricts to that project; otherwise returns matches across all
/// projects. Used to surface typed memories like `error_solution` corrections.
pub async fn get_memories_by_kind(
    db: &Database,
    project: Option<&str>,
    kind: &str,
    limit: i64,
) -> Result<Vec<Memory>> {
    select_kind(db, project, kind, limit, false).await
}

pub async fn reflection_inputs(
    db: &Database,
    project: Option<&str>,
    kind: &str,
    limit: i64,
) -> Result<Vec<Memory>> {
    select_kind(db, project, kind, limit, true).await
}

async fn select_kind(
    db: &Database,
    project: Option<&str>,
    kind: &str,
    limit: i64,
    reflection: bool,
) -> Result<Vec<Memory>> {
    let ordinary = crate::reliability::scope("m.project");
    let id_col = match db.backend {
        Backend::Sqlite => "m.rowid",
        Backend::Postgres => "m.id",
    };
    let mut sql = format!(
        "SELECT {id_col} AS id, m.project, m.session_id, m.summary, m.tags, m.created_at
         FROM memories m
         JOIN memory_meta mm ON mm.memory_id = {id_col}
         WHERE mm.kind = $1
           AND COALESCE(mm.namespace, 'local') = 'local'
           AND {ordinary} AND mm.tombstoned_at IS NULL
           AND (mm.expires_at IS NULL OR mm.expires_at > $2)"
    );
    if reflection {
        // A derived note must not bypass a source's restrictions or expiry.
        sql.push_str(" AND mm.expires_at IS NULL
            AND (mm.consent_state IS NULL OR mm.consent_state='granted')
            AND mm.classification IN ('public','internal')
            AND COALESCE(m.tags,'') <> 'reflection consolidated'
            AND NOT EXISTS (SELECT 1 FROM memory_influence_policy p WHERE p.memory_id=mm.memory_id)
            AND NOT EXISTS (SELECT 1 FROM contradiction_members cm WHERE cm.memory_id=mm.memory_id)");
    }
    let limit_ph = if project.is_some() {
        sql.push_str(" AND m.project = $3");
        "$4"
    } else {
        "$3"
    };
    sql.push_str(&format!(" ORDER BY m.created_at DESC LIMIT {limit_ph}"));

    let mut q = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(clamp_kind(kind))
        .bind(Utc::now().timestamp());
    if let Some(p) = project {
        q = q.bind(p);
    }
    let rows: Vec<sqlx::any::AnyRow> = q.bind(limit).fetch_all(&db.pool).await?;
    Ok(rows
        .into_iter()
        .map(|r: sqlx::any::AnyRow| Memory {
            id: r.get("id"),
            project: r.get("project"),
            session_id: r.get("session_id"),
            summary: r.get("summary"),
            tags: r.try_get("tags").ok().flatten(),
            created_at: r.get("created_at"),
        })
        .collect())
}

pub async fn delete_memory_meta(db: &Database, memory_id: i64) -> Result<()> {
    let result = async {
        // Explicit child-first cleanup keeps this correct even when a SQLite
        // connection has foreign-key enforcement disabled.
        sqlx::query("DELETE FROM memory_influence_policy WHERE memory_id = $1")
            .bind(memory_id)
            .execute(&db.pool)
            .await?;
        sqlx::query("DELETE FROM memory_evidence_roots WHERE memory_id = $1")
            .bind(memory_id)
            .execute(&db.pool)
            .await?;
        sqlx::query("DELETE FROM memory_meta WHERE memory_id = $1")
            .bind(memory_id)
            .execute(&db.pool)
            .await?;
        Ok(())
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

/// Remove a memory's entity-index rows. Called from `purge_memory` so the
/// inverted index never retains rows for a deleted memory.
pub async fn delete_memory_entities(db: &Database, memory_id: i64) -> Result<()> {
    let result = async {
        sqlx::query("DELETE FROM memory_entities WHERE memory_id = $1")
            .bind(memory_id)
            .execute(&db.pool)
            .await?;
        Ok(())
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

/// Link a memory to its verbatim pre-LLM session transcript blob (CCR).
pub async fn set_memory_session_blob(db: &Database, memory_id: i64, hash: &str) -> Result<()> {
    let result = async {
        sqlx::query("UPDATE memory_meta SET session_blob = $1 WHERE memory_id = $2")
            .bind(hash)
            .bind(memory_id)
            .execute(&db.pool)
            .await?;
        Ok(())
    }
    .await;
    if let Err(error) = crate::hooks::invalidate_generated_files(db).await {
        tracing::warn!(%error, "Memory changed but generated context invalidation failed");
    }
    result
}

/// The CCR blob hash of a memory's session transcript, if one was stored.
pub async fn get_memory_session_blob(db: &Database, memory_id: i64) -> Result<Option<String>> {
    let row: Option<sqlx::any::AnyRow> =
        sqlx::query("SELECT session_blob FROM memory_meta WHERE memory_id = $1")
            .bind(memory_id)
            .fetch_optional(&db.pool)
            .await?;
    Ok(row.and_then(|r| {
        r.try_get::<Option<String>, _>("session_blob")
            .ok()
            .flatten()
    }))
}

// ── CCR blob store accessors ──────────────────────────────────────────────────

/// A row from the content-addressed `blobs` table.
#[derive(Debug, Clone)]
#[allow(dead_code)] // some fields consumed only by tests / later chunks
pub struct BlobRow {
    pub hash: String,
    pub content_type: String,
    pub codec: String,
    pub orig_len: i64,
    pub comp_len: i64,
    pub data: Vec<u8>,
    pub refcount: i64,
    pub created_at: i64,
    /// Content hash of the dictionary used to compress `data`, if any.
    pub dict_hash: Option<String>,
}

/// Insert a compressed blob, content-addressed by `hash` (hex sha256 of the
/// ORIGINAL bytes). Idempotent: re-inserting the same hash does not duplicate
/// the row or rewrite its bytes — it just bumps the reference count. A fresh
/// row starts at `refcount = 1` (the caller that stored it holds one reference).
#[allow(clippy::too_many_arguments)] // one bind per blobs column; a wrapper struct would just add ceremony
pub async fn insert_blob(
    db: &Database,
    hash: &str,
    content_type: &str,
    codec: &str,
    orig_len: i64,
    comp_len: i64,
    data: &[u8],
    dict_hash: Option<&str>,
) -> Result<()> {
    let now = Utc::now().timestamp();
    sqlx::query(
        "INSERT INTO blobs(hash, content_type, codec, orig_len, comp_len, data, refcount, created_at, dict_hash)
         VALUES($1, $2, $3, $4, $5, $6, 1, $7, $8)
         ON CONFLICT(hash) DO UPDATE SET refcount = refcount + 1",
    )
    .bind(hash)
    .bind(content_type)
    .bind(codec)
    .bind(orig_len)
    .bind(comp_len)
    .bind(data.to_vec())
    .bind(now)
    .bind(dict_hash)
    .execute(&db.pool)
    .await?;
    Ok(())
}

/// Fetch a blob row by its content hash.
pub async fn get_blob(db: &Database, hash: &str) -> Result<Option<BlobRow>> {
    let row: Option<sqlx::any::AnyRow> = sqlx::query(
        "SELECT hash, content_type, codec, orig_len, comp_len, data, refcount, created_at, dict_hash
         FROM blobs WHERE hash = $1",
    )
    .bind(hash)
    .fetch_optional(&db.pool)
    .await?;
    Ok(row.map(|r| BlobRow {
        hash: r.get::<String, _>("hash"),
        content_type: r.get::<String, _>("content_type"),
        codec: r.get::<String, _>("codec"),
        orig_len: r.get::<i64, _>("orig_len"),
        comp_len: r.get::<i64, _>("comp_len"),
        data: r.get::<Vec<u8>, _>("data"),
        refcount: r.get::<i64, _>("refcount"),
        created_at: r.get::<i64, _>("created_at"),
        dict_hash: r.try_get::<Option<String>, _>("dict_hash").ok().flatten(),
    }))
}

/// Store a content-addressed dictionary (idempotent by hash). Dictionaries are
/// stored verbatim (not compressed) so they can always be reconstructed.
pub async fn insert_dict(db: &Database, hash: &str, content_type: &str, data: &[u8]) -> Result<()> {
    let now = Utc::now().timestamp();
    sqlx::query(
        "INSERT INTO ccr_dicts(hash, content_type, data, created_at)
         VALUES($1, $2, $3, $4)
         ON CONFLICT(hash) DO NOTHING",
    )
    .bind(hash)
    .bind(content_type)
    .bind(data.to_vec())
    .bind(now)
    .execute(&db.pool)
    .await?;
    Ok(())
}

/// Fetch dictionary bytes by content hash.
pub async fn get_dict(db: &Database, hash: &str) -> Result<Option<Vec<u8>>> {
    let row: Option<sqlx::any::AnyRow> = sqlx::query("SELECT data FROM ccr_dicts WHERE hash = $1")
        .bind(hash)
        .fetch_optional(&db.pool)
        .await?;
    Ok(row.map(|r| r.get::<Vec<u8>, _>("data")))
}

/// The hash of the most recent dictionary trained for `content_type`, if any.
pub async fn latest_dict_hash(db: &Database, content_type: &str) -> Result<Option<String>> {
    let row: Option<sqlx::any::AnyRow> = sqlx::query(
        "SELECT hash FROM ccr_dicts WHERE content_type = $1 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(content_type)
    .fetch_optional(&db.pool)
    .await?;
    Ok(row.map(|r| r.get::<String, _>("hash")))
}

/// Recent blob hashes of a given content type (newest first) — the sample pool
/// for training a per-type dictionary.
pub async fn recent_blob_hashes_by_type(
    db: &Database,
    content_type: &str,
    limit: i64,
) -> Result<Vec<String>> {
    let rows: Vec<sqlx::any::AnyRow> = sqlx::query(
        "SELECT hash FROM blobs WHERE content_type = $1 ORDER BY created_at DESC LIMIT $2",
    )
    .bind(content_type)
    .bind(limit)
    .fetch_all(&db.pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| r.get::<String, _>("hash"))
        .collect())
}

/// Decrement a blob's reference count, floored at zero. A blob at `refcount = 0`
/// is left in place for `gc_blobs` to reclaim; it is never deleted here.
pub async fn decref_blob(db: &Database, hash: &str) -> Result<()> {
    sqlx::query("UPDATE blobs SET refcount = refcount - 1 WHERE hash = $1 AND refcount > 0")
        .bind(hash)
        .execute(&db.pool)
        .await?;
    Ok(())
}

/// Release a memory's session-transcript blob reference (if any). Must be called
/// while the memory_meta row still exists, i.e. before purging it.
pub async fn decref_memory_session_blob(db: &Database, memory_id: i64) -> Result<()> {
    if let Some(hash) = get_memory_session_blob(db, memory_id).await? {
        decref_blob(db, &hash).await?;
    }
    Ok(())
}

/// Delete every blob with no remaining references. Returns
/// `(blobs_removed, compressed_bytes_freed)`.
pub async fn gc_blobs(db: &Database) -> Result<(i64, i64)> {
    let mut tx = begin_write(db).await?;
    // Reference counters are hints; durable source and snapshot roots always win.
    let removed = sqlx::query(
        "DELETE FROM blobs WHERE refcount <= 0
        AND NOT EXISTS (SELECT 1 FROM memory_meta m WHERE m.session_blob=blobs.hash)
        AND NOT EXISTS (SELECT 1 FROM observations o WHERE o.output_blob=blobs.hash)
        AND NOT EXISTS (SELECT 1 FROM memory_chunks c WHERE c.source_hash=blobs.hash)
        AND NOT EXISTS (SELECT 1 FROM brain_snapshots s WHERE s.blob_hash=blobs.hash)
        AND NOT EXISTS (SELECT 1 FROM checkpoint_dependencies d WHERE d.parent_hash=blobs.hash)
        AND NOT EXISTS (SELECT 1 FROM checkpoint_heads h WHERE h.blob_hash=blobs.hash)
        RETURNING comp_len",
    )
    .fetch_all(&mut *tx)
    .await?;
    let count = removed.len() as i64;
    let mut bytes: i64 = removed.iter().map(|r| r.get::<i64, _>("comp_len")).sum();
    let chunks = sqlx::query("DELETE FROM ccr_chunks WHERE NOT EXISTS (SELECT 1 FROM ccr_object_chunks o WHERE o.chunk_hash=ccr_chunks.hash) RETURNING length(data) AS n")
        .fetch_all(&mut *tx).await?;
    bytes += chunks.iter().map(|r| r.get::<i64, _>("n")).sum::<i64>();
    tx.commit().await?;
    Ok((count, bytes))
}

/// Memory ids (rowid in sqlite / id in pg) with no embedding row for `model`,
/// along with their summary + tags (the text to embed).
pub async fn memory_ids_missing_embedding(
    db: &Database,
    model: &str,
    project: Option<&str>,
) -> Result<Vec<(i64, String, Option<String>)>> {
    let id_col = match db.backend {
        Backend::Sqlite => "rowid",
        Backend::Postgres => "id",
    };
    let mut sql = format!(
        "SELECT m.{id_col} AS id, m.summary AS summary, m.tags AS tags FROM memories m
         WHERE NOT EXISTS (
            SELECT 1 FROM embeddings e
            WHERE e.owner_type = 'memory' AND e.owner_id = m.{id_col} AND e.model = $1
         )"
    );
    if project.is_some() {
        sql.push_str(" AND m.project = $2");
    }
    let mut q = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(model);
    if let Some(p) = project {
        q = q.bind(p);
    }
    let rows = q.fetch_all(&db.pool).await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            (
                r.get::<i64, _>("id"),
                r.get::<String, _>("summary"),
                r.try_get::<Option<String>, _>("tags").ok().flatten(),
            )
        })
        .collect())
}

/// Fetch a single memory by id (rowid in sqlite / id in pg). Used by hybrid
/// search to materialize vector-only hits in their fused order.
pub async fn get_memory_by_id(db: &Database, id: i64) -> Result<Option<Memory>> {
    get_memory_by_id_in_namespace(db, id, DEFAULT_NAMESPACE).await
}

pub async fn get_memory_by_id_in_namespace(
    db: &Database,
    id: i64,
    namespace: &str,
) -> Result<Option<Memory>> {
    let namespace = normalize_namespace(namespace);
    let now = Utc::now().timestamp();
    let query_str = match db.backend {
        Backend::Sqlite => {
            "SELECT memories.rowid as id, memories.project, memories.session_id, memories.summary, memories.tags, memories.created_at
             FROM memories
             LEFT JOIN memory_meta mm ON mm.memory_id = memories.rowid
             WHERE memories.rowid = $1
               AND COALESCE(mm.namespace, 'local') = $2
               AND mm.tombstoned_at IS NULL
               AND (mm.expires_at IS NULL OR mm.expires_at > $3)"
        }
        Backend::Postgres => {
            "SELECT m.id, m.project, m.session_id, m.summary, m.tags, m.created_at
             FROM memories m
             LEFT JOIN memory_meta mm ON mm.memory_id = m.id
             WHERE m.id = $1
               AND COALESCE(mm.namespace, 'local') = $2
               AND mm.tombstoned_at IS NULL
               AND (mm.expires_at IS NULL OR mm.expires_at > $3)"
        }
    };
    let row: Option<sqlx::any::AnyRow> = sqlx::query(query_str)
        .bind(id)
        .bind(namespace)
        .bind(now)
        .fetch_optional(&db.pool)
        .await?;
    Ok(row.map(|r| Memory {
        id: r.get("id"),
        project: r.get("project"),
        session_id: r.get("session_id"),
        summary: r.get("summary"),
        tags: r.try_get("tags").ok().flatten(),
        created_at: r.get("created_at"),
    }))
}

pub async fn memories_by_ids_in_namespace(
    db: &Database,
    ids: &[i64],
    namespace: &str,
) -> Result<Vec<Memory>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let in_list = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    let id_col = match db.backend {
        Backend::Sqlite => "rowid",
        Backend::Postgres => "id",
    };
    let namespace = normalize_namespace(namespace);
    let now = Utc::now().timestamp();
    let sql = format!(
        "SELECT m.{id_col} AS id, m.project, m.session_id, m.summary, m.tags, m.created_at
           FROM memories m
           LEFT JOIN memory_meta mm ON mm.memory_id = m.{id_col}
          WHERE m.{id_col} IN ({in_list})
            AND COALESCE(mm.namespace, 'local') = $1
            AND mm.tombstoned_at IS NULL
            AND (mm.expires_at IS NULL OR mm.expires_at > $2)"
    );
    let rows: Vec<sqlx::any::AnyRow> = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(namespace)
        .bind(now)
        .fetch_all(&db.pool)
        .await?;
    let by_id = rows
        .into_iter()
        .map(|row| {
            let memory = Memory {
                id: row.get("id"),
                project: row.get("project"),
                session_id: row.get("session_id"),
                summary: row.get("summary"),
                tags: row.try_get("tags").ok().flatten(),
                created_at: row.get("created_at"),
            };
            (memory.id, memory)
        })
        .collect::<std::collections::HashMap<_, _>>();
    Ok(ids.iter().filter_map(|id| by_id.get(id).cloned()).collect())
}

/// All memory ids + their text (for `embed --force` full re-index).
pub async fn all_memory_ids_with_text(
    db: &Database,
    project: Option<&str>,
) -> Result<Vec<(i64, String, Option<String>)>> {
    let id_col = match db.backend {
        Backend::Sqlite => "rowid",
        Backend::Postgres => "id",
    };
    let mut sql =
        format!("SELECT m.{id_col} AS id, m.summary AS summary, m.tags AS tags FROM memories m");
    if project.is_some() {
        sql.push_str(" WHERE m.project = $1");
    }
    let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
    if let Some(p) = project {
        q = q.bind(p);
    }
    let rows = q.fetch_all(&db.pool).await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            (
                r.get::<i64, _>("id"),
                r.get::<String, _>("summary"),
                r.try_get::<Option<String>, _>("tags").ok().flatten(),
            )
        })
        .collect())
}

// Stats

pub struct DbStats {
    pub total_sessions: i64,
    pub total_memories: i64,
    pub total_observations: i64,
    pub total_memory_edges: i64,
    pub total_memory_chunks: i64,
    /// Distinct CCR blobs stored.
    pub ccr_blobs: i64,
    /// Sum of original (uncompressed) bytes across distinct blobs.
    pub ccr_orig_bytes: i64,
    /// Sum of stored compressed bytes across distinct blobs.
    pub ccr_comp_bytes: i64,
    /// Sum of original bytes weighted by refcount — what would have been stored
    /// uncompressed and without dedup. `logical / orig` is the dedup factor.
    pub ccr_logical_bytes: i64,
}

impl DbStats {
    /// CCR storage stats as JSON: blob count, original vs stored bytes,
    /// compression %, dedup factor, and total bytes saved vs naive storage.
    pub fn ccr_json(&self) -> serde_json::Value {
        let comp_pct = if self.ccr_orig_bytes > 0 {
            100.0 * (1.0 - self.ccr_comp_bytes as f64 / self.ccr_orig_bytes as f64)
        } else {
            0.0
        };
        let dedup_factor = if self.ccr_orig_bytes > 0 {
            self.ccr_logical_bytes as f64 / self.ccr_orig_bytes as f64
        } else {
            1.0
        };
        serde_json::json!({
            "blobs": self.ccr_blobs,
            "original_bytes": self.ccr_orig_bytes,
            "stored_bytes": self.ccr_comp_bytes,
            "logical_bytes": self.ccr_logical_bytes,
            "compression_pct": (comp_pct * 10.0).round() / 10.0,
            "dedup_factor": (dedup_factor * 100.0).round() / 100.0,
            "bytes_saved": self.ccr_logical_bytes - self.ccr_comp_bytes,
        })
    }
}

pub async fn get_stats(db: &Database) -> Result<DbStats> {
    // One snapshot and one pool checkout. FTS5 maintains one compact
    // docsize row per document, independent of the size of the transcript.
    let documents = match db.backend {
        Backend::Sqlite => "memories_docsize",
        Backend::Postgres => "memories",
    };
    let r: sqlx::any::AnyRow = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT (SELECT COUNT(*) FROM sessions) AS sessions,
                (SELECT COUNT(*) FROM {documents}) AS memories,
                (SELECT COUNT(*) FROM observations) AS observations,
                (SELECT COUNT(*) FROM memory_edges) AS edges,
                (SELECT COUNT(*) FROM memory_chunks) AS chunks,
                COUNT(*) AS cnt,
                CAST(COALESCE(SUM(orig_len), 0) AS BIGINT) AS orig,
                CAST(COALESCE(SUM(comp_len), 0) + (SELECT COALESCE(SUM(length(data)),0) FROM ccr_chunks) AS BIGINT) AS comp,
                CAST(COALESCE(SUM(orig_len * refcount), 0) AS BIGINT) AS logical
         FROM blobs"
    )))
    .fetch_one(&db.pool)
    .await?;

    Ok(DbStats {
        total_sessions: r.get("sessions"),
        total_memories: r.get("memories"),
        total_observations: r.get("observations"),
        total_memory_edges: r.get("edges"),
        total_memory_chunks: r.get("chunks"),
        ccr_blobs: r.get("cnt"),
        ccr_orig_bytes: r.get("orig"),
        ccr_comp_bytes: r.get("comp"),
        ccr_logical_bytes: r.get("logical"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regression: `insert_memory` must return the rowid of the row it just
    /// inserted. Before the fix it read `last_insert_rowid()` on a *separate*
    /// pool query, which on a multi-connection pool could land on another
    /// connection and return a wrong/zero/duplicate id. We interleave unrelated
    /// pool queries to churn connection hand-out and assert the invariant.
    #[tokio::test]
    async fn insert_memory_returns_correct_distinct_ids() {
        let path = std::env::temp_dir().join(format!("ironmem-insid-{}.db", uuid::Uuid::new_v4()));
        let db = Database::new(&path.to_string_lossy()).await.unwrap();
        db.migrate().await.unwrap();
        let session = create_session(&db, "/tmp/p").await.unwrap();

        let mut ids = Vec::new();
        for i in 0..5 {
            // Unrelated pool query between inserts to encourage the pool to
            // hand out a different connection (the conditions that exposed the bug).
            let _ = get_recent_memories(&db, "/tmp/p", 10).await.unwrap();
            let id = insert_memory(&db, "/tmp/p", &session, &format!("summary {i}"), Some("t"))
                .await
                .unwrap();
            ids.push(id);
        }

        // All ids are non-zero and distinct.
        assert!(
            ids.iter().all(|&id| id > 0),
            "ids must be non-zero: {ids:?}"
        );
        let mut distinct = ids.clone();
        distinct.sort();
        distinct.dedup();
        assert_eq!(distinct.len(), ids.len(), "ids must be distinct: {ids:?}");

        // Each returned id maps to exactly the row we inserted under it.
        for (i, &id) in ids.iter().enumerate() {
            let m = get_memory_by_id(&db, id)
                .await
                .unwrap()
                .unwrap_or_else(|| panic!("no memory for returned id {id}"));
            assert_eq!(m.summary, format!("summary {i}"));
        }

        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn wal_search_reads_while_another_connection_writes() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let url = sqlite_file_url(&temp.path().join("memory.db"));
        let writer = Database::new(&url).await?;
        let mode: String = sqlx::query_scalar("PRAGMA journal_mode = WAL")
            .fetch_one(&writer.pool)
            .await?;
        assert_eq!(mode, "wal");
        writer.migrate().await?;

        let project = "/tmp/concurrent-search";
        let session = create_session(&writer, project).await?;
        let memory = insert_memory(&writer, project, &session, "concurrent recall", None).await?;
        let reader = Database::new(&url).await?;

        // In rollback-journal mode an exclusive writer blocks this read.
        // With WAL the independent reader sees the last committed snapshot.
        let mut transaction = writer.pool.begin_with("BEGIN EXCLUSIVE").await?;
        sqlx::query("UPDATE sessions SET ended_at = 1 WHERE id = $1")
            .bind(&session)
            .execute(&mut *transaction)
            .await?;
        let matches = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            search_memories(&reader, project, "concurrent recall", 5),
        )
        .await??;
        transaction.rollback().await?;
        assert_eq!(
            matches.iter().map(|item| item.id).collect::<Vec<_>>(),
            [memory]
        );
        writer.pool.close().await;
        reader.pool.close().await;
        Ok(())
    }

    #[test]
    fn sqlite_file_url_formats_windows_and_unix_paths() {
        assert_eq!(
            sqlite_file_url(std::path::Path::new("/tmp/ironmem.db")),
            "sqlite:///tmp/ironmem.db?mode=rwc"
        );
        assert_eq!(
            sqlite_file_url(std::path::Path::new(r"C:\Users\runneradmin\ironmem.db")),
            "sqlite:///C:/Users/runneradmin/ironmem.db?mode=rwc"
        );
    }

    #[test]
    fn fts5_match_query_sanitizes_punctuation() {
        assert_eq!(
            fts5_match_query("When did Caroline go to the LGBTQ group?"),
            "\"When\" OR \"did\" OR \"Caroline\" OR \"go\" OR \"to\" OR \"the\" OR \"LGBTQ\" OR \"group\""
        );
        // All-punctuation input yields an empty match (callers short-circuit).
        assert_eq!(fts5_match_query("???"), "");
        assert_eq!(fts5_match_query(""), "");
    }

    /// Regression: a natural question with a trailing '?' used to raise an FTS5
    /// syntax error (swallowed into an empty result), silently breaking search.
    #[tokio::test]
    async fn search_memories_tolerates_question_punctuation() -> Result<()> {
        let (db, path) = test_db().await?;
        let s = create_session(&db, "/p").await?;
        insert_memory(
            &db,
            "/p",
            &s,
            "Caroline joined the LGBTQ support group on 7 May 2023",
            Some("t"),
        )
        .await?;
        let hits =
            search_memories(&db, "/p", "When did Caroline join the LGBTQ group?", 10).await?;
        assert!(
            hits.iter().any(|m| m.summary.contains("LGBTQ")),
            "expected the LGBTQ memory, got {hits:?}"
        );
        let _ = std::fs::remove_file(path);
        Ok(())
    }

    /// Regression: FTS candidates used to be ordered only by second-resolution
    /// creation time. Equal timestamps made a weak stopword-only match beat a
    /// direct fact depending on SQLite's platform-specific row order.
    #[tokio::test]
    async fn search_memories_ranks_relevance_before_deterministic_recency() -> Result<()> {
        let (db, path) = test_db().await?;
        let s = create_session(&db, "/p").await?;
        let relevant = insert_memory(
            &db,
            "/p",
            &s,
            "The billing service depends on the auth library",
            Some("t"),
        )
        .await?;
        insert_memory(
            &db,
            "/p",
            &s,
            "The docs site build was migrated to CI",
            Some("t"),
        )
        .await?;

        let hits =
            search_memories(&db, "/p", "Which service depends on the auth library?", 1).await?;
        assert_eq!(hits.first().map(|m| m.id), Some(relevant), "got {hits:?}");

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    async fn test_db() -> Result<(Database, String)> {
        let db_path =
            std::env::temp_dir().join(format!("ironmem-test-{}.db", uuid::Uuid::new_v4()));
        let db_path_string = db_path.to_string_lossy().to_string();
        let db = Database::new(&db_path_string).await?;
        db.migrate().await?;
        Ok((db, db_path_string))
    }

    // Exercise sqlite3_auto_extension on fresh connections, including rejected
    // writes and searches. Keep the corpus deterministic for sanitizer replay.
    #[tokio::test]
    async fn sqlite_vec_mutated_blobs_preserve_index() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("boundary.db");
        for dim in [1_usize, 3, 8, 17, 128, 384] {
            let db = Database::new(&path.to_string_lossy()).await?;
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "CREATE VIRTUAL TABLE corpus USING vec0(id INTEGER PRIMARY KEY, v float[{dim}])"
            )))
            .execute(&db.pool)
            .await?;
            let vector = (0..dim).map(|i| (i % 11) as f32 - 5.0).collect::<Vec<_>>();
            let valid = crate::embedding_codec::encode(&vector);
            sqlx::query("INSERT INTO corpus(id, v) VALUES (1, ?)")
                .bind(valid.clone())
                .execute(&db.pool)
                .await?;
            let search = "SELECT id FROM corpus WHERE v MATCH ? AND k = 1 ORDER BY distance";
            for len in [0, 1, 3, valid.len() - 1, valid.len() + 1, valid.len() + 4] {
                let mut mutation = valid.clone();
                mutation.resize(len, 0xff);
                for statement in ["INSERT INTO corpus(id, v) VALUES (2, ?)", search] {
                    let result = sqlx::query(statement)
                        .bind(mutation.clone())
                        .fetch_all(&db.pool)
                        .await;
                    assert!(result.is_err(), "accepted {len} bytes for {dim} floats");
                }
                let ids: Vec<i64> = sqlx::query_scalar(search)
                    .bind(valid.clone())
                    .fetch_all(&db.pool)
                    .await?;
                assert_eq!(ids, [1]);
            }
            sqlx::query("DROP TABLE corpus").execute(&db.pool).await?;
            db.pool.close().await;
        }
        Ok(())
    }

    #[tokio::test]
    async fn sqlite_vec_extension_loads_and_knn_runs() -> Result<()> {
        let (db, path) = test_db().await?;
        sqlx::query(
            "CREATE VIRTUAL TABLE IF NOT EXISTS vt_smoke USING vec0(id INTEGER PRIMARY KEY, embedding float[3])",
        )
        .execute(&db.pool)
        .await?;
        let blob =
            crate::embedding_codec::encode(&crate::embedding_codec::normalize(&[1.0, 0.0, 0.0]));
        sqlx::query("INSERT INTO vt_smoke(id, embedding) VALUES (1, ?)")
            .bind(blob.clone())
            .execute(&db.pool)
            .await?;
        let rows: Vec<sqlx::any::AnyRow> = sqlx::query(
            "SELECT id, distance FROM vt_smoke WHERE embedding MATCH ? AND k = 1 ORDER BY distance",
        )
        .bind(blob)
        .fetch_all(&db.pool)
        .await?;
        assert_eq!(rows.len(), 1);
        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn embeddings_meta_and_ann_roundtrip() -> Result<()> {
        let (db, path) = test_db().await?;
        let s = create_session(&db, "/tmp/p").await?;
        insert_memory(&db, "/tmp/p", &s, "auth middleware fix", Some("auth")).await?;

        let emb =
            crate::embedding_codec::encode(&crate::embedding_codec::normalize(&[1.0, 0.0, 0.0]));
        upsert_embedding(&db, "memory", 1, "m", 3, &emb).await?;
        assert_eq!(
            get_embedding(&db, "memory", 1, "m").await?,
            Some(emb.clone())
        );

        // meta: default when absent, then upsert
        assert_eq!(get_memory_meta(&db, 999).await?, 0.5);
        upsert_memory_meta(&db, 1, 0.8).await?;
        assert!((get_memory_meta(&db, 1).await? - 0.8).abs() < 1e-9);

        // ANN table usable
        db.ensure_ann(3).await?;
        sqlx::query("INSERT INTO vec_memories(memory_id, embedding) VALUES (1, ?)")
            .bind(emb)
            .execute(&db.pool)
            .await?;

        // missing-embedding listing keys off the model
        let missing = memory_ids_missing_embedding(&db, "other", None).await?;
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].0, 1);
        assert!(memory_ids_missing_embedding(&db, "m", None)
            .await?
            .is_empty());

        // delete cleans up
        delete_embedding(&db, "memory", 1).await?;
        delete_memory_meta(&db, 1).await?;
        assert_eq!(get_embedding(&db, "memory", 1, "m").await?, None);

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn blobs_insert_is_idempotent_and_refcounts() -> Result<()> {
        let (db, path) = test_db().await?;

        // First insert creates the row at refcount 1 and stores all fields.
        insert_blob(
            &db,
            "abc123",
            "text",
            "zstd",
            10,
            4,
            b"\x01\x02\x03\x04",
            None,
        )
        .await?;
        let row = get_blob(&db, "abc123")
            .await?
            .expect("row exists after insert");
        assert_eq!(row.hash, "abc123");
        assert_eq!(row.content_type, "text");
        assert_eq!(row.codec, "zstd");
        assert_eq!(row.orig_len, 10);
        assert_eq!(row.comp_len, 4);
        assert_eq!(row.data, b"\x01\x02\x03\x04");
        assert_eq!(row.refcount, 1);

        // Re-inserting the same hash dedups (single row) and bumps the refcount.
        insert_blob(
            &db,
            "abc123",
            "text",
            "zstd",
            10,
            4,
            b"\x01\x02\x03\x04",
            None,
        )
        .await?;
        assert_eq!(get_blob(&db, "abc123").await?.unwrap().refcount, 2);

        // decref to 0 leaves the row in place for gc_blobs to reclaim.
        decref_blob(&db, "abc123").await?; // 1
        decref_blob(&db, "abc123").await?; // 0
        let row = get_blob(&db, "abc123")
            .await?
            .expect("row still present at refcount 0 (left for GC)");
        assert_eq!(row.refcount, 0);

        // Decref is floored at zero — never goes negative.
        decref_blob(&db, "abc123").await?;
        assert_eq!(get_blob(&db, "abc123").await?.unwrap().refcount, 0);

        // Unknown hash → None.
        assert!(get_blob(&db, "does-not-exist").await?.is_none());

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn ccr_dicts_store_fetch_and_blob_dict_hash() -> Result<()> {
        let (db, path) = test_db().await?;

        insert_dict(&db, "h1", "json", b"dictionary-bytes-1").await?;
        assert_eq!(
            get_dict(&db, "h1").await?,
            Some(b"dictionary-bytes-1".to_vec())
        );
        assert!(get_dict(&db, "missing").await?.is_none());
        assert_eq!(latest_dict_hash(&db, "json").await?, Some("h1".to_string()));
        assert_eq!(latest_dict_hash(&db, "log").await?, None);

        // A blob records which dictionary compressed it.
        insert_blob(&db, "b1", "json", "dict+zstd", 100, 40, b"zzz", Some("h1")).await?;
        assert_eq!(
            get_blob(&db, "b1").await?.unwrap().dict_hash,
            Some("h1".to_string())
        );
        // A dict-less blob has no dict_hash.
        insert_blob(&db, "b2", "text", "zstd", 10, 8, b"plain", None).await?;
        assert_eq!(get_blob(&db, "b2").await?.unwrap().dict_hash, None);

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn gc_reclaims_only_unreferenced_blobs() -> Result<()> {
        let (db, path) = test_db().await?;
        insert_blob(&db, "g1", "text", "zstd", 5, 3, b"abc", None).await?; // rc 1
        insert_blob(&db, "g2", "text", "zstd", 5, 3, b"xyz", None).await?; // rc 1
        insert_blob(&db, "shared", "text", "zstd", 5, 3, b"sha", None).await?; // rc 1
        insert_blob(&db, "shared", "text", "zstd", 5, 3, b"sha", None).await?; // rc 2

        assert_eq!(gc_blobs(&db).await?.0, 0);

        decref_blob(&db, "g1").await?;
        assert_eq!(gc_blobs(&db).await?.0, 1);
        assert!(get_blob(&db, "g1").await?.is_none());
        assert!(get_blob(&db, "g2").await?.is_some());

        // Shared blob survives until the last reference is released.
        decref_blob(&db, "shared").await?;
        assert_eq!(gc_blobs(&db).await?.0, 0);
        assert!(get_blob(&db, "shared").await?.is_some());
        decref_blob(&db, "shared").await?;
        assert_eq!(gc_blobs(&db).await?.0, 1);
        assert!(get_blob(&db, "shared").await?.is_none());

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn live_source_root_outweighs_decremented_refcount() -> Result<()> {
        let (db, path) = test_db().await?;
        let s = create_session(&db, "/tmp/p").await?;
        let mid = insert_memory(&db, "/tmp/p", &s, "sum", None).await?;
        upsert_memory_meta(&db, mid, 0.5).await?;
        insert_blob(&db, "tx", "text", "zstd", 10, 5, b"hello", None).await?; // rc 1
        set_memory_session_blob(&db, mid, "tx").await?;
        assert_eq!(
            get_memory_session_blob(&db, mid).await?,
            Some("tx".to_string())
        );

        decref_memory_session_blob(&db, mid).await?;
        assert_eq!(gc_blobs(&db).await?.0, 0); // source still linked
        delete_memory_meta(&db, mid).await?;
        assert_eq!(gc_blobs(&db).await?.0, 1);
        assert!(get_blob(&db, "tx").await?.is_none());

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn ccr_stats_report_blob_totals_and_dedup() -> Result<()> {
        let (db, path) = test_db().await?;
        insert_blob(&db, "s1", "json", "zstd", 100, 40, b"....", None).await?; // rc 1
        insert_blob(&db, "s2", "json", "zstd", 200, 50, b"....", None).await?; // rc 1
        insert_blob(&db, "s2", "json", "zstd", 200, 50, b"....", None).await?; // dedup → rc 2

        let stats = get_stats(&db).await?;
        assert_eq!(stats.ccr_blobs, 2);
        assert_eq!(stats.ccr_orig_bytes, 300);
        assert_eq!(stats.ccr_comp_bytes, 90);
        assert_eq!(stats.ccr_logical_bytes, 100 + 200 * 2); // refcount-weighted

        let json = stats.ccr_json();
        assert_eq!(json["blobs"], 2);
        assert_eq!(json["bytes_saved"], 500 - 90);

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[test]
    fn clamp_kind_and_scope_normalize_to_known_sets() {
        assert_eq!(clamp_kind("error_solution"), "error_solution");
        assert_eq!(clamp_kind("  PREFERENCE  "), "preference");
        assert_eq!(clamp_kind("procedural"), "procedural");
        assert_eq!(clamp_kind("not-a-kind"), "session");
        assert_eq!(clamp_kind(""), "session");
        assert_eq!(clamp_scope("user"), "user");
        assert_eq!(clamp_scope("USER"), "user");
        assert_eq!(clamp_scope("project"), "project");
        assert_eq!(clamp_scope("garbage"), "project");
    }

    #[tokio::test]
    async fn event_time_round_trips_and_queries() -> Result<()> {
        let (db, path) = test_db().await?;
        let p = "/tmp/temporal";
        let s = create_session(&db, p).await?;

        // One dated memory, one undated, same project.
        let dated = insert_memory(&db, p, &s, "Caroline joined a support group", Some("t")).await?;
        set_memory_scope_kind(&db, dated, "project", "fact").await?;
        set_memory_event_time(&db, dated, "2023-05-07").await?;
        let undated = insert_memory(&db, p, &s, "some other note", Some("t")).await?;

        // event_time round-trips through the meta read; undated reads as None.
        let info = get_memory_meta_full(&db, dated).await?;
        assert_eq!(info.event_time.as_deref(), Some("2023-05-07"));
        assert!(get_memory_meta_full(&db, undated)
            .await?
            .event_time
            .is_none());

        // Year query matches only the dated memory; a non-matching year finds none.
        assert_eq!(
            memories_by_event_time(&db, Some(p), "2023", 10).await?,
            vec![dated]
        );
        assert!(memories_by_event_time(&db, Some(p), "1999", 10)
            .await?
            .is_empty());
        // Project scoping: a different project sees nothing.
        assert!(memories_by_event_time(&db, Some("/tmp/other"), "2023", 10)
            .await?
            .is_empty());

        let dated_rows = dated_memories(&db, Some(p), 10).await?;
        assert_eq!(dated_rows.len(), 1);
        assert_eq!(dated_rows[0].memory.id, dated);
        assert_eq!(dated_rows[0].kind, "fact");
        assert_eq!(dated_rows[0].event_time, "2023-05-07");
        assert!(dated_memories(&db, Some("/tmp/other"), 10)
            .await?
            .is_empty());

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn memory_entities_insert_and_lookup() -> Result<()> {
        let (db, path) = test_db().await?;
        let p = "/tmp/ent";
        let s = create_session(&db, p).await?;
        let caro = insert_memory(&db, p, &s, "Caroline did things in New York", Some("t")).await?;
        insert_memory_entity(&db, caro, "Caroline").await?;
        insert_memory_entity(&db, caro, "New York").await?;

        // Case-insensitive single-token lookup returns the id.
        assert_eq!(
            memories_for_entity(&db, Some(p), "caroline", 10).await?,
            vec![caro]
        );
        assert_eq!(
            memories_for_entity(&db, Some(p), "CAROLINE", 10).await?,
            vec![caro]
        );
        // Either token of a multi-word entity resolves.
        assert_eq!(
            memories_for_entity(&db, Some(p), "York", 10).await?,
            vec![caro]
        );
        // Unknown entity / too-short token / wrong project ⇒ nothing.
        assert!(memories_for_entity(&db, Some(p), "Melanie", 10)
            .await?
            .is_empty());
        assert!(memories_for_entity(&db, Some(p), "of", 10)
            .await?
            .is_empty());
        assert!(memories_for_entity(&db, Some("/tmp/other"), "caroline", 10)
            .await?
            .is_empty());

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn memory_edges_insert_and_query_active_by_entity() -> Result<()> {
        let (db, path) = test_db().await?;
        let p = "/tmp/edge";
        let s = create_session(&db, p).await?;
        let mid = insert_memory(&db, p, &s, "Caroline works at Acme", Some("t")).await?;

        let edge_id = insert_memory_edge(
            &db,
            &NewMemoryEdge {
                project: p.into(),
                memory_id: mid,
                source: "Caroline".into(),
                relation: "works at".into(),
                target: "Acme Corp".into(),
                valid_from: Some("2026-01-01".into()),
                valid_until: None,
                confidence: 0.92,
            },
        )
        .await?;

        let edges = memory_edges_for_entity(&db, Some(p), "Caroline", false, 10).await?;
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].id, edge_id);
        assert_eq!(edges[0].source, "Caroline");
        assert_eq!(edges[0].relation, "works at");
        assert_eq!(edges[0].target, "Acme Corp");
        assert_eq!(edges[0].valid_from.as_deref(), Some("2026-01-01"));
        assert!(edges[0].superseded_by.is_none());

        let by_memory = memory_edges_for_memory(&db, mid).await?;
        assert_eq!(by_memory.len(), 1);
        assert_eq!(by_memory[0].id, edge_id);

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn memory_graph_window_filters_query_project_history_time_and_limit() -> Result<()> {
        let (db, path) = test_db().await?;
        let alpha = "/tmp/graph-alpha";
        let beta = "/tmp/graph-beta";
        let alpha_session = create_session(&db, alpha).await?;
        let beta_session = create_session(&db, beta).await?;

        let draft = insert_memory(&db, alpha, &alpha_session, "Atlas was draft", None).await?;
        let approved = insert_memory(&db, alpha, &alpha_session, "Atlas is approved", None).await?;
        let historical =
            insert_memory(&db, alpha, &alpha_session, "Sol managed Atlas", None).await?;
        let other = insert_memory(&db, beta, &beta_session, "Sol manages Orion", None).await?;

        let draft_edge = insert_memory_edge(
            &db,
            &NewMemoryEdge {
                project: alpha.into(),
                memory_id: draft,
                source: "Atlas".into(),
                relation: "status".into(),
                target: "Draft".into(),
                valid_from: Some("2026-01-01".into()),
                valid_until: None,
                confidence: 0.8,
            },
        )
        .await?;
        let approved_edge = insert_memory_edge(
            &db,
            &NewMemoryEdge {
                project: alpha.into(),
                memory_id: approved,
                source: "Atlas".into(),
                relation: "status".into(),
                target: "Approved".into(),
                valid_from: Some("2026-02-01".into()),
                valid_until: None,
                confidence: 0.96,
            },
        )
        .await?;
        let historical_edge = insert_memory_edge(
            &db,
            &NewMemoryEdge {
                project: alpha.into(),
                memory_id: historical,
                source: "Sol".into(),
                relation: "managed project".into(),
                target: "Atlas".into(),
                valid_from: Some("2025-01-01".into()),
                valid_until: Some("2025-12-31".into()),
                confidence: 0.91,
            },
        )
        .await?;
        let other_edge = insert_memory_edge(
            &db,
            &NewMemoryEdge {
                project: beta.into(),
                memory_id: other,
                source: "Sol".into(),
                relation: "manages project".into(),
                target: "Orion".into(),
                valid_from: None,
                valid_until: None,
                confidence: 0.88,
            },
        )
        .await?;

        let bounded = memory_graph_window(&db, None, None, false, None, 2).await?;
        assert_eq!(bounded.len(), 2);
        assert!(bounded.iter().all(|edge| edge.superseded_by.is_none()));
        assert!(bounded[0].id > bounded[1].id, "newest edges come first");

        let project_query =
            memory_graph_window(&db, Some(alpha), Some("MANAGED PROJECT"), true, None, 20).await?;
        assert_eq!(project_query.len(), 1);
        assert_eq!(project_query[0].id, historical_edge);

        let active_alpha = memory_graph_window(&db, Some(alpha), None, false, None, 20).await?;
        assert!(active_alpha.iter().any(|edge| edge.id == approved_edge));
        assert!(!active_alpha.iter().any(|edge| edge.id == draft_edge));
        assert!(!active_alpha.iter().any(|edge| edge.id == other_edge));

        let atlas_in_june = memory_graph_window(
            &db,
            Some(alpha),
            Some("atlas"),
            true,
            Some("2025-06-01"),
            20,
        )
        .await?;
        assert_eq!(atlas_in_june.len(), 1);
        assert_eq!(atlas_in_june[0].id, historical_edge);

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn memory_edges_reconcile_duplicates_and_current_state_updates() -> Result<()> {
        let (db, path) = test_db().await?;
        let p = "/tmp/edge-reconcile";
        let s = create_session(&db, p).await?;
        let first = insert_memory(&db, p, &s, "Caroline status draft", Some("t")).await?;
        let second =
            insert_memory(&db, p, &s, "Caroline status draft duplicate", Some("t")).await?;
        let third = insert_memory(&db, p, &s, "Caroline status approved", Some("t")).await?;

        let e1 = insert_memory_edge(
            &db,
            &NewMemoryEdge {
                project: p.into(),
                memory_id: first,
                source: "Caroline".into(),
                relation: "status".into(),
                target: "draft".into(),
                valid_from: Some("2026-06-01".into()),
                valid_until: None,
                confidence: 0.8,
            },
        )
        .await?;
        let e2 = insert_memory_edge(
            &db,
            &NewMemoryEdge {
                project: p.into(),
                memory_id: second,
                source: "Caroline".into(),
                relation: "status".into(),
                target: "draft".into(),
                valid_from: Some("2026-06-01".into()),
                valid_until: None,
                confidence: 0.9,
            },
        )
        .await?;
        let e3 = insert_memory_edge(
            &db,
            &NewMemoryEdge {
                project: p.into(),
                memory_id: third,
                source: "Caroline".into(),
                relation: "status".into(),
                target: "approved".into(),
                valid_from: Some("2026-06-05".into()),
                valid_until: None,
                confidence: 0.95,
            },
        )
        .await?;

        let active = memory_edges_for_entity(&db, Some(p), "Caroline", false, 10).await?;
        assert_eq!(
            active.len(),
            1,
            "only the latest current-state edge stays active"
        );
        assert_eq!(active[0].id, e3);
        assert_eq!(active[0].target, "approved");

        let history = memory_edges_for_entity(&db, Some(p), "Caroline", true, 10).await?;
        let old_duplicate = history.iter().find(|e| e.id == e1).unwrap();
        assert_eq!(old_duplicate.superseded_by, Some(e2));
        assert_eq!(
            old_duplicate.superseded_reason.as_deref(),
            Some("duplicate")
        );

        let replaced = history.iter().find(|e| e.id == e2).unwrap();
        assert_eq!(replaced.superseded_by, Some(e3));
        assert_eq!(
            replaced.superseded_reason.as_deref(),
            Some("current_state_update")
        );
        assert_eq!(replaced.valid_until.as_deref(), Some("2026-06-05"));

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn reconcile_memory_graph_dry_run_then_marks_legacy_edges() -> Result<()> {
        let (db, path) = test_db().await?;
        let p = "/tmp/reconcile-scan";
        let s = create_session(&db, p).await?;
        let first = insert_memory(&db, p, &s, "Caroline status draft", Some("t")).await?;
        let second = insert_memory(&db, p, &s, "Caroline status draft again", Some("t")).await?;
        let third = insert_memory(&db, p, &s, "Caroline status approved", Some("t")).await?;

        let e1 = insert_memory_edge(
            &db,
            &NewMemoryEdge {
                project: p.into(),
                memory_id: first,
                source: "Caroline".into(),
                relation: "status".into(),
                target: "draft".into(),
                valid_from: Some("2026-06-01".into()),
                valid_until: None,
                confidence: 0.8,
            },
        )
        .await?;
        let e2 = insert_memory_edge(
            &db,
            &NewMemoryEdge {
                project: p.into(),
                memory_id: second,
                source: "Caroline".into(),
                relation: "status".into(),
                target: "draft".into(),
                valid_from: Some("2026-06-01".into()),
                valid_until: None,
                confidence: 0.9,
            },
        )
        .await?;
        let e3 = insert_memory_edge(
            &db,
            &NewMemoryEdge {
                project: p.into(),
                memory_id: third,
                source: "Caroline".into(),
                relation: "status".into(),
                target: "approved".into(),
                valid_from: Some("2026-06-05".into()),
                valid_until: None,
                confidence: 0.95,
            },
        )
        .await?;

        // Simulate legacy/imported graph rows that never went through
        // insert-time reconciliation.
        sqlx::query(
            "UPDATE memory_edges
             SET superseded_by = NULL, superseded_reason = NULL, valid_until = NULL",
        )
        .execute(&db.pool)
        .await?;

        let dry = reconcile_memory_graph(&db, Some(p), true).await?;
        assert_eq!(dry.scanned, 3);
        assert_eq!(dry.duplicates, 1);
        assert_eq!(dry.current_state_updates, 1);
        assert_eq!(dry.active_edges, 1);
        assert!(dry.dry_run);
        assert!(memory_edges_for_entity(&db, Some(p), "Caroline", false, 10)
            .await?
            .iter()
            .all(|e| e.superseded_by.is_none()));

        let report = reconcile_memory_graph(&db, Some(p), false).await?;
        assert_eq!(report.duplicates, 1);
        assert_eq!(report.current_state_updates, 1);
        assert_eq!(report.active_edges, 1);

        let history = memory_edges_for_entity(&db, Some(p), "Caroline", true, 10).await?;
        assert_eq!(
            history.iter().find(|e| e.id == e1).unwrap().superseded_by,
            Some(e2)
        );
        assert_eq!(
            history.iter().find(|e| e.id == e2).unwrap().superseded_by,
            Some(e3)
        );

        let current =
            memory_edges_for_entity_at(&db, Some(p), "Caroline", false, Some("2026-06-06"), 10)
                .await?;
        assert_eq!(current.len(), 1);
        assert_eq!(current[0].id, e3);
        let past =
            memory_edges_for_entity_at(&db, Some(p), "Caroline", true, Some("2026-06-03"), 10)
                .await?;
        assert!(
            past.iter().any(|e| e.target == "draft"),
            "history at 2026-06-03 should include draft state: {past:?}"
        );

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn memories_without_edges_skips_existing_graph_provenance() -> Result<()> {
        let (db, path) = test_db().await?;
        let p = "/tmp/backfill";
        let s = create_session(&db, p).await?;
        let with_edge = insert_memory(&db, p, &s, "Caroline uses IronMem", Some("a")).await?;
        let missing = insert_memory(&db, p, &s, "Operator OS uses IronMem", Some("b")).await?;
        insert_memory_edge(
            &db,
            &NewMemoryEdge {
                project: p.into(),
                memory_id: with_edge,
                source: "Caroline".into(),
                relation: "uses".into(),
                target: "IronMem".into(),
                valid_from: None,
                valid_until: None,
                confidence: 0.8,
            },
        )
        .await?;

        let candidates = memories_without_edges(&db, Some(p), 10).await?;
        assert_eq!(
            candidates.iter().map(|m| m.id).collect::<Vec<_>>(),
            vec![missing]
        );

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn memory_scope_kind_defaults_roundtrip_and_filter() -> Result<()> {
        let (db, path) = test_db().await?;
        let alpha = "/tmp/alpha";
        let beta = "/tmp/beta";
        let sa = create_session(&db, alpha).await?;
        let sb = create_session(&db, beta).await?;

        // m1: alpha, explicit meta row → defaults project/session.
        let m1 = insert_memory(&db, alpha, &sa, "alpha session work", Some("a")).await?;
        upsert_memory_meta(&db, m1, 0.5).await?;
        // m2: alpha, promoted to a user-scope preference.
        let m2 = insert_memory(&db, alpha, &sa, "user prefers tabs", Some("pref")).await?;
        set_memory_scope_kind(&db, m2, "user", "preference").await?;
        // m3: beta, user-scope profile.
        let m3 = insert_memory(&db, beta, &sb, "user is a rust dev", Some("profile")).await?;
        set_memory_scope_kind(&db, m3, "user", "profile").await?;
        // m4: beta, NO meta row at all (legacy) → must read as project scope.
        let m4 = insert_memory(&db, beta, &sb, "beta legacy memory", None).await?;

        // Defaults: a plain upsert_memory_meta row is project/session.
        let i1 = get_memory_meta_full(&db, m1).await?;
        assert_eq!(
            (i1.scope.as_str(), i1.kind.as_str()),
            ("project", "session")
        );
        // Round-trip of explicit scope/kind.
        let i2 = get_memory_meta_full(&db, m2).await?;
        assert_eq!(
            (i2.scope.as_str(), i2.kind.as_str()),
            ("user", "preference")
        );
        // set_memory_scope_kind upserted a row even though none existed before,
        // with the default importance preserved.
        assert!((i2.importance - 0.5).abs() < 1e-9);
        // Missing row → defaults.
        let none = get_memory_meta_full(&db, 9999).await?;
        assert_eq!(
            (none.scope.as_str(), none.kind.as_str()),
            ("project", "session")
        );

        // User-scope query is global (ignores project) → m2 + m3.
        let users = get_recent_memories_scoped(&db, "user", None, 50).await?;
        let user_ids: Vec<i64> = users.iter().map(|m| m.id).collect();
        assert!(
            user_ids.contains(&m2) && user_ids.contains(&m3),
            "both user-scoped test memories must be present"
        );
        assert!(
            !user_ids.contains(&m1) && !user_ids.contains(&m4),
            "project-scoped test memories must be absent"
        );

        // Project-scope for beta → m4 (legacy, no meta) but NOT m3 (user-scope).
        let beta_proj = get_recent_memories_scoped(&db, "project", Some(beta), 50).await?;
        let beta_ids: Vec<i64> = beta_proj.iter().map(|m| m.id).collect();
        assert!(
            beta_ids.contains(&m4),
            "legacy memory must count as project: {beta_ids:?}"
        );
        assert!(
            !beta_ids.contains(&m3),
            "user-scope excluded from project: {beta_ids:?}"
        );

        // Project-scope for alpha → m1 only (m2 is user-scope).
        let alpha_proj = get_recent_memories_scoped(&db, "project", Some(alpha), 50).await?;
        let alpha_ids: Vec<i64> = alpha_proj.iter().map(|m| m.id).collect();
        assert!(
            alpha_ids.contains(&m1) && !alpha_ids.contains(&m2),
            "{alpha_ids:?}"
        );

        // set_memory_scope_kind clamps unknown values.
        set_memory_scope_kind(&db, m1, "bogus-scope", "bogus-kind").await?;
        let i1b = get_memory_meta_full(&db, m1).await?;
        assert_eq!(
            (i1b.scope.as_str(), i1b.kind.as_str()),
            ("project", "session")
        );

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn get_memories_by_kind_filters_by_kind_and_project() -> Result<()> {
        let (db, path) = test_db().await?;
        let a = "/tmp/a";
        let b = "/tmp/b";
        let sa = create_session(&db, a).await?;
        let sb = create_session(&db, b).await?;

        let e1 = insert_memory(&db, a, &sa, "Error: x failed; Fix: edited y", Some("fix")).await?;
        set_memory_scope_kind(&db, e1, "project", "error_solution").await?;
        let e2 = insert_memory(&db, b, &sb, "Error: z failed; Fix: edited w", Some("fix")).await?;
        set_memory_scope_kind(&db, e2, "project", "error_solution").await?;
        let plain = insert_memory(&db, a, &sa, "ordinary session", Some("s")).await?;
        set_memory_scope_kind(&db, plain, "project", "session").await?;

        // Project-scoped: only a's error_solution.
        let a_fixes = get_memories_by_kind(&db, Some(a), "error_solution", 10).await?;
        let a_ids: Vec<i64> = a_fixes.iter().map(|m| m.id).collect();
        assert_eq!(a_ids, vec![e1]);

        // Global: both error_solutions, not the plain session.
        let all_fixes = get_memories_by_kind(&db, None, "error_solution", 10).await?;
        let all_ids: Vec<i64> = all_fixes.iter().map(|m| m.id).collect();
        assert!(all_ids.contains(&e1) && all_ids.contains(&e2));
        assert!(!all_ids.contains(&plain));

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn project_discovery_queries_return_cross_project_results() -> Result<()> {
        let (db, db_path) = test_db().await?;

        let alpha = "/tmp/alpha";
        let beta = "/tmp/beta";

        let alpha_session = create_session(&db, alpha).await?;
        insert_observation(
            &db,
            &alpha_session,
            alpha,
            "Read",
            Some("file"),
            Some("notes about auth middleware"),
            1024,
        )
        .await?;
        end_session(&db, &alpha_session).await?;
        insert_memory(
            &db,
            alpha,
            &alpha_session,
            "Fixed auth middleware bug and updated tunnel docs",
            Some("auth,docs"),
        )
        .await?;

        let beta_session = create_session(&db, beta).await?;
        insert_observation(
            &db,
            &beta_session,
            beta,
            "Edit",
            Some("search"),
            Some("global search plan"),
            1024,
        )
        .await?;
        end_session(&db, &beta_session).await?;
        insert_memory(
            &db,
            beta,
            &beta_session,
            "Added project discovery and global search ideas",
            Some("search,discovery"),
        )
        .await?;

        let projects = list_projects(&db, 10).await?;
        assert_eq!(projects.len(), 2);
        assert!(projects
            .iter()
            .any(|p| p.project == alpha && p.memory_count == 1));
        assert!(projects
            .iter()
            .any(|p| p.project == beta && p.memory_count == 1));

        let global = search_all_memories(&db, "auth", 10).await?;
        assert_eq!(global.len(), 1);
        assert_eq!(global[0].project, alpha);

        let sessions = list_session_history(&db, alpha, 10).await?;
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].project, alpha);
        assert_eq!(sessions[0].observation_count, 1);
        assert_eq!(sessions[0].tags.as_deref(), Some("auth,docs"));

        let _ = std::fs::remove_file(db_path);
        Ok(())
    }

    #[tokio::test]
    async fn global_search_ranks_by_relevance_not_recency() -> Result<()> {
        let (db, db_path) = test_db().await?;
        let old_session = create_session(&db, "/tmp/identity").await?;
        let exact = insert_memory(
            &db,
            "/tmp/identity",
            &old_session,
            "Founder and CEO of ExecLayer Inc., based in Monterey",
            Some("founder,execlayer"),
        )
        .await?;
        // Make the exact match strictly older than every newer, weaker match.
        sqlx::query("UPDATE memories SET created_at = 1 WHERE rowid = ?")
            .bind(exact)
            .execute(&db.pool)
            .await?;
        let new_session = create_session(&db, "/tmp/other").await?;
        for i in 0..5 {
            insert_memory(
                &db,
                "/tmp/other",
                &new_session,
                &format!(
                    "Session archive {i}: ran a build in the ExecLayer repo and pushed a branch"
                ),
                Some("session-archive"),
            )
            .await?;
        }

        let global = search_all_memories(&db, "ExecLayer founder", 3).await?;
        assert_eq!(global.first().map(|m| m.id), Some(exact));

        let _ = std::fs::remove_file(db_path);
        Ok(())
    }

    #[tokio::test]
    async fn insert_observation_truncates_multibyte_without_panicking() -> Result<()> {
        let (db, path) = test_db().await?;
        let s = create_session(&db, "/tmp/p").await?;

        // 'a'..'g' = 7 ASCII bytes, then '✓' (3 bytes) starts at byte 7, so a
        // cap of 8 lands in the MIDDLE of '✓'. The old `&o[..8]` slice panicked
        // here; under release `panic="abort"` that kills the MCP process.
        let output = "abcdefg✓✓✓✓✓ tail";
        let id = insert_observation(&db, &s, "/tmp/p", "Read", None, Some(output), 8).await?;
        assert!(id > 0, "insert must succeed, not panic");

        let obs = get_observations_for_session(&db, &s).await?;
        assert_eq!(obs.len(), 1);
        let stored = obs[0].output.as_deref().unwrap();
        assert!(stored.starts_with("abcdefg"));
        assert!(stored.ends_with("… [truncated]"));

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn insert_observation_backs_large_output_with_lossless_blob() -> Result<()> {
        let (db, path) = test_db().await?;
        let s = create_session(&db, "/tmp/p").await?;

        // ~66 KB of varied multibyte content; cap the inline preview at 2048 B.
        let big = "héllo ✓ wörld 日本語 🦀 ".repeat(2000);
        assert!(big.len() > 50_000);
        let id = insert_observation(&db, &s, "/tmp/p", "Read", None, Some(&big), 2048).await?;

        // Inline output is just a truncated preview, not the full original.
        let obs = get_observations_for_session(&db, &s).await?;
        let preview = obs[0].output.as_deref().unwrap();
        assert!(preview.len() < big.len());
        assert!(preview.ends_with("… [truncated]"));

        // output_blob resolves via CCR to the byte-exact full original.
        let blob_hash: Option<String> =
            sqlx::query("SELECT output_blob FROM observations WHERE id = $1")
                .bind(id)
                .fetch_one(&db.pool)
                .await?
                .try_get("output_blob")
                .ok()
                .flatten();
        let blob_hash = blob_hash.expect("large output must record an output_blob");
        let restored = crate::ccr::load_blob(&db, &blob_hash).await?;
        assert_eq!(
            restored,
            big.as_bytes(),
            "CCR must return the exact original"
        );

        // A small output below the cap stores no blob (no overhead).
        let small_id =
            insert_observation(&db, &s, "/tmp/p", "Read", None, Some("tiny"), 2048).await?;
        let small_blob: Option<String> =
            sqlx::query("SELECT output_blob FROM observations WHERE id = $1")
                .bind(small_id)
                .fetch_one(&db.pool)
                .await?
                .try_get("output_blob")
                .ok()
                .flatten();
        assert!(
            small_blob.is_none(),
            "small output should not allocate a blob"
        );

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn governance_requires_consent_for_phi_and_pii() -> Result<()> {
        let (db, path) = test_db().await?;
        let s = create_session(&db, "/tmp/p").await?;
        let id = insert_memory(&db, "/tmp/p", &s, "patient detail", Some("phi")).await?;

        let mut denied = crate::governance::MemoryGovernance::explicit();
        denied.classification = crate::governance::DataClassification::Phi;
        assert!(
            apply_memory_governance(&db, id, "project", "session", &denied, None, "remember")
                .await
                .is_err(),
            "PHI without granted consent must fail closed"
        );

        denied.consent_state = Some(crate::governance::ConsentState::Granted);
        apply_memory_governance(&db, id, "project", "session", &denied, None, "remember").await?;
        let info = get_memory_meta_full(&db, id).await?;
        assert_eq!(info.classification, "phi");
        assert_eq!(info.consent_state.as_deref(), Some("granted"));

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn direct_and_derived_writes_preserve_one_evidence_root() -> Result<()> {
        let (db, path) = test_db().await?;
        let session = create_session(&db, "/tmp/evidence").await?;

        let root_id = insert_memory(&db, "/tmp/evidence", &session, "direct source", None).await?;
        apply_memory_governance(
            &db,
            root_id,
            "project",
            "fact",
            &crate::governance::MemoryGovernance::explicit(),
            Some("test"),
            "remember",
        )
        .await?;
        let child_id = insert_memory(&db, "/tmp/evidence", &session, "derived child", None).await?;
        apply_memory_governance(
            &db,
            child_id,
            "project",
            "fact",
            &crate::governance::MemoryGovernance::derived_from(root_id),
            Some("test"),
            "derive",
        )
        .await?;
        let grandchild_id =
            insert_memory(&db, "/tmp/evidence", &session, "derived grandchild", None).await?;
        apply_memory_governance(
            &db,
            grandchild_id,
            "project",
            "fact",
            &crate::governance::MemoryGovernance::derived_from(child_id),
            Some("test"),
            "derive",
        )
        .await?;

        let root = get_memory_meta_full(&db, root_id).await?;
        let child = get_memory_meta_full(&db, child_id).await?;
        let grandchild = get_memory_meta_full(&db, grandchild_id).await?;
        assert_eq!(root.derivation_depth, 0);
        assert_eq!(child.derivation_depth, 1);
        assert_eq!(grandchild.derivation_depth, 2);
        assert_eq!(child.evidence_root_id, root.evidence_root_id);
        assert_eq!(grandchild.evidence_root_id, root.evidence_root_id);
        assert_eq!(memory_evidence_roots(&db, grandchild_id).await?.len(), 1);

        let inventory = evidence_inventory(&db).await?;
        assert_eq!(inventory.memories, 3);
        assert_eq!(inventory.independent_roots, 1);
        assert_eq!(inventory.direct_memories, 1);
        assert_eq!(inventory.derived_memories, 2);
        assert_eq!(inventory.maximum_derivation_depth, 2);
        assert_eq!(inventory.missing_roots, 0);

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn source_less_direct_writes_receive_distinct_durable_roots() -> Result<()> {
        let (db, path) = test_db().await?;
        let first = insert_memory(&db, "/tmp/evidence", "remember", "same fact", None).await?;
        let second = insert_memory(&db, "/tmp/evidence", "remember", "same fact", None).await?;
        let governance = crate::governance::MemoryGovernance::explicit();
        apply_memory_governance(
            &db,
            first,
            "project",
            "fact",
            &governance,
            Some("test"),
            "remember",
        )
        .await?;
        let first_root = get_memory_meta_full(&db, first)
            .await?
            .evidence_root_id
            .expect("first root");
        apply_memory_governance(
            &db,
            first,
            "project",
            "fact",
            &governance,
            Some("test"),
            "update",
        )
        .await?;
        assert_eq!(
            get_memory_meta_full(&db, first).await?.evidence_root_id,
            Some(first_root.clone()),
            "a stored UUID root must survive later governance updates"
        );

        apply_memory_governance(
            &db,
            second,
            "project",
            "fact",
            &governance,
            Some("test"),
            "remember",
        )
        .await?;
        let second_root = get_memory_meta_full(&db, second)
            .await?
            .evidence_root_id
            .expect("second root");
        assert_ne!(
            first_root, second_root,
            "separate direct observations are independent even when text matches"
        );

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn multi_source_evidence_deduplicates_roots_and_enforces_namespace() -> Result<()> {
        let (db, path) = test_db().await?;
        let session = create_session(&db, "/tmp/evidence").await?;
        let first = insert_memory(&db, "/tmp/evidence", &session, "source one", None).await?;
        let second = insert_memory(&db, "/tmp/evidence", &session, "source two", None).await?;
        for id in [first, second] {
            apply_memory_governance(
                &db,
                id,
                "project",
                "fact",
                &crate::governance::MemoryGovernance::explicit(),
                Some("test"),
                "remember",
            )
            .await?;
        }
        let derived = insert_memory(&db, "/tmp/evidence", &session, "synthesis", None).await?;
        apply_memory_governance(
            &db,
            derived,
            "project",
            "inference",
            &crate::governance::MemoryGovernance::derived_from(first),
            Some("test"),
            "derive",
        )
        .await?;
        assert_eq!(
            add_supporting_evidence_from_memories(&db, derived, &[first, second, second]).await?,
            1
        );
        assert_eq!(memory_evidence_roots(&db, derived).await?.len(), 2);

        let foreign = insert_memory(&db, "/tmp/evidence", &session, "foreign", None).await?;
        let mut foreign_governance = crate::governance::MemoryGovernance::explicit();
        foreign_governance.namespace = "tenant-b".to_string();
        apply_memory_governance(
            &db,
            foreign,
            "project",
            "fact",
            &foreign_governance,
            Some("test"),
            "remember",
        )
        .await?;
        assert!(
            add_supporting_evidence_from_memories(&db, derived, &[foreign])
                .await
                .is_err(),
            "cross-namespace evidence must be rejected"
        );

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn evidence_repair_is_idempotent_and_reports_broken_parents() -> Result<()> {
        let (db, path) = test_db().await?;
        let session = create_session(&db, "/tmp/evidence").await?;
        let id = insert_memory(&db, "/tmp/evidence", &session, "legacy orphan", None).await?;
        sqlx::query(
            "UPDATE memory_meta
             SET parent_memory_id = 999999, evidence_root_id = NULL, derivation_depth = 0
             WHERE memory_id = $1",
        )
        .bind(id)
        .execute(&db.pool)
        .await?;
        sqlx::query("DELETE FROM memory_evidence_roots WHERE memory_id = $1")
            .bind(id)
            .execute(&db.pool)
            .await?;

        let repaired = repair_evidence_roots(&db).await?;
        assert_eq!(repaired.broken_parent_memory_ids, vec![id]);
        assert_eq!(repaired.new_roots, 1);
        assert_eq!(repaired.roots_backfilled, 1);
        let meta = get_memory_meta_full(&db, id).await?;
        assert!(meta.evidence_root_id.is_some());
        assert_eq!(meta.derivation_depth, 0);

        let repeated = repair_evidence_roots(&db).await?;
        assert_eq!(repeated.roots_backfilled, 0);
        assert!(repeated.broken_parent_memory_ids.is_empty());

        let migration = evidence_root_migration_report(&db)
            .await?
            .expect("startup migration report");
        assert_eq!(migration.0, "complete");
        assert!(migration.1.cycle_memory_ids.is_empty());

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn evidence_repair_detects_parent_cycles_without_assigning_roots() -> Result<()> {
        let (db, path) = test_db().await?;
        let session = create_session(&db, "/tmp/evidence").await?;
        let first = insert_memory(&db, "/tmp/evidence", &session, "cycle one", None).await?;
        let second = insert_memory(&db, "/tmp/evidence", &session, "cycle two", None).await?;
        sqlx::query(
            "UPDATE memory_meta
             SET parent_memory_id = CASE memory_id WHEN $1 THEN $2 ELSE $1 END,
                 evidence_root_id = NULL,
                 derivation_depth = 0
             WHERE memory_id IN ($1, $2)",
        )
        .bind(first)
        .bind(second)
        .execute(&db.pool)
        .await?;
        sqlx::query("DELETE FROM memory_evidence_roots WHERE memory_id IN ($1, $2)")
            .bind(first)
            .bind(second)
            .execute(&db.pool)
            .await?;

        let report = repair_evidence_roots(&db).await?;
        assert_eq!(report.cycle_memory_ids, vec![first, second]);
        assert!(get_memory_meta_full(&db, first)
            .await?
            .evidence_root_id
            .is_none());
        assert!(get_memory_meta_full(&db, second)
            .await?
            .evidence_root_id
            .is_none());

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn startup_migration_backfills_legacy_memories_without_meta_rows() -> Result<()> {
        let path = std::env::temp_dir().join(format!(
            "ironmem-evidence-legacy-{}.db",
            uuid::Uuid::new_v4()
        ));
        let path = path.to_string_lossy().to_string();
        let db = Database::new(&path).await?;
        sqlx::query(
            "CREATE VIRTUAL TABLE memories USING fts5(
                project, session_id, summary, tags, created_at UNINDEXED
             )",
        )
        .execute(&db.pool)
        .await?;
        sqlx::query(
            "INSERT INTO memories(project, session_id, summary, tags, created_at)
             VALUES('/legacy', 'legacy-session', 'legacy source', NULL, 10)",
        )
        .execute(&db.pool)
        .await?;

        db.migrate().await?;
        let meta = get_memory_meta_full(&db, 1).await?;
        assert!(meta.evidence_root_id.is_some());
        assert_eq!(meta.derivation_depth, 0);
        assert_eq!(memory_evidence_roots(&db, 1).await?.len(), 1);
        let (status, report) = evidence_root_migration_report(&db)
            .await?
            .expect("migration report");
        assert_eq!(status, "complete");
        assert_eq!(report.meta_rows_created, 1);
        assert_eq!(report.roots_backfilled, 1);

        // A direct legacy writer can add a row after the migration was marked
        // complete. The next startup must repair it instead of trusting the old
        // completion marker forever.
        sqlx::query(
            "INSERT INTO memories(project, session_id, summary, tags, created_at)
             VALUES('/legacy', 'legacy-session', 'late legacy source', NULL, 11)",
        )
        .execute(&db.pool)
        .await?;
        db.migrate().await?;
        let late = get_memory_meta_full(&db, 2).await?;
        assert!(late.evidence_root_id.is_some());
        assert_eq!(memory_evidence_roots(&db, 2).await?.len(), 1);

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn startup_migration_fails_closed_and_stores_cycle_report() -> Result<()> {
        let (db, path) = test_db().await?;
        let session = create_session(&db, "/tmp/evidence").await?;
        let first = insert_memory(&db, "/tmp/evidence", &session, "cycle a", None).await?;
        let second = insert_memory(&db, "/tmp/evidence", &session, "cycle b", None).await?;
        sqlx::query(
            "UPDATE memory_meta
             SET parent_memory_id = CASE memory_id WHEN $1 THEN $2 ELSE $1 END,
                 evidence_root_id = NULL,
                 derivation_depth = 0
             WHERE memory_id IN ($1, $2)",
        )
        .bind(first)
        .bind(second)
        .execute(&db.pool)
        .await?;
        sqlx::query("DELETE FROM memory_evidence_roots WHERE memory_id IN ($1, $2)")
            .bind(first)
            .bind(second)
            .execute(&db.pool)
            .await?;
        sqlx::query("DELETE FROM schema_migrations WHERE migration_id = $1")
            .bind(EVIDENCE_ROOT_MIGRATION_ID)
            .execute(&db.pool)
            .await?;

        let error = db
            .migrate()
            .await
            .expect_err("lineage cycles must fail migration");
        assert!(error.to_string().contains("parent cycle"));
        let (status, report) = evidence_root_migration_report(&db)
            .await?
            .expect("failed migration report");
        assert_eq!(status, "failed");
        assert_eq!(report.cycle_memory_ids, vec![first, second]);

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn namespace_filters_recall_boundaries() -> Result<()> {
        let (db, path) = test_db().await?;
        let s = create_session(&db, "/tmp/p").await?;
        let local = insert_memory(&db, "/tmp/p", &s, "alpha local fact", None).await?;
        upsert_memory_meta(&db, local, 0.5).await?;
        set_memory_scope_kind(&db, local, "project", "fact").await?;
        apply_memory_governance(
            &db,
            local,
            "project",
            "fact",
            &crate::governance::MemoryGovernance::explicit(),
            None,
            "remember",
        )
        .await?;

        let other = insert_memory(&db, "/tmp/p", &s, "alpha tenant fact", None).await?;
        upsert_memory_meta(&db, other, 0.5).await?;
        set_memory_scope_kind(&db, other, "project", "fact").await?;
        let mut gov = crate::governance::MemoryGovernance::explicit();
        gov.namespace = "tenant-a".to_string();
        apply_memory_governance(&db, other, "project", "fact", &gov, None, "remember").await?;

        let local_hits = search_memories(&db, "/tmp/p", "alpha", 10).await?;
        assert_eq!(
            local_hits.iter().map(|m| m.id).collect::<Vec<_>>(),
            vec![local]
        );
        let tenant_hits =
            search_memories_in_namespace(&db, "tenant-a", "/tmp/p", "alpha", 10).await?;
        assert_eq!(
            tenant_hits.iter().map(|m| m.id).collect::<Vec<_>>(),
            vec![other]
        );

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn governed_delete_writes_ledger_and_removes_recall() -> Result<()> {
        let (db, path) = test_db().await?;
        let s = create_session(&db, "/tmp/p").await?;
        let id = insert_memory(&db, "/tmp/p", &s, "delete me", None).await?;
        upsert_memory_meta(&db, id, 0.5).await?;
        set_memory_scope_kind(&db, id, "project", "session").await?;
        apply_memory_governance(
            &db,
            id,
            "project",
            "session",
            &crate::governance::MemoryGovernance::explicit(),
            Some("test"),
            "remember",
        )
        .await?;

        assert!(governed_delete_memory(&db, id, Some("test"), Some("unit test")).await?);
        assert!(get_memory_by_id(&db, id).await?.is_none());
        let replacement = insert_memory(&db, "/tmp/p", &s, "replacement", None).await?;
        assert!(
            replacement > id,
            "SQLite must not reuse a row id whose audit metadata is retained"
        );
        let ledger = memory_ledger_for_memory(&db, id).await?;
        assert!(ledger.iter().any(|e| e.op_type == "remember"));
        assert!(ledger.iter().any(|e| e.op_type == "forget"));

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn memory_creation_rolls_back_row_meta_and_identity_on_evidence_failure() -> Result<()> {
        let (db, path) = test_db().await?;
        let session = create_session(&db, "atomic").await?;
        sqlx::query("CREATE TRIGGER fixture_reject_evidence BEFORE INSERT ON memory_evidence_roots BEGIN SELECT RAISE(ABORT,'fixture evidence failure'); END").execute(&db.pool).await?;
        assert!(
            insert_memory(&db, "atomic", &session, "must rollback", None)
                .await
                .is_err()
        );
        for table in ["memories", "memory_meta", "memory_evidence_roots"] {
            let count: i64 = sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT COUNT(*) AS n FROM {table}"
            )))
            .fetch_one(&db.pool)
            .await?
            .get("n");
            assert_eq!(count, 0, "partial memory remained in {table}");
        }
        sqlx::query("DROP TRIGGER fixture_reject_evidence")
            .execute(&db.pool)
            .await?;
        let id = insert_memory(&db, "atomic", &session, "complete", None).await?;
        assert!(get_memory_by_id(&db, id).await?.is_some());
        assert_eq!(memory_evidence_roots(&db, id).await?.len(), 1);
        db.pool.close().await;
        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn influence_policy_is_sparse_versioned_ledgered_and_legal_hold_safe() -> Result<()> {
        let (db, path) = test_db().await?;
        let session = create_session(&db, "/tmp/policy").await?;
        let memory_id = insert_memory(
            &db,
            "/tmp/policy",
            &session,
            "policy-controlled memory",
            None,
        )
        .await?;
        let mut governance = crate::governance::MemoryGovernance::explicit();
        governance.legal_hold = true;
        apply_memory_governance(
            &db,
            memory_id,
            "project",
            "fact",
            &governance,
            Some("test"),
            "remember",
        )
        .await?;

        let count: i64 = sqlx::query("SELECT COUNT(*) AS count FROM memory_influence_policy")
            .fetch_one(&db.pool)
            .await?
            .get("count");
        assert_eq!(count, 0, "permissive defaults must stay implicit");
        let default = get_memory_influence_policy(&db, memory_id, "local").await?;
        assert!(!default.explicit);
        assert!(default.policy.is_permissive());

        let principal = PolicyPrincipal::local_operator("operator:test");
        let first_request = PolicyMutationRequest {
            expected_version: 1,
            patch: crate::influence::MemoryInfluencePolicyPatch {
                state: Some(crate::influence::InfluenceState::Blocked),
                denied_task_types: Some(vec!["Deploy Prod".to_string()]),
                ..Default::default()
            },
            reason: "prevent action use while evidence is reviewed".to_string(),
            request_id: "policy-test-1".to_string(),
        };
        let updated =
            update_memory_influence_policy(&db, memory_id, "local", &principal, &first_request)
                .await?;
        assert_eq!(updated.policy.version, 2);
        assert_eq!(
            updated.policy.state,
            crate::influence::InfluenceState::Blocked
        );
        assert_eq!(updated.policy.denied_task_types, ["deploy_prod"]);

        let ledger = memory_ledger_for_memory(&db, memory_id).await?;
        let transition = ledger
            .iter()
            .find(|entry| entry.op_type == "influence_policy_update")
            .expect("policy transition ledger entry");
        let payload: serde_json::Value = serde_json::from_str(&transition.payload)?;
        assert_eq!(payload["old_version"], 1);
        assert_eq!(payload["new_version"], 2);
        assert_eq!(payload["authority"], "local_operator");
        assert_eq!(payload["request_id"], "policy-test-1");

        let stale = update_memory_influence_policy(
            &db,
            memory_id,
            "local",
            &principal,
            &PolicyMutationRequest {
                expected_version: 1,
                patch: crate::influence::MemoryInfluencePolicyPatch {
                    state: Some(crate::influence::InfluenceState::Eligible),
                    ..Default::default()
                },
                reason: "stale writer".to_string(),
                request_id: "policy-test-stale".to_string(),
            },
        )
        .await
        .expect_err("stale policy update must fail");
        assert!(matches!(
            crate::influence::policy_error(&stale),
            Some(PolicyError::VersionConflict {
                expected: 1,
                actual: 2
            })
        ));
        assert_eq!(
            get_memory_influence_policy(&db, memory_id, "local")
                .await?
                .policy
                .state,
            crate::influence::InfluenceState::Blocked
        );

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    #[tokio::test]
    async fn influence_policy_cleanup_is_explicitly_child_first() -> Result<()> {
        let (db, path) = test_db().await?;
        let session = create_session(&db, "/tmp/policy-cleanup").await?;
        let memory_id =
            insert_memory(&db, "/tmp/policy-cleanup", &session, "cleanup policy", None).await?;
        update_memory_influence_policy(
            &db,
            memory_id,
            "local",
            &PolicyPrincipal::local_operator("operator:test"),
            &PolicyMutationRequest {
                expected_version: 1,
                patch: crate::influence::MemoryInfluencePolicyPatch {
                    state: Some(crate::influence::InfluenceState::Blocked),
                    ..Default::default()
                },
                reason: "cleanup test".to_string(),
                request_id: "policy-cleanup".to_string(),
            },
        )
        .await?;
        delete_memory_meta(&db, memory_id).await?;
        let count: i64 = sqlx::query(
            "SELECT COUNT(*) AS count FROM memory_influence_policy WHERE memory_id = $1",
        )
        .bind(memory_id)
        .fetch_one(&db.pool)
        .await?
        .get("count");
        assert_eq!(count, 0);

        let _ = std::fs::remove_file(path);
        Ok(())
    }

    /// Regression for the production fork first observed at ledger entry 11245.
    /// Concurrent writers must all succeed and every entry must reference the
    /// immediately preceding entry; reading the head and inserting separately
    /// allows multiple children to select the same predecessor.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_ledger_appends_remain_linear() -> Result<()> {
        let (db, path) = test_db().await?;
        let writers = 32;
        let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(writers));
        let mut tasks = tokio::task::JoinSet::new();

        for memory_id in 1..=writers as i64 {
            let db = db.clone();
            let barrier = barrier.clone();
            tasks.spawn(async move {
                barrier.wait().await;
                append_memory_ledger(
                    &db,
                    "concurrent-test",
                    Some(memory_id),
                    "remember",
                    Some("test"),
                    &format!(r#"{{"memory_id":{memory_id}}}"#),
                )
                .await
            });
        }

        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while let Some(result) = tasks.join_next().await {
                result??;
            }
            Ok::<(), anyhow::Error>(())
        })
        .await
        .map_err(|_| anyhow::anyhow!("concurrent ledger appends timed out"))??;

        let entries = memory_ledger_for_namespace(&db, "concurrent-test").await?;
        assert_eq!(entries.len(), writers);
        let mut expected_prev = None;
        for entry in entries {
            assert_eq!(
                entry.prev_hash, expected_prev,
                "ledger fork detected at entry {}",
                entry.id
            );
            expected_prev = Some(entry.entry_hash);
        }

        let _ = std::fs::remove_file(path);
        Ok(())
    }
}

#[cfg(test)]
mod postgres_transport_tests {
    use super::postgres_transport;

    #[test]
    fn remote_postgres_verifies_certificates_by_default() {
        for raw in [
            "postgres://db.example.org/memory",
            "postgresql://user:pass@db.example.org/memory?application_name=ironmem",
            "postgres://localhost/test?hostaddr=192.0.2.10",
            "postgres://localhost/test?host=db.example.org",
            "postgres:///test",
        ] {
            let result = postgres_transport(raw).unwrap();
            assert!(result.ends_with("sslmode=verify-full"));
            assert!(result.starts_with(raw));
        }
        for raw in [
            "postgres://127.0.0.1/test",
            "postgres://[::1]/test",
            "postgres://localhost/test?host=/tmp/socket",
            "postgres://remote.example.org/test?ssl-mode=disable",
            "postgres://remote.example.org/test?sslmode=verify-full",
        ] {
            assert_eq!(postgres_transport(raw).unwrap(), raw);
        }
        assert!(postgres_transport("postgres://db/test?sslmode=disable&ssl-mode=require").is_err());
    }
}
