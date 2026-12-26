//! Recall scope and optional SQLite source search. No connector parameters.
use crate::{
    db::{self, Database, Memory},
    sqlx::{self, Row},
};
use anyhow::Result;
use std::sync::OnceLock;

static RESEARCH: OnceLock<()> = OnceLock::new();
pub fn research_mode() {
    let _ = RESEARCH.set(());
}

// Verified imports only. Do not classify a project by a substring or a tag.
fn imports() -> &'static [String] {
    static PATHS: OnceLock<Vec<String>> = OnceLock::new();
    PATHS.get_or_init(|| {
        [26, 30, 41, 42, 43, 44, 47, 48, 49, 50]
            .into_iter()
            .flat_map(|n| ["hybrid", "session"].map(|s| format!("/benchmark/locomo/conv-{n}__{s}")))
            .collect()
    })
}
pub fn ordinary(project: &str) -> bool {
    RESEARCH.get().is_some() || !imports().iter().any(|p| p == project)
}

// Only static schema names and the literal manifest above enter this fragment.
pub fn scope(column: &'static str) -> String {
    if RESEARCH.get().is_some() {
        return "1=1".into();
    }
    format!("{column} NOT IN ('{}')", imports().join("','"))
}

pub(crate) async fn enabled(db: &Database) -> Result<bool> {
    if db.backend != db::Backend::Sqlite {
        return Ok(false);
    }
    Ok(
        sqlx::query("SELECT 1 FROM sqlite_master WHERE name='iron_source_v2' AND type='table'")
            .fetch_optional(&db.pool)
            .await?
            .is_some(),
    )
}

// A policy on the parent disqualifies it from the extra signal. The normal
// delivery gate still evaluates the resulting parent. Never return snippets.
const ELIGIBLE:&str="mm.kind='session' AND mm.session_blob IS NOT NULL AND mm.tombstoned_at IS NULL
 AND (mm.expires_at IS NULL OR mm.expires_at>unixepoch())
 AND mm.classification IN ('internal','public') AND (mm.consent_state IS NULL OR mm.consent_state='granted')
 AND NOT EXISTS(SELECT 1 FROM memory_edges e WHERE e.memory_id=mm.memory_id AND e.superseded_by IS NOT NULL)
 AND NOT EXISTS(SELECT 1 FROM assertion_events a WHERE a.memory_id=mm.memory_id)
 AND mm.parent_memory_id IS NULL AND mm.derivation_depth=0 AND NOT EXISTS (SELECT 1 FROM memory_influence_policy ip WHERE ip.memory_id=mm.memory_id)";

const INVALIDATIONS:[(&str,&str,&str);6]=[
 ("assertion","INSERT ON assertion_events","NEW.memory_id"),
 ("meta","UPDATE OF namespace,classification,session_blob,kind,consent_state,scope,expires_at,tombstoned_at,retention_policy_id,parent_memory_id,derivation_depth ON memory_meta","OLD.memory_id"),
 ("delete","DELETE ON memory_meta","OLD.memory_id"),
 ("policy","INSERT ON memory_influence_policy","NEW.memory_id"),
 ("policy_update","UPDATE ON memory_influence_policy","NEW.memory_id"),
 ("edge","UPDATE OF superseded_by ON memory_edges WHEN NEW.superseded_by IS NOT NULL","NEW.memory_id")];

pub async fn retire(db: &Database) -> Result<()> {
    let mut tx = db::begin_write(db).await?;
    for (name, _, _) in INVALIDATIONS {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "DROP TRIGGER IF EXISTS iron_retire_{name}"
        )))
        .execute(&mut *tx)
        .await?;
    }
    for ddl in [
        "DROP TABLE IF EXISTS iron_source_v2",
        "DROP TABLE IF EXISTS iron_source_link_v2",
        "DROP TABLE IF EXISTS iron_source_v1",
        "DROP TABLE IF EXISTS iron_source_link_v1",
    ] {
        sqlx::query(ddl).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

fn is_search(line: &str) -> bool {
    line.starts_with("input:")
        && ["rg ", "grep ", "search_query", "find ", "search_global"]
            .iter()
            .any(|q| line.contains(q))
}

// Quotes request contiguous tokens. Search commands cannot corroborate a claim.
pub fn quoted(query: &str) -> Option<&str> {
    let text = query.trim().strip_prefix('"')?.strip_suffix('"')?.trim();
    (!text.contains('"') && text.chars().any(char::is_alphanumeric)).then_some(text)
}

// Keep ordinary hyphenated prose in the fusion path. A part number inside
// a question is a constraint even when the remaining words are common.
pub fn identifier(query: &str) -> Option<&str> {
    let q = query.trim();
    let mut tokens = q
        .split_whitespace()
        .map(|s| s.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|s| {
            s.len() <= 100
                && s.contains('-')
                && s.chars().any(char::is_alphabetic)
                && (s.chars().any(|c| c.is_ascii_digit()) || !q.contains(char::is_whitespace))
                && s.split('-')
                    .all(|t| !t.is_empty() && t.chars().all(char::is_alphanumeric))
        });
    let first = tokens.next()?;
    tokens.next().is_none().then_some(first)
}

pub fn family_query(query: &str) -> bool {
    identifier(query).is_some()
        && query.split_whitespace().any(|w| {
            w.trim_matches(|c: char| !c.is_alphabetic())
                .eq_ignore_ascii_case("family")
        })
}

pub async fn index(db: &Database, id: i64, hash: &str, body: &str) -> Result<()> {
    if !enabled(db).await? {
        return Ok(());
    }
    let mut tx = db::begin_write(db).await?;
    let sql=format!("SELECT 1 FROM memory_meta mm JOIN memories m ON m.rowid=mm.memory_id WHERE mm.memory_id=$1 AND mm.session_blob=$2 AND {ELIGIBLE} AND {}",scope("m.project"));
    if sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .bind(hash)
        .fetch_optional(&mut *tx)
        .await?
        .is_some()
    {
        let (mut main, mut searches) = (String::new(), String::new());
        for line in body.lines() {
            let dst = if is_search(line) {
                &mut searches
            } else {
                &mut main
            };
            dst.push_str(line);
            dst.push('\n');
        }
        sqlx::query(
            "INSERT OR REPLACE INTO iron_source_v2(rowid,terms,diagnostic) VALUES($1,$2,$3)",
        )
        .bind(id)
        .bind(main)
        .bind(searches)
        .execute(&mut *tx)
        .await?;
        sqlx::query("INSERT OR REPLACE INTO iron_source_link_v2(memory_id,hash,project,namespace) SELECT $1,$2,m.project,COALESCE(mm.namespace,'local') FROM memories m JOIN memory_meta mm ON mm.memory_id=m.rowid WHERE m.rowid=$1")
            .bind(id)
            .bind(hash)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn backfill(db: &Database, apply: bool) -> Result<()> {
    anyhow::ensure!(
        db.backend == db::Backend::Sqlite,
        "Source index requires SQLite"
    );
    let sql=format!("SELECT mm.memory_id, mm.session_blob FROM memory_meta mm JOIN memories m ON m.rowid=mm.memory_id WHERE {ELIGIBLE} AND {} ORDER BY mm.memory_id",scope("m.project"));
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .fetch_all(&db.pool)
        .await?;
    println!("Eligible session transcripts = {}", rows.len());
    if !apply {
        return Ok(());
    }
    let mut tx = db::begin_write(db).await?;
    sqlx::query("CREATE TABLE IF NOT EXISTS iron_source_link_v2(memory_id INTEGER PRIMARY KEY, hash TEXT NOT NULL, project TEXT NOT NULL,namespace TEXT NOT NULL)").execute(&mut *tx).await?;
    sqlx::query("CREATE VIRTUAL TABLE IF NOT EXISTS iron_source_v2 USING fts5(terms,diagnostic, content='', contentless_delete=1)").execute(&mut *tx).await?;
    for (name, action, key) in INVALIDATIONS {
        let ddl=format!("CREATE TRIGGER IF NOT EXISTS iron_retire_{name} AFTER {action} BEGIN DELETE FROM iron_source_v2 WHERE rowid={key}; DELETE FROM iron_source_link_v2 WHERE memory_id={key}; END");
        sqlx::query(sqlx::AssertSqlSafe(ddl))
            .execute(&mut *tx)
            .await?;
    }
    // Expiry has no write event. Also sweep missing and moved FTS parents.
    let prune=format!("DELETE FROM iron_source_link_v2 AS l WHERE NOT EXISTS(SELECT 1 FROM memories m JOIN memory_meta mm ON mm.memory_id=m.rowid WHERE m.rowid=l.memory_id AND m.project=l.project AND COALESCE(mm.namespace,'local')=l.namespace AND mm.session_blob=l.hash AND {ELIGIBLE} AND {})",scope("m.project"));
    sqlx::query(sqlx::AssertSqlSafe(prune))
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "DELETE FROM iron_source_v2 WHERE rowid NOT IN (SELECT memory_id FROM iron_source_link_v2)",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM iron_source_link_v2 WHERE memory_id NOT IN (SELECT rowid FROM iron_source_v2)",
    )
    .execute(&mut *tx)
    .await?;
    for ddl in [
        "DROP TABLE IF EXISTS iron_source_v1",
        "DROP TABLE IF EXISTS iron_source_link_v1",
    ] {
        sqlx::query(ddl).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    let mut errors = 0;
    for r in rows {
        let id: i64 = r.get("memory_id");
        let hash: String = r.get("session_blob");
        if sqlx::query("SELECT 1 FROM iron_source_link_v2 WHERE memory_id=$1 AND hash=$2")
            .bind(id)
            .bind(&hash)
            .fetch_optional(&db.pool)
            .await?
            .is_some()
        {
            continue;
        }
        match crate::ccr::load_blob(db, &hash).await {
            Ok(bytes) => index(db, id, &hash, std::str::from_utf8(&bytes)?).await?,
            Err(_) => {
                errors += 1;
                eprintln!("Cannot verify transcript for memory {id}");
            }
        }
    }
    anyhow::ensure!(errors == 0, "{errors} unreadable transcripts");
    Ok(())
}

// Re-read scope at the final boundary, including when influence is disabled.
// Never let an in-flight search deliver stale metadata after a move or denial.
pub async fn recheck(
    db: &Database,
    namespace: &str,
    memories: &mut Vec<Memory>,
    enforce_policy: bool,
) -> Result<()> {
    if memories.is_empty() || !enabled(db).await? {
        return Ok(());
    }
    let ids = memories
        .iter()
        .map(|m| m.id.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let sql=format!("SELECT m.rowid AS id,m.project FROM memories m JOIN memory_meta mm ON mm.memory_id=m.rowid
        WHERE m.rowid IN ({ids}) AND COALESCE(mm.namespace,'local')=$1
        AND mm.tombstoned_at IS NULL AND (mm.expires_at IS NULL OR mm.expires_at>unixepoch())
        AND (mm.consent_state IS NULL OR mm.consent_state='granted')
        AND mm.classification IN ('public','internal')
        AND ($2=1 OR NOT EXISTS(SELECT 1 FROM memory_influence_policy p WHERE p.memory_id=m.rowid))");
    let current = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(crate::governance::normalize_namespace(namespace))
        .bind(i64::from(enforce_policy))
        .fetch_all(&db.pool)
        .await?
        .into_iter()
        .map(|r| (r.get::<i64, _>("id"), r.get::<String, _>("project")))
        .collect::<std::collections::HashMap<_, _>>();
    memories.retain(|m| current.get(&m.id) == Some(&m.project));
    Ok(())
}

pub async fn sources(
    db: &Database,
    ns: &str,
    project: Option<&str>,
    q: &str,
    limit: usize,
) -> Result<Vec<Memory>> {
    let strict = quoted(q);
    let family = strict.is_none() && family_query(q);
    let q = strict.or_else(|| identifier(q)).unwrap_or(q.trim());
    if q.len() > 180
        || q.chars().filter(|c| c.is_alphanumeric()).count() < 3
        || !enabled(db).await?
    {
        return Ok(vec![]);
    }
    let sql=format!("SELECT s.rowid AS id FROM iron_source_v2 s JOIN iron_source_link_v2 l ON l.memory_id=s.rowid
 JOIN memory_meta mm ON mm.memory_id=l.memory_id AND mm.session_blob=l.hash JOIN memories m ON m.rowid=s.rowid
 WHERE iron_source_v2 MATCH $1 AND m.project=l.project AND l.namespace=$2 AND COALESCE(mm.namespace,'local')=$2 AND ($3 IS NULL OR m.project=$3)
 AND {ELIGIBLE} AND {} ORDER BY bm25(iron_source_v2,1.0,0.01), m.created_at DESC, s.rowid DESC LIMIT $4",scope("m.project"));
    let mut term = format!("\"{}\"", q.replace('"', "\"\""));
    if strict.is_some() {
        term.insert_str(0, "terms : ");
    }
    if family {
        term.push('*');
    }
    let ids = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(term)
        .bind(crate::governance::normalize_namespace(ns))
        .bind(project)
        .bind(limit as i64)
        .fetch_all(&db.pool)
        .await?
        .iter()
        .map(|r| r.get("id"))
        .collect::<Vec<_>>();
    db::memories_by_ids_in_namespace(db, &ids, ns).await
}

// Add only a bounded overview. Never replace an existing chunk or merge
// observations received after closure into an older transcript.
pub async fn repair_skims(db: &Database, apply: bool) -> Result<()> {
    anyhow::ensure!(db.backend == db::Backend::Sqlite, "SQLite only");
    let eligible=format!("{ELIGIBLE} AND mm.namespace='local' AND {} AND NOT EXISTS (SELECT 1 FROM memory_chunks c WHERE c.memory_id=m.rowid)",scope("m.project"));
    let sql=format!("SELECT m.rowid AS id,mm.session_blob FROM memories m JOIN memory_meta mm ON m.rowid=mm.memory_id WHERE {eligible}");
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .fetch_all(&db.pool)
        .await?;
    let mut repaired = 0;
    for row in rows {
        let id: i64 = row.get("id");
        let hash: String = row.get("session_blob");
        let Ok(bytes) = crate::ccr::load_blob(db, &hash).await else {
            println!("{id} unreadable source");
            continue;
        };
        if bytes.is_empty() {
            println!("{id} empty source");
            continue;
        }
        println!("{id} verified overview");
        if !apply {
            continue;
        }
        let sql=format!("INSERT INTO memory_chunks(chunk_id,project,memory_id,session_id,ordinal,density,kind,title,summary,source_hash,source_start,source_end,token_estimate,created_at)
        SELECT $1,m.project,m.rowid,m.session_id,0,'low','session','Recovered overview',substr(m.summary,1,400),mm.session_blob,0,$2,100,unixepoch() FROM memories m JOIN memory_meta mm ON mm.memory_id=m.rowid WHERE m.rowid=$3 AND mm.session_blob=$4 AND {eligible}");
        repaired += sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(format!("mem:{id}:overview"))
            .bind(bytes.len() as i64)
            .bind(id)
            .bind(hash)
            .execute(&db.pool)
            .await?
            .rows_affected();
    }
    println!("Restored {repaired} overviews");
    Ok(())
}

pub async fn doctor(db: &Database, json: bool) -> Result<()> {
    anyhow::ensure!(db.backend == db::Backend::Sqlite, "Doctor requires SQLite");
    let mut report = serde_json::Map::new();
    report.insert("account_connectivity".into(), "unknown (offline)".into());
    let mut checks=vec![
 ("last_extraction","SELECT MAX(completed_at) FROM extraction_receipts"),
 ("last_useful_extraction","SELECT MAX(completed_at) FROM extraction_receipts WHERE status='complete' AND fact_count+procedure_count>0"),
 ("uncompressed_with_events","SELECT count(*) FROM sessions s JOIN (SELECT DISTINCT session_id FROM observations) o ON s.id=o.session_id WHERE s.compressed=0"),
 ("late_observations","SELECT count(*) FROM observations o JOIN sessions s ON s.id=o.session_id WHERE o.created_at>s.ended_at"),
 ("duplicate_note_sessions","SELECT count(*) FROM (SELECT session_id FROM observations WHERE tool='ApprovedMemory' GROUP BY session_id HAVING count(*)>1)"),
 ("project_mismatch_sessions","SELECT count(DISTINCT m.rowid) FROM memories m JOIN observations o ON m.session_id=o.session_id JOIN memory_meta mm ON mm.memory_id=m.rowid WHERE mm.kind='session' AND o.project<>m.project AND /*scope*/"),
 ("extended_outputs","SELECT count(*) FROM observations WHERE output_blob IS NOT NULL"),
 ("missing_source_blob","SELECT count(*) FROM memory_meta mm LEFT JOIN blobs b ON b.hash=mm.session_blob WHERE mm.session_blob IS NOT NULL AND b.hash IS NULL"),
 ("benchmark_edges","SELECT count(*) FROM memory_edges m WHERE NOT (/*scope*/)"),
 ("last_observation","SELECT MAX(created_at) FROM observations"),
 ("last_closed","SELECT MAX(ended_at) FROM sessions"),
 ("last_substantive_session","SELECT MAX(m.created_at) FROM memories m JOIN memory_meta mm ON mm.memory_id=m.rowid WHERE mm.kind='session' AND length(trim(m.summary))>0 AND (m.summary NOT LIKE 'Local session archive%' OR instr(m.summary,char(10)||'- ')>0 OR instr(m.summary,'Observed [')>0) AND /*scope*/"),
 ("last_chunk","SELECT MAX(created_at) FROM memory_chunks m WHERE /*scope*/"),
 ("empty_sessions","SELECT COUNT(*) FROM sessions s LEFT JOIN (SELECT DISTINCT session_id FROM observations) o ON s.id=o.session_id WHERE o.session_id IS NULL"),
 ("idle_open_24h","SELECT COUNT(*) FROM sessions s LEFT JOIN (SELECT session_id,MAX(created_at) last_at FROM observations GROUP BY session_id) o ON s.id=o.session_id WHERE ended_at IS NULL AND COALESCE(last_at,started_at)<unixepoch()-86400"),
 ("unlinked_observations","SELECT COUNT(*) FROM observations o LEFT JOIN sessions s ON s.id=o.session_id WHERE s.id IS NULL"),
 ("failed_extractions","SELECT COUNT(*) FROM extraction_receipts WHERE status='failed'"),
 ("zero_yield","SELECT COUNT(*) FROM extraction_receipts WHERE status='complete' AND fact_count+procedure_count=0"),
 ("benchmark_rows","SELECT COUNT(*) FROM memories m WHERE NOT (/*scope*/)"),
 ("missing_skim","SELECT COUNT(*) FROM memory_meta mm JOIN memories m ON m.rowid=mm.memory_id LEFT JOIN (SELECT DISTINCT memory_id FROM memory_chunks) c ON c.memory_id=m.rowid WHERE mm.kind='session' AND mm.session_blob IS NOT NULL AND c.memory_id IS NULL AND /*scope*/"),
 ("fts_probe_hits","SELECT COUNT(*) FROM (SELECT rowid FROM memories WHERE memories MATCH 'session' LIMIT 1)"),
 ("page_count","PRAGMA page_count"),("free_pages","PRAGMA freelist_count")];
    let on = enabled(db).await?;
    if on {
        checks.push(("stale_links","SELECT count(*) FROM iron_source_link_v2 l WHERE NOT EXISTS(SELECT 1 FROM memories m JOIN memory_meta mm ON mm.memory_id=m.rowid WHERE m.rowid=l.memory_id AND m.project=l.project AND COALESCE(mm.namespace,'local')=l.namespace AND mm.session_blob=l.hash AND /*eligible*/ AND /*scope*/)"));
        checks.push(("source_index_gaps","SELECT COUNT(*) FROM memory_meta mm JOIN memories m ON m.rowid=mm.memory_id LEFT JOIN iron_source_link_v2 l ON l.memory_id=mm.memory_id AND l.hash=mm.session_blob WHERE l.memory_id IS NULL AND /*scope*/ AND /*eligible*/"))
    }
    for (key, sql) in checks {
        let s = sql
            .replace("/*scope*/", &scope("m.project"))
            .replace("/*eligible*/", ELIGIBLE);
        let value: Option<i64> = sqlx::query_scalar(sqlx::AssertSqlSafe(s))
            .fetch_one(&db.pool)
            .await?;
        report.insert(key.into(), value.into());
    }
    report.insert("source_index_enabled".into(), on.into());
    if let Some(row) = sqlx::query(
        "SELECT project,tool FROM observations ORDER BY created_at DESC,id DESC LIMIT 1",
    )
    .fetch_optional(&db.pool)
    .await?
    {
        report.insert(
            "last_workspace".into(),
            row.get::<String, _>("project").into(),
        );
        report.insert("last_tool".into(), row.get::<String, _>("tool").into());
    }
    if json {
        println!("{}", serde_json::Value::Object(report))
    } else {
        for (k, v) in report {
            println!("{k} = {v}")
        }
    }
    Ok(())
}

pub fn promote(rows: &mut Vec<Memory>, evidence: Vec<Memory>, q: &str, limit: usize) {
    let term = q.trim().to_ascii_lowercase();
    let technical = q
        .chars()
        .any(|c| matches!(c, '-' | '/' | '.' | '_') || c.is_ascii_digit())
        || q.chars().filter(char::is_ascii_uppercase).count() >= 2;
    if evidence.is_empty() && !technical {
        return;
    }
    let exact = |m: &Memory| {
        let text = format!("{} {}", m.summary, m.project).to_ascii_lowercase();
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        text.match_indices(&term)
            .any(|(i, _)| !text[..i].ends_with(word) && !text[i + term.len()..].starts_with(word))
    };
    if term.len() < 3 {
        return;
    }
    let mut ranked = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for m in rows
        .iter()
        .filter(|m| exact(m))
        .chain(evidence.iter())
        .chain(rows.iter())
    {
        if seen.insert(m.id) {
            ranked.push(m.clone());
        }
        if ranked.len() == limit {
            break;
        }
    }
    *rows = ranked;
}

// Keep command bodies, arbitrary tool output and environment values out of
// injection. Only structured labels and narrow result patterns are eligible.
pub fn observed(o: &db::Observation) -> Vec<String> {
    let mut items = vec![];
    let input = o.input.as_deref().unwrap_or("");
    let fields = serde_json::from_str::<serde_json::Value>(input).unwrap_or_default();
    let safe = |v: &str| {
        !v.is_empty()
            && v.len() <= 150
            && v.chars()
                .all(|c| c.is_ascii_alphanumeric() || "/_.-+".contains(c))
            && ![
                "secret",
                "token",
                "password",
                ".env",
                "credential",
                "private_key",
                "api_key",
            ]
            .iter()
            .any(|k| v.to_ascii_lowercase().contains(k))
    };
    let output = o.output.as_deref().unwrap_or("");
    let command = fields["command"]
        .as_str()
        .or_else(|| fields["cmd"].as_str())
        .unwrap_or(input);
    let command = command.trim_start();
    if matches!(o.tool.as_str(), "Bash" | "exec_command" | "shell") {
        for cmd in [
            "cargo test",
            "cargo build",
            "cargo clippy",
            "npm test",
            "pytest",
            "git commit",
            "git diff",
            "git status",
            "git log",
            "rg ",
            "grep ",
        ] {
            if command == cmd.trim()
                || command
                    .strip_prefix(cmd.trim())
                    .is_some_and(|rest| rest.starts_with(char::is_whitespace))
            {
                let category = match cmd {
                    "cargo test" | "npm test" | "pytest" => "test requested",
                    "cargo build" => "build requested",
                    "cargo clippy" => "lint requested",
                    "git commit" => "commit requested",
                    "rg " | "grep " => "search requested",
                    _ => "repository inspection",
                };
                items.push(category.to_owned());
                break;
            }
        }
        if let Some(code) = output.lines().find_map(|l| {
            l.strip_prefix("Process exited with code ")
                .and_then(|s| s.parse::<i32>().ok())
        }) {
            items.push(format!("exit={code}"));
        }
        if output.lines().any(|l| l.starts_with("test result: FAILED")) {
            items.push("test run failed".into());
        }
    }
    if matches!(o.tool.as_str(), "Edit" | "Write" | "apply_patch")
        && output.lines().any(|l| {
            l.starts_with("Success. Updated the following files")
                || l.ends_with("has been updated successfully.")
        })
    {
        items.push("tool reported edit".into());
    }
    for k in [
        "repository",
        "workspace",
        "cwd",
        "branch",
        "commit",
        "file_path",
        "path",
        "experiment",
        "date",
    ] {
        if let Some(v) = fields[k].as_str().filter(|v| safe(v)) {
            items.push(format!("{k}={v}"))
        }
    }
    for line in input.lines().take(200) {
        for prefix in ["*** Add File: ", "*** Update File: ", "*** Delete File: "] {
            if let Some(v) = line.strip_prefix(prefix).filter(|v| safe(v)) {
                items.push(format!("patch requested {v}"))
            }
        }
    }
    for line in o.output.as_deref().unwrap_or("").lines().take(1000) {
        let mut words = line.split_whitespace();
        if let Some(v) = words.next() {
            if (7..=40).contains(&v.len())
                && v.bytes().all(|b| b.is_ascii_hexdigit())
                && v.bytes().any(|b| b.is_ascii_alphabetic())
            {
                items.push(format!("revision candidate {v}"))
            }
        }
        for pair in line.split_whitespace().collect::<Vec<_>>().windows(2) {
            if pair[0].len() <= 16
                && pair[0].parse::<f64>().is_ok_and(f64::is_finite)
                && matches!(
                    pair[1].trim_end_matches(['.', ',', ';']),
                    "passed"
                        | "failed"
                        | "ignored"
                        | "tests"
                        | "trials"
                        | "walks"
                        | "ms"
                        | "s"
                        | "Hz"
                        | "fps"
                        | "m/s"
                        | "MB"
                        | "GiB"
                )
            {
                items.push(pair.join(" "))
            }
        }
        if items.len() >= 6 {
            break;
        }
    }
    if matches!(
        o.tool.as_str(),
        "ApprovedMemory" | "remember" | "collaborationsend_message" | "send_message_to_user_async"
    ) {
        for line in fields["message"].as_str().unwrap_or(input).lines() {
            if [
                "Correction:",
                "Measured:",
                "Calculated:",
                "Simulated:",
                "Decision:",
                "Requirement:",
                "Remaining:",
                "Limitation:",
                "Failed:",
                "Experiment:",
                "TODO:",
            ]
            .iter()
            .any(|k| line.starts_with(k))
                && line.len() <= 160
                && line.split_whitespace().skip(1).all(safe)
            {
                items.push(line.to_string())
            }
        }
    }
    items.truncate(6);
    items
}

fn git_field(cwd: &std::path::Path, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git")
        .current_dir(cwd)
        .args(args)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let v = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    (!v.is_empty() && !v.contains(char::is_control)).then_some(v)
}

fn identity(cwd: &std::path::Path) -> serde_json::Value {
    let workspace = git_field(cwd, &["rev-parse", "--show-toplevel"])
        .unwrap_or_else(|| cwd.display().to_string());
    let common = git_field(
        cwd,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    );
    // Store neither the remote URL nor credentials. A shared remote is a hint,
    // never permission to combine scopes or share context across worktrees.
    let remote = git_field(cwd, &["config", "--get", "remote.origin.url"]).and_then(|raw| {
        let location = raw
            .split(['?', '#'])
            .next()?
            .rsplit('@')
            .next()?
            .trim_end_matches('/')
            .trim_end_matches(".git");
        let path = location
            .strip_prefix("https://")
            .or_else(|| location.strip_prefix("ssh://"))
            .unwrap_or(location)
            .replacen(':', "/", 1);
        let parts = path.split('/').collect::<Vec<_>>();
        if parts.len() != 3
            || !parts[0].eq_ignore_ascii_case("github.com")
            || !parts[1..].iter().all(|s| {
                !s.is_empty()
                    && s.chars()
                        .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
            })
        {
            return None;
        }
        Some(format!("{}/{}", parts[1], parts[2]))
    });
    serde_json::json!({"workspace":workspace,"repository":remote,"git_common_dir":common,"cwd":cwd,
 "branch":git_field(cwd,&["branch","--show-current"]),"commit":git_field(cwd,&["rev-parse","--verify","HEAD"])})
}

// Explicit local capture only. A caller-chosen event id identifies a retry,
// not the identity of a user or a remote client.
pub async fn capture(db: &Database, cwd: &std::path::Path, event: &str, note: &str) -> Result<i64> {
    anyhow::ensure!(
        db.backend == db::Backend::Sqlite
            && !event.trim().is_empty()
            && !note.trim().is_empty()
            && note.len() <= 65536,
        "Expected a local database, event ID and 1..65536 bytes of approved text"
    );
    let mut fields = identity(cwd);
    let project = fields["workspace"].as_str().unwrap().to_owned();
    anyhow::ensure!(ordinary(&project), "Benchmark workspace");
    fields["message"] = note.into();
    let input = fields.to_string();
    let id = format!(
        "note-{}",
        crate::governance::sha256_hex(format!("{project}\0{event}").as_bytes())
    );
    let mut tx = db::begin_write(db).await?;
    let inserted=sqlx::query("INSERT INTO sessions(id,project,started_at,ended_at,compressed) VALUES ($1,$2,unixepoch(),unixepoch(),0) ON CONFLICT(id) DO NOTHING").bind(&id).bind(&project).execute(&mut *tx).await?.rows_affected();
    // Reserve the writer across the event, evidence, ledger and skim. An
    // interrupted attempt publishes either all of these or none. Older
    // observation-only events can be recovered with the same id and text.
    let (oid, input, created_at) = if inserted == 0 {
        let row=sqlx::query("SELECT id,input,created_at FROM observations WHERE session_id=$1 AND project=$2 AND tool='ApprovedMemory'").bind(&id).bind(&project).fetch_one(&mut *tx).await?;
        let input: String = row.get("input");
        let v: serde_json::Value = serde_json::from_str(&input)?;
        anyhow::ensure!(
            v["message"] == note,
            "Event ID already used with different text"
        );
        if let Some(mid)=sqlx::query_scalar::<_,i64>("SELECT rowid FROM memories WHERE session_id=$1 AND project=$2 AND tags='approved-note'").bind(&id).bind(&project).fetch_optional(&mut *tx).await? {
            let ok:Option<i64>=sqlx::query_scalar("SELECT 1 FROM memory_meta WHERE memory_id=$1 AND session_blob IS NOT NULL AND tombstoned_at IS NULL AND namespace='local' AND (expires_at IS NULL OR expires_at>unixepoch()) AND (consent_state IS NULL OR consent_state='granted') AND classification IN ('public','internal') AND NOT EXISTS (SELECT 1 FROM memory_influence_policy WHERE memory_id=$1)").bind(mid).fetch_optional(&mut *tx).await?;
            anyhow::ensure!(ok.is_some(),"Existing capture needs review");
            tx.commit().await?;
            if enabled(db).await? {
                let hash=db::get_memory_session_blob(db,mid).await?.ok_or_else(||anyhow::anyhow!("missing original"))?;
                let bytes=crate::ccr::load_blob(db,&hash).await?;
                index(db,mid,&hash,std::str::from_utf8(&bytes)?).await?;
            }
            return Ok(mid);
        }
        let ready:Option<i64>=sqlx::query_scalar("SELECT 1 FROM sessions WHERE id=$1 AND compressed=0 AND ended_at IS NOT NULL AND (SELECT count(*) FROM observations WHERE session_id=$1)=1 AND NOT EXISTS(SELECT 1 FROM memories WHERE session_id=$1)").bind(&id).fetch_optional(&mut *tx).await?;
        anyhow::ensure!(ready.is_some(), "Ambiguous prior capture");
        (
            row.get::<i64, _>("id"),
            input,
            row.get::<i64, _>("created_at"),
        )
    } else {
        let row=sqlx::query("INSERT INTO observations(session_id,project,tool,input,created_at) VALUES($1,$2,'ApprovedMemory',$3,unixepoch()) RETURNING id,created_at").bind(&id).bind(&project).bind(&input).fetch_one(&mut *tx).await?;
        (row.get("id"), input, row.get("created_at"))
    };
    let summary = format!(
        "Observed [#{oid}] {}",
        crate::strutil::truncate_bytes(note, 1800)
    );
    let (mid, record) =
        db::insert_in_transaction(db, &mut tx, &project, &id, &summary, Some("approved-note"))
            .await?;
    let body = crate::compress::build_transcript(&[db::Observation {
        id: oid,
        project: project.clone(),
        session_id: id.clone(),
        tool: "ApprovedMemory".into(),
        input: Some(input),
        output: None,
        created_at,
    }]);
    let hash = crate::governance::sha256_hex(body.as_bytes());
    let kind = crate::ccr::detect::detect(body.as_bytes(), None);
    let codec = crate::ccr::codec_for(kind);
    let bytes = codec.compress(body.as_bytes())?;
    sqlx::query("INSERT INTO blobs(hash,content_type,codec,orig_len,comp_len,data,refcount,created_at) VALUES($1,$2,$3,$4,$5,$6,1,unixepoch()) ON CONFLICT(hash) DO UPDATE SET refcount=refcount+1")
    .bind(&hash).bind(kind.as_str()).bind(codec.id()).bind(body.len() as i64).bind(bytes.len() as i64).bind(bytes).execute(&mut *tx).await?;
    sqlx::query("UPDATE memory_meta SET session_blob=$1,record_hash=$2,writer_identity='ironmem',source_type='derived',trust_tier='medium',scope='project',kind='session' WHERE memory_id=$3").bind(&hash).bind(&record).bind(mid).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO memory_chunks(chunk_id,project,memory_id,session_id,ordinal,density,kind,title,summary,token_estimate,created_at) VALUES($1,$2,$3,$4,0,'high','session','Approved note',$5,$6,unixepoch())").bind(format!("mem:{mid}:overview")).bind(&project).bind(mid).bind(&id).bind(&summary).bind((summary.len()/4+1) as i64).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO extraction_receipts(source_memory_id,transcript_hash,extractor_version,status,observation_count,zero_yield_reason,started_at,completed_at) VALUES($1,$2,'approved-note-v1','complete',1,'explicit_note',unixepoch(),unixepoch())").bind(mid).bind(&hash).execute(&mut *tx).await?;
    db::append_memory_ledger_on_connection(&mut tx,"local",Some(mid),"remember",Some("ironmem:capture-note"),&serde_json::json!({"record_hash":record,"session_blob":hash,"kind":"session","scope":"project"}).to_string(),None).await?;
    sqlx::query("UPDATE sessions SET compressed=1 WHERE id=$1")
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    crate::hooks::invalidate_generated_files(db).await?;
    index(db, mid, &hash, &body).await?;

    Ok(mid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vectorstore::{BruteForceStore, VectorStore};
    #[tokio::test]
    async fn benchmark_manifest_scopes_recall_without_erasing_evidence() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let db = Database::new(temp.path().join("fixture.db").to_str().unwrap()).await?;
        db.migrate().await?;
        let bench = &imports()[0];
        assert_eq!(imports().len(), 20);
        assert!(ordinary("/dev/locomo-benchmark"));
        for project in ["/dev/locomo-benchmark", bench] {
            let sid = db::create_session(&db, project).await?;
            let id =
                db::insert_memory(&db, project, &sid, "FS-23X benchmark engineering", None).await?;
            db::set_memory_scope_kind(&db, id, "user", "fact").await?;
            db::insert_memory_edge(
                &db,
                &db::NewMemoryEdge {
                    project: project.into(),
                    memory_id: id,
                    source: "ALPHA".into(),
                    relation: "uses".into(),
                    target: "BETA".into(),
                    valid_from: None,
                    valid_until: None,
                    confidence: 1.0,
                },
            )
            .await?;
            BruteForceStore
                .upsert(&db, id, "synthetic", 2, &[1., 0.])
                .await?;
            assert!(db::get_memory_by_id(&db, id).await?.is_some());
        }
        assert_eq!(db::search_all_memories(&db, "FS-23X", 10).await?.len(), 1);
        assert!(db::search_memories(&db, bench, "FS-23X", 10)
            .await?
            .is_empty());
        assert!(db::get_recent_memories(&db, bench, 10).await?.is_empty());
        assert_eq!(
            db::get_recent_memories_scoped(&db, "user", None, 10)
                .await?
                .len(),
            1
        );
        assert_eq!(
            db::get_memories_by_kind(&db, None, "fact", 10).await?.len(),
            1
        );
        assert_eq!(
            db::memory_edges_for_entity(&db, None, "ALPHA", false, 10)
                .await?
                .len(),
            1
        );
        assert_eq!(db::all_memory_edges(&db, None).await?.len(), 2);
        assert_eq!(
            BruteForceStore
                .knn(&db, None, &[1., 0.], "synthetic", 10)
                .await?
                .len(),
            1
        );
        Ok(())
    }

    #[tokio::test]
    async fn source_index_is_optional_scoped_reversible_and_retry_safe() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let db = Database::new(tmp.path().join("fixture.db").to_str().unwrap()).await?;
        db.migrate().await?;
        let note = format!("{} FS-23X src/example.rs 1.2.3", "word ".repeat(500));
        let (a, b) = tokio::join!(
            capture(&db, tmp.path(), "same", &note),
            capture(&db, tmp.path(), "same", &note)
        );
        let mid = a?;
        assert_eq!(mid, b?);
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sessions WHERE ended_at IS NOT NULL AND compressed=1",
        )
        .fetch_one(&db.pool)
        .await?;
        assert_eq!(count, 1);
        let hash = db::get_memory_session_blob(&db, mid).await?.unwrap();
        sqlx::query("UPDATE memories SET summary='' WHERE rowid=$1")
            .bind(mid)
            .execute(&db.pool)
            .await?;
        backfill(&db, false).await?;
        assert!(!enabled(&db).await?);
        backfill(&db, true).await?;
        backfill(&db, true).await?;
        assert_eq!(sources(&db, "local", None, "FS-23X", 5).await?[0].id, mid);
        assert!(sources(&db, "local", None, "FS-23", 5).await?.is_empty());
        assert_eq!(
            db::search_all_memories(&db, "What about the FS-23 family?", 5).await?[0].id,
            mid
        );
        assert_eq!(
            sources(&db, "local", None, r#""word FS-23X""#, 5).await?[0].id,
            mid
        );
        let project = tmp.path().to_str().unwrap();
        let decoy = db::create_session(&db, project).await?;
        db::insert_memory(&db, project, &decoy, "FS module, unrelated test log", None).await?;
        for (query, count) in [
            (r#""FS unrelated""#, 0),
            (r#""unrelated test""#, 1),
            (r#""word FS-23X""#, 1),
        ] {
            let hits = crate::retrieval::hybrid_search(&db, None, &BruteForceStore, None, query, 5)
                .await?;
            assert_eq!(hits.len(), count);
        }
        let hits =
            crate::retrieval::hybrid_search(&db, None, &BruteForceStore, None, "FS-23D", 5).await?;
        assert!(hits.is_empty());
        let hits =
            crate::retrieval::hybrid_search(&db, None, &BruteForceStore, None, "FS-23X", 5).await?;
        assert_eq!(hits[0].id, mid);
        assert!(sources(&db, "local", Some("/else"), "FS-23X", 5)
            .await?
            .is_empty());
        assert!(sources(&db, "else", None, "FS-23X", 5).await?.is_empty());
        assert_eq!(
            db::search_all_memories(&db, "src/example.rs", 5).await?[0].id,
            mid
        );
        sqlx::query("INSERT INTO memory_influence_policy(memory_id,state,updated_at) VALUES($1,'blocked',unixepoch())").bind(mid).execute(&db.pool).await?;
        assert!(sources(&db, "local", None, "FS-23X", 5).await?.is_empty());
        sqlx::query("DELETE FROM memory_influence_policy WHERE memory_id=$1")
            .bind(mid)
            .execute(&db.pool)
            .await?;
        sqlx::query("UPDATE memory_meta SET consent_state='revoked' WHERE memory_id=$1")
            .bind(mid)
            .execute(&db.pool)
            .await?;
        assert!(sources(&db, "local", None, "FS-23X", 5).await?.is_empty());
        sqlx::query("UPDATE memory_meta SET consent_state=NULL,classification='restricted' WHERE memory_id=$1").bind(mid).execute(&db.pool).await?;
        assert!(sources(&db, "local", None, "FS-23X", 5).await?.is_empty());
        sqlx::query("DROP TABLE iron_source_v2")
            .execute(&db.pool)
            .await?;
        sqlx::query("DROP TABLE iron_source_link_v2")
            .execute(&db.pool)
            .await?;
        assert!(!enabled(&db).await?);
        assert_eq!(db::get_memory_session_blob(&db, mid).await?.unwrap(), hash);
        Ok(())
    }

    #[tokio::test]
    async fn atomic_capture_retries_and_retirement() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let db = Database::new(tmp.path().join("archive.db").to_str().unwrap()).await?;
        db.migrate().await?;
        backfill(&db, true).await?;
        for table in [
            "observations",
            "memory_meta",
            "blobs",
            "memory_chunks",
            "memory_ledger",
            "extraction_receipts",
        ] {
            // Keep schema changes on one connection. Other pool members can
            // still cache the old trigger name while preparing the next DDL.
            let mut ddl = db.pool.acquire().await?;
            let fault = format!("interrupted_{table}");
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "CREATE TRIGGER fail_{table} BEFORE INSERT ON {table} BEGIN SELECT RAISE(ABORT,'{fault}'); END"
            )))
            .execute(&mut *ddl)
            .await?;
            let error = capture(&db, tmp.path(), "event", "Validated GX-82D")
                .await
                .expect_err("capture should reach the injected failure");
            assert!(format!("{error:#}").contains(&fault), "{error:#}");
            sqlx::query(sqlx::AssertSqlSafe(format!("DROP TRIGGER fail_{table}")))
                .execute(&mut *ddl)
                .await?;
            drop(ddl);
            let count: i64 = sqlx::query_scalar("SELECT count(*) FROM sessions")
                .fetch_one(&db.pool)
                .await?;
            assert_eq!(count, 0);
        }
        let id = capture(&db, tmp.path(), "event", "Validated GX-82D").await?;
        assert_eq!(
            sources(&db, "local", None, "What about gx-82d?", 5).await?[0].id,
            id
        );
        assert!(sources(&db, "local", None, "What about GX-82X?", 5)
            .await?
            .is_empty());
        for change in [
            "namespace='other'",
            "consent_state='revoked'",
            "expires_at=1",
            "tombstoned_at=1",
            "classification='restricted'",
        ] {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "UPDATE memory_meta SET {change}"
            )))
            .execute(&db.pool)
            .await?;
            let mut prior = vec![Memory {
                id,
                project: tmp.path().display().to_string(),
                session_id: String::new(),
                summary: String::new(),
                tags: None,
                created_at: 0,
            }];
            recheck(&db, "local", &mut prior, false).await?;
            assert!(prior.is_empty());
            let count: i64 = sqlx::query_scalar("SELECT count(*) FROM iron_source_v2")
                .fetch_one(&db.pool)
                .await?;
            assert_eq!(count, 0);
            sqlx::query("UPDATE memory_meta SET namespace='local',consent_state=NULL,expires_at=NULL,tombstoned_at=NULL,classification='internal'").execute(&db.pool).await?;
            backfill(&db, true).await?;
        }
        retire(&db).await?;
        assert!(!enabled(&db).await?);
        Ok(())
    }

    #[test]
    fn engineering_signals_are_bounded() {
        let o = db::Observation {
            id: 32,
            session_id: "s".into(),
            project: "p".into(),
            tool: "Edit".into(),
            input: Some(r#"{"file_path":"src/main.rs","branch":"topic","path":".env"}"#.into()),
            output: Some("136 walks 2100 trials 2 failed password=private".into()),
            created_at: 0,
        };
        assert_eq!(
            observed(&o),
            vec![
                "branch=topic",
                "file_path=src/main.rs",
                "136 walks",
                "2100 trials",
                "2 failed"
            ]
        );
    }
}
