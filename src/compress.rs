//! Shared session-compression pipeline. One implementation drives every
//! surface (MCP, REST, CLI) so importance scoring and inline embedding can
//! never drift between them. The LLM call and the persistence path are split
//! so the persistence half is unit-testable without network access.

use anyhow::Result;
use std::collections::HashSet;

use crate::config::{CompressionMode, Config};
use crate::db::{self, Database};
use crate::embedder::Embedder;
use crate::governance::MemoryGovernance;
use crate::provider::{self, CompressionResult, MemoryRelation};
use crate::vectorstore::VectorStore;

/// Compress a session into a memory: summarize via the LLM, persist it, record
/// importance, and (best-effort) embed it for semantic recall.
pub async fn run(
    db: &Database,
    embedder: Option<&dyn Embedder>,
    store: &dyn VectorStore,
    cfg: &Config,
    session_id: &str,
) -> Result<i64> {
    let session = db::get_session(db, session_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Session not found: {}", session_id))?;

    let observations = db::get_observations_for_session(db, session_id).await?;
    let local_result = local_compression_result(&observations);
    let result = match cfg.compression.mode {
        CompressionMode::Local => local_result,
        CompressionMode::CloudWithLocalFallback => {
            match provider::compress(&observations, cfg).await {
                Ok(cloud_result) => enrich_local_result(local_result, cloud_result),
                Err(error) => {
                    tracing::warn!(
                        "cloud compression unavailable for session {session_id}; \
                     graduating with deterministic local compression: {error}"
                    );
                    local_result
                }
            }
        }
    };
    let chunk_result = result.clone();

    let memory_id = persist(db, embedder, store, &session.project, session_id, result).await?;

    // CCR: preserve the verbatim pre-LLM transcript behind the lossy summary so
    // it can be retrieved later. Best-effort — never fail a successful
    // compression because the transcript blob could not be stored.
    match store_session_transcript(db, memory_id, &observations).await {
        Ok(hash) => {
            if let Err(e) = persist_memory_skim(
                db,
                memory_id,
                &session.project,
                session_id,
                &chunk_result,
                &observations,
                hash.as_deref(),
            )
            .await
            {
                tracing::warn!("memory skim store failed (memory {memory_id}): {e}");
            }
            if let Some(hash) = hash.as_deref() {
                if let Err(error) = crate::recovery::record_compression(
                    db,
                    memory_id,
                    hash,
                    observations.len(),
                    &chunk_result,
                )
                .await
                {
                    tracing::warn!("extraction receipt failed (memory {memory_id}): {error}");
                }
            }
        }
        Err(e) => {
            tracing::warn!("CCR session transcript store failed (memory {memory_id}): {e}");
        }
    }

    // Feedback loop: mine error→fix corrections into error_solution memories.
    // Best-effort — never fail compression because mining hiccuped.
    if let Err(e) = crate::corrections::mine_and_store(
        db,
        embedder,
        store,
        &session.project,
        session_id,
        &observations,
    )
    .await
    {
        tracing::warn!("correction mining failed (session {session_id}): {e}");
    }

    // Observer pass (Phase 2, opt-in): append-only timestamped observation log
    // beside the narrative. Best-effort — the narrative memory is already safe.
    if cfg.observer.enabled {
        if let Err(e) = crate::observer::run_observer(
            db,
            embedder,
            store,
            cfg,
            &session.project,
            session_id,
            &observations,
            memory_id,
        )
        .await
        {
            tracing::warn!("observer pass failed (session {session_id}): {e}");
        }
    }
    Ok(memory_id)
}

fn enrich_local_result(
    mut local: CompressionResult,
    cloud: CompressionResult,
) -> CompressionResult {
    let mut facts = local
        .facts
        .iter()
        .map(|v| v.to_ascii_lowercase())
        .collect::<HashSet<_>>();
    for fact in cloud.facts {
        if facts.insert(fact.to_ascii_lowercase()) {
            local.facts.push(fact);
        }
    }
    let mut procedures = local
        .procedures
        .iter()
        .map(|v| v.to_ascii_lowercase())
        .collect::<HashSet<_>>();
    for procedure in cloud.procedures {
        if procedures.insert(procedure.to_ascii_lowercase()) {
            local.procedures.push(procedure);
        }
    }
    local.summary = cloud.summary;
    local.tags = cloud.tags;
    local.importance = cloud.importance;
    local.kind = cloud.kind;
    local.event_time = cloud.event_time;
    local.entities = cloud.entities;
    local.relations.extend(cloud.relations);
    local
}

/// A local summary is a digest, not a transcript, so its budget is small.
/// See `local_summary` for why this is two kilobytes rather than forty-eight.
const LOCAL_SUMMARY_MAX_BYTES: usize = 2_000;
/// How many distinct tools the digest names before it stops listing them.
const LOCAL_SUMMARY_MAX_TOOLS: usize = 6;
/// How many extracted facts the digest carries. The rest remain searchable as
/// their own `kind=fact` memories; this list is a pointer, not the record.
const LOCAL_SUMMARY_MAX_FACTS: usize = 8;
const LOCAL_RELATION_MAX_PART_BYTES: usize = 512;

/// Parse only explicit machine-readable relationship markers. Local mode never
/// infers relationships from prose, but trusted adapters can emit:
/// `RELATION: source | relation | target`
fn local_explicit_relations(observations: &[db::Observation]) -> Vec<MemoryRelation> {
    let mut seen = HashSet::new();
    let mut relations = Vec::new();
    for text in observations.iter().flat_map(|observation| {
        [observation.input.as_deref(), observation.output.as_deref()]
            .into_iter()
            .flatten()
    }) {
        for line in text.lines() {
            let Some(marker) = line.trim().strip_prefix("RELATION:") else {
                continue;
            };
            let parts = marker.split('|').map(str::trim).collect::<Vec<_>>();
            if parts.len() != 3
                || parts
                    .iter()
                    .any(|part| part.is_empty() || part.len() > LOCAL_RELATION_MAX_PART_BYTES)
                || parts[1].len() > 64
                || !parts[1].chars().all(|character| {
                    character.is_ascii_alphanumeric() || matches!(character, '_' | '-')
                })
            {
                continue;
            }
            let key = (
                parts[0].to_string(),
                parts[1].to_string(),
                parts[2].to_string(),
            );
            if seen.insert(key.clone()) {
                relations.push(MemoryRelation {
                    source: key.0,
                    relation: key.1,
                    target: key.2,
                    valid_from: None,
                    valid_until: None,
                    confidence: 1.0,
                });
            }
        }
    }
    relations
}

/// Deterministic, credential-free session graduation. The narrative stays
/// searchable locally, while the complete byte-exact transcript is attached
/// through CCR and observation chunks immediately after persistence.
fn local_compression_result(observations: &[db::Observation]) -> CompressionResult {
    let extraction = crate::local_extractor::extract(observations);
    CompressionResult {
        summary: local_summary(observations, &extraction),
        tags: "local-compression session-archive".to_string(),
        importance: 5,
        kind: "session".to_string(),
        facts: extraction.facts,
        procedures: extraction.procedures,
        relations: local_explicit_relations(observations),
        ..CompressionResult::default()
    }
}

/// A short, deterministic digest of a session, used when no provider summary
/// is available.
///
/// This is deliberately not the transcript. The verbatim transcript is already
/// preserved twice over the moment the memory persists: once as a CCR blob
/// (`store_session_transcript`) and once as byte-ranged skim chunks, both
/// retrievable on demand. A third copy here would be redundant, and it would
/// be the expensive copy: `summary` is the field `ironmem inject` writes into
/// IRONMEM.md, which assistants import at the start of every session in the
/// project. Pasting a session's raw tool output there charges every future
/// session for bytes nobody asked to read, to say what `retrieve_original`
/// says on request.
///
/// What survives here is what a reader needs in order to decide whether to ask
/// for the rest: how much happened, which tools did it, and the facts the
/// deterministic extractor was confident enough to name.
fn local_summary(
    observations: &[db::Observation],
    extraction: &crate::local_extractor::LocalExtraction,
) -> String {
    let mut lines = vec![format!(
        "Local session archive ({} observation{}, no provider summary).",
        observations.len(),
        if observations.len() == 1 { "" } else { "s" }
    )];

    let mut counts: Vec<(String, usize)> = Vec::new();
    for observation in observations {
        match counts
            .iter_mut()
            .find(|(tool, _)| tool == &observation.tool)
        {
            Some((_, count)) => *count += 1,
            None => counts.push((observation.tool.clone(), 1)),
        }
    }
    // Busiest tool first; ties by name so two runs over the same session
    // produce byte-identical summaries.
    counts.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    if !counts.is_empty() {
        let listed = counts
            .iter()
            .take(LOCAL_SUMMARY_MAX_TOOLS)
            .map(|(tool, count)| format!("{tool} x{count}"))
            .collect::<Vec<_>>()
            .join(", ");
        let remainder = counts.len().saturating_sub(LOCAL_SUMMARY_MAX_TOOLS);
        lines.push(if remainder == 0 {
            format!("Tools: {listed}.")
        } else {
            format!("Tools: {listed}, and {remainder} more.")
        });
    }

    let mut seen = HashSet::new();
    for o in observations.iter().rev() {
        let items = crate::reliability::observed(o)
            .into_iter()
            .filter(|v| seen.insert(v.clone()))
            .collect::<Vec<_>>();
        if !items.is_empty() {
            lines.push(format!("Observed [#{}] {}", o.id, items.join(", ")));
        }
        if seen.len() >= 10 {
            break;
        }
    }
    if let Some(o) = observations.last() {
        lines.push(format!(
            "Latest observation #{} at {} UTC",
            o.id,
            chrono::DateTime::from_timestamp(o.created_at, 0)
                .map(|d| d.format("%Y-%m-%d %H:%M").to_string())
                .unwrap_or_else(|| o.created_at.to_string())
        ));
    }
    if !extraction.facts.is_empty() {
        lines.push(String::new());
        for fact in extraction.facts.iter().take(LOCAL_SUMMARY_MAX_FACTS) {
            let source = observations.iter().find(|o| {
                o.input
                    .iter()
                    .chain(o.output.iter())
                    .any(|v| v.contains(fact))
            });
            if let Some(o) = source {
                lines.push(format!("- [#{}] {fact}", o.id))
            } else {
                lines.push(format!("- {fact}"))
            }
        }
        let remainder = extraction
            .facts
            .len()
            .saturating_sub(LOCAL_SUMMARY_MAX_FACTS);
        if remainder > 0 {
            lines.push(format!(
                "- ...and {remainder} further extracted fact{}, searchable on their own.",
                if remainder == 1 { "" } else { "s" }
            ));
        }
    }

    const POINTER: &str =
        "\n\nVerbatim transcript retained; retrieve it with `retrieve_original` on this memory.";
    format!(
        "{}{}",
        crate::strutil::truncate_bytes(&lines.join("\n"), LOCAL_SUMMARY_MAX_BYTES - POINTER.len()),
        POINTER
    )
}

#[derive(Debug, Clone)]
struct TranscriptSection {
    observation_id: i64,
    tool: String,
    start: usize,
    end: usize,
    text: String,
}

/// Render observations into a plain-text transcript (the pre-LLM session view)
/// and retain byte ranges for chunk-level exact expansion.
fn build_transcript_with_sections(
    observations: &[db::Observation],
) -> (String, Vec<TranscriptSection>) {
    let mut s = String::new();
    let mut sections = Vec::new();
    for o in observations {
        let start = s.len();
        s.push_str("## ");
        s.push_str(&o.tool);
        s.push('\n');
        if let Some(input) = &o.input {
            s.push_str("input: ");
            s.push_str(input);
            s.push('\n');
        }
        if let Some(output) = &o.output {
            s.push_str("output: ");
            s.push_str(output);
            s.push('\n');
        }
        s.push('\n');
        let end = s.len();
        sections.push(TranscriptSection {
            observation_id: o.id,
            tool: o.tool.clone(),
            start,
            end,
            text: s[start..end].to_string(),
        });
    }
    (s, sections)
}

/// Render observations into a plain-text transcript (the pre-LLM session view).
/// Also used by the Observer pass (observer.rs) so both passes see the exact
/// same session text.
pub fn build_transcript(observations: &[db::Observation]) -> String {
    build_transcript_with_sections(observations).0
}

/// Store the verbatim session transcript as a CCR blob and link it to `memory_id`
/// via `memory_meta.session_blob`. Returns the blob hash, or `None` when there
/// were no observations to record.
pub async fn store_session_transcript(
    db: &Database,
    memory_id: i64,
    observations: &[db::Observation],
) -> Result<Option<String>> {
    let transcript = build_transcript(observations);
    if transcript.is_empty() {
        return Ok(None);
    }
    let hash = crate::ccr::store_blob(db, transcript.as_bytes(), None)
        .await?
        .hash;
    db::set_memory_session_blob(db, memory_id, &hash).await?;
    if let Err(e) = crate::reliability::index(db, memory_id, &hash, &transcript).await {
        tracing::warn!("Source index failed for memory {memory_id}: {e}");
    }
    Ok(Some(hash))
}

fn word_count(s: &str) -> usize {
    s.split_whitespace().count()
}

fn token_estimate(s: &str) -> i64 {
    ((word_count(s) * 4).saturating_add(2) / 3).max(1) as i64
}

fn clip_words(s: &str, max_words: usize) -> String {
    let words: Vec<&str> = s.split_whitespace().collect();
    if words.len() <= max_words {
        return s.trim().to_string();
    }
    format!("{}...", words[..max_words].join(" "))
}

fn memory_density(result: &CompressionResult) -> &'static str {
    if result.kind == "fact"
        || result.kind == "procedural"
        || result.kind == "error_solution"
        || result.event_time.is_some()
        || !result.facts.is_empty()
        || !result.procedures.is_empty()
        || result.importance >= 8
    {
        "high"
    } else if matches!(
        result.kind.as_str(),
        "architecture" | "learned_pattern" | "project_config" | "preference" | "profile"
    ) || result.importance >= 6
    {
        "medium"
    } else {
        "low"
    }
}

fn section_density(section: &TranscriptSection, parent_density: &str) -> &'static str {
    let text = section.text.to_ascii_lowercase();
    if text.contains("error")
        || text.contains("failed")
        || text.contains("panic")
        || text.contains("fix")
        || text.contains("test result")
        || text.contains("commit")
        || text.contains("push")
    {
        "high"
    } else if parent_density == "high" || word_count(&section.text) > 160 {
        "medium"
    } else {
        "low"
    }
}

fn chunk_summary(text: &str, density: &str) -> String {
    match density {
        "high" => clip_words(text, 90),
        "medium" => clip_words(text, 48),
        _ => clip_words(text, 24),
    }
}

fn chunk_title(prefix: &str, text: &str) -> String {
    let first_line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or(prefix)
        .trim()
        .trim_start_matches("## ")
        .trim();
    let clipped = clip_words(first_line, 10);
    if clipped.is_empty() {
        prefix.to_string()
    } else {
        clipped
    }
}

fn source_terms(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| s.chars().count() >= 4)
        .filter(|s| {
            !matches!(
                s.as_str(),
                "that"
                    | "this"
                    | "with"
                    | "from"
                    | "have"
                    | "into"
                    | "will"
                    | "should"
                    | "memory"
                    | "session"
            )
        })
        .collect()
}

/// Best-effort evidence locator for LLM-derived fact/procedure chunks. Exact
/// substring matches get tight byte spans. When compression rewrites the fact,
/// fall back to the observation section with the highest content-word overlap.
fn best_source_span(
    text: &str,
    transcript: &str,
    sections: &[TranscriptSection],
) -> Option<(i64, i64)> {
    let needle = text.trim();
    if needle.chars().count() >= 8 {
        let transcript_lower = transcript.to_ascii_lowercase();
        let needle_lower = needle.to_ascii_lowercase();
        if let Some(start) = transcript_lower.find(&needle_lower) {
            return Some((start as i64, (start + needle.len()) as i64));
        }
    }

    let terms = source_terms(needle);
    if terms.is_empty() {
        return None;
    }
    let mut best: Option<(usize, usize, usize)> = None;
    for section in sections {
        let section_terms = source_terms(&section.text);
        let overlap = terms
            .iter()
            .filter(|term| section_terms.contains(*term))
            .count();
        if overlap >= 2 && best.is_none_or(|(score, _, _)| overlap > score) {
            best = Some((overlap, section.start, section.end));
        }
    }
    best.map(|(_, start, end)| (start as i64, end as i64))
}

async fn persist_memory_skim(
    db: &Database,
    memory_id: i64,
    project: &str,
    session_id: &str,
    result: &CompressionResult,
    observations: &[db::Observation],
    source_hash: Option<&str>,
) -> Result<()> {
    let parent_density = memory_density(result);
    let mut chunks = Vec::new();
    let mut ordinal = 0_i64;
    let (transcript, sections) = if source_hash.is_some() && !observations.is_empty() {
        let (transcript, sections) = build_transcript_with_sections(observations);
        (Some(transcript), sections)
    } else {
        (None, Vec::new())
    };

    chunks.push(db::NewMemoryChunk {
        chunk_id: format!("mem:{memory_id}:overview"),
        project: project.to_string(),
        memory_id,
        session_id: session_id.to_string(),
        ordinal,
        density: parent_density.to_string(),
        kind: result.kind.clone(),
        title: "Memory overview".to_string(),
        summary: chunk_summary(&result.summary, parent_density),
        source_hash: None,
        source_start: None,
        source_end: None,
        token_estimate: token_estimate(&result.summary),
    });
    ordinal += 1;

    for (idx, fact) in result.facts.iter().enumerate() {
        let source_span = transcript
            .as_deref()
            .and_then(|t| best_source_span(fact, t, &sections));
        chunks.push(db::NewMemoryChunk {
            chunk_id: format!("mem:{memory_id}:fact:{}", idx + 1),
            project: project.to_string(),
            memory_id,
            session_id: session_id.to_string(),
            ordinal,
            density: "high".to_string(),
            kind: "fact".to_string(),
            title: chunk_title("Fact", fact),
            summary: fact.trim().to_string(),
            source_hash: source_span.and(source_hash.map(str::to_string)),
            source_start: source_span.map(|(start, _)| start),
            source_end: source_span.map(|(_, end)| end),
            token_estimate: token_estimate(fact),
        });
        ordinal += 1;
    }

    for (idx, procedure) in result.procedures.iter().enumerate() {
        let source_span = transcript
            .as_deref()
            .and_then(|t| best_source_span(procedure, t, &sections));
        chunks.push(db::NewMemoryChunk {
            chunk_id: format!("mem:{memory_id}:procedure:{}", idx + 1),
            project: project.to_string(),
            memory_id,
            session_id: session_id.to_string(),
            ordinal,
            density: "high".to_string(),
            kind: "procedural".to_string(),
            title: chunk_title("Procedure", procedure),
            summary: procedure.trim().to_string(),
            source_hash: source_span.and(source_hash.map(str::to_string)),
            source_start: source_span.map(|(start, _)| start),
            source_end: source_span.map(|(_, end)| end),
            token_estimate: token_estimate(procedure),
        });
        ordinal += 1;
    }

    if source_hash.is_some() && !sections.is_empty() {
        for section in sections {
            let density = section_density(&section, parent_density);
            let title = format!(
                "{} observation {}",
                chunk_title(&section.tool, &section.text),
                section.observation_id
            );
            chunks.push(db::NewMemoryChunk {
                chunk_id: format!("mem:{memory_id}:obs:{}", section.observation_id),
                project: project.to_string(),
                memory_id,
                session_id: session_id.to_string(),
                ordinal,
                density: density.to_string(),
                kind: result.kind.clone(),
                title,
                summary: chunk_summary(&section.text, density),
                source_hash: source_hash.map(str::to_string),
                source_start: Some(section.start as i64),
                source_end: Some(section.end as i64),
                token_estimate: token_estimate(&section.text),
            });
            ordinal += 1;
        }
    }

    db::replace_memory_chunks(db, memory_id, &chunks).await
}

/// Persist an already-computed compression result. Inserts the memory, marks
/// the session compressed, records importance, then best-effort embeds the
/// memory (embedding failures are logged, never fatal — local-first posture).
pub async fn persist(
    db: &Database,
    embedder: Option<&dyn Embedder>,
    store: &dyn VectorStore,
    project: &str,
    session_id: &str,
    result: CompressionResult,
) -> Result<i64> {
    let memory_id =
        db::insert_memory(db, project, session_id, &result.summary, Some(&result.tags)).await?;
    db::mark_compressed(db, session_id).await?;
    db::upsert_memory_meta(db, memory_id, result.importance as f64 / 10.0).await?;
    // Compressed sessions are project-scoped; record the LLM-classified kind
    // (importance is preserved — set_memory_scope_kind only touches scope+kind).
    db::set_memory_scope_kind(db, memory_id, "project", &result.kind).await?;
    if let Err(e) = db::apply_memory_governance(
        db,
        memory_id,
        "project",
        &result.kind,
        &MemoryGovernance::compressed_session(),
        Some("ironmem:compress"),
        "remember",
    )
    .await
    {
        tracing::warn!("memory governance store failed (memory {memory_id}): {e}");
    }
    // Temporal tag: stamp the session's stated event date on the narrative so
    // the time-aware retrieval boost can surface it for date-anchored questions.
    if let Some(when) = &result.event_time {
        if let Err(e) = db::set_memory_event_time(db, memory_id, when).await {
            tracing::warn!("event_time store failed (memory {memory_id}): {e}");
        }
    }
    if let Err(e) =
        persist_memory_skim(db, memory_id, project, session_id, &result, &[], None).await
    {
        tracing::warn!("memory skim store failed (memory {memory_id}): {e}");
    }

    if let Some(emb) = embedder {
        let text = format!("{} {}", result.summary, result.tags);
        match emb.embed(&[text]).await {
            Ok(mut vecs) => {
                if let Some(vec) = vecs.drain(..).next() {
                    if let Err(e) = store.upsert(db, memory_id, emb.id(), emb.dim(), &vec).await {
                        tracing::warn!("inline embed upsert failed (memory {memory_id}): {e}");
                    }
                }
            }
            Err(e) => tracing::warn!("inline embed failed (memory {memory_id}): {e}"),
        }
    }

    // Entity inverted index: link every proper noun named in the session to the
    // narrative so name-anchored questions resolve by direct lookup even when the
    // memory ranks low on keyword/vector. Best-effort.
    for entity in &result.entities {
        if let Err(e) = db::insert_memory_entity(db, memory_id, entity).await {
            tracing::warn!("entity index failed (memory {memory_id}): {e}");
        }
    }

    // Temporal graph lite: persist structured subject→relation→object edges
    // with the narrative memory as provenance. This is additive to FTS/vector
    // recall and gives Operator OS a queryable relationship layer.
    for relation in &result.relations {
        let edge = db::NewMemoryEdge {
            project: project.to_string(),
            memory_id,
            source: relation.source.clone(),
            relation: relation.relation.clone(),
            target: relation.target.clone(),
            valid_from: relation
                .valid_from
                .clone()
                .or_else(|| result.event_time.clone()),
            valid_until: relation.valid_until.clone(),
            confidence: relation.confidence,
        };
        match db::insert_memory_edge(db, &edge).await {
            Ok(_) => {
                let _ = db::insert_memory_entity(db, memory_id, &relation.source).await;
                let _ = db::insert_memory_entity(db, memory_id, &relation.target).await;
            }
            Err(e) => tracing::warn!("memory edge store failed (memory {memory_id}): {e}"),
        }
    }

    // Procedural memory: durable "how work should be done" rules are stored as
    // first-class typed memories so agents can retrieve operating instructions
    // without mixing them into ordinary narrative/fact recall.
    for (idx, procedure) in result.procedures.iter().enumerate() {
        persist_procedure(
            db,
            embedder,
            store,
            project,
            session_id,
            memory_id,
            result.importance,
            procedure,
            &result.entities,
            idx + 1,
        )
        .await;
    }

    // Dual-output compression: persist each extracted atomic fact as its own
    // searchable kind=fact memory in the same project/session. This bakes the
    // benchmark's separate "explicit fact" extraction into the write path so
    // specifics (dates, names, quantities) survive compression and resolve on
    // direct lookup. Best-effort per fact — a single failure is logged, never
    // fatal (local-first posture, matching the inline-embed handling above).
    for (idx, fact) in result.facts.iter().enumerate() {
        persist_fact(
            db,
            embedder,
            store,
            project,
            session_id,
            memory_id,
            result.importance,
            fact,
            &result.entities,
            result.event_time.as_deref(),
            idx + 1,
        )
        .await;
    }

    tracing::info!(
        "Session {session_id} compressed → memory_id={memory_id} (+{} facts, +{} procedures)",
        result.facts.len(),
        result.procedures.len()
    );
    Ok(memory_id)
}

#[allow(clippy::too_many_arguments)]
async fn persist_procedure(
    db: &Database,
    embedder: Option<&dyn Embedder>,
    store: &dyn VectorStore,
    project: &str,
    session_id: &str,
    parent_id: i64,
    importance: u8,
    procedure: &str,
    entities: &[String],
    ordinal: usize,
) {
    let tags = format!("procedural session:{session_id}");
    let pid = match db::insert_memory(db, project, session_id, procedure, Some(&tags)).await {
        Ok(pid) => pid,
        Err(e) => {
            tracing::warn!("procedural store failed (parent memory {parent_id}): {e}");
            return;
        }
    };
    if let Err(e) = db::upsert_memory_meta(db, pid, (importance as f64 / 10.0).max(0.75)).await {
        tracing::warn!("procedural meta failed (memory {pid}): {e}");
    }
    if let Err(e) = db::set_memory_scope_kind(db, pid, "project", "procedural").await {
        tracing::warn!("procedural kind tag failed (memory {pid}): {e}");
    }
    let mut governance = MemoryGovernance::derived_from(parent_id);
    governance.source_ref = Some(format!("mem:{parent_id}:procedure:{ordinal}"));
    if let Err(e) = db::apply_memory_governance(
        db,
        pid,
        "project",
        "procedural",
        &governance,
        Some("ironmem:derive"),
        "derive",
    )
    .await
    {
        tracing::warn!("procedural governance failed (memory {pid}): {e}");
    }
    let proc_lower = procedure.to_lowercase();
    for entity in entities {
        if proc_lower.contains(&entity.to_lowercase()) {
            if let Err(e) = db::insert_memory_entity(db, pid, entity).await {
                tracing::warn!("procedural entity index failed (memory {pid}): {e}");
            }
        }
    }
    if let Some(emb) = embedder {
        match emb.embed(&[procedure.to_string()]).await {
            Ok(mut vecs) => {
                if let Some(vec) = vecs.drain(..).next() {
                    if let Err(e) = store.upsert(db, pid, emb.id(), emb.dim(), &vec).await {
                        tracing::warn!("procedural embed upsert failed (memory {pid}): {e}");
                    }
                }
            }
            Err(e) => tracing::warn!("procedural embed failed (memory {pid}): {e}"),
        }
    }
}

/// Persist one extracted fact as a `kind=fact`, project-scoped memory tied to the
/// originating session, inheriting the parent's importance and (best-effort)
/// carrying its own embedding. Errors are logged against `parent_id` and
/// swallowed so one bad fact never fails an otherwise-successful compression.
#[allow(clippy::too_many_arguments)] // each arg is an independent field of the fact memory
async fn persist_fact(
    db: &Database,
    embedder: Option<&dyn Embedder>,
    store: &dyn VectorStore,
    project: &str,
    session_id: &str,
    parent_id: i64,
    importance: u8,
    fact: &str,
    entities: &[String],
    event_time: Option<&str>,
    ordinal: usize,
) {
    // Date-stamp the fact so its date rides INSIDE the retrievable text and is
    // visible to the answerer — the single biggest lever for temporal questions
    // (mirrors the high-scoring "{fact} (as of {date})" pattern). Undated
    // sessions store the fact verbatim.
    let stored = match event_time {
        Some(when) => format!("{fact} (as of {when})"),
        None => fact.to_string(),
    };
    let tags = format!("fact session:{session_id}");
    let fid = match db::insert_memory(db, project, session_id, &stored, Some(&tags)).await {
        Ok(fid) => fid,
        Err(e) => {
            tracing::warn!("fact store failed (parent memory {parent_id}): {e}");
            return;
        }
    };
    if let Err(e) = db::upsert_memory_meta(db, fid, importance as f64 / 10.0).await {
        tracing::warn!("fact meta failed (fact memory {fid}): {e}");
    }
    if let Err(e) = db::set_memory_scope_kind(db, fid, "project", "fact").await {
        tracing::warn!("fact kind tag failed (fact memory {fid}): {e}");
    }
    let mut governance = MemoryGovernance::derived_from(parent_id);
    governance.source_ref = Some(format!("mem:{parent_id}:fact:{ordinal}"));
    if let Err(e) = db::apply_memory_governance(
        db,
        fid,
        "project",
        "fact",
        &governance,
        Some("ironmem:derive"),
        "derive",
    )
    .await
    {
        tracing::warn!("fact governance failed (memory {fid}): {e}");
    }
    // Also tag the fact with the session's event_time so the time-aware boost can
    // surface it directly (not just via the dated text).
    if let Some(when) = event_time {
        if let Err(e) = db::set_memory_event_time(db, fid, when).await {
            tracing::warn!("fact event_time failed (fact memory {fid}): {e}");
        }
    }
    // Index the fact under any session entity it actually mentions, so the fact
    // (which usually carries the answer) is directly reachable by that name.
    let fact_lower = fact.to_lowercase();
    for entity in entities {
        if fact_lower.contains(&entity.to_lowercase()) {
            if let Err(e) = db::insert_memory_entity(db, fid, entity).await {
                tracing::warn!("fact entity index failed (fact memory {fid}): {e}");
            }
        }
    }
    if let Some(emb) = embedder {
        match emb.embed(std::slice::from_ref(&stored)).await {
            Ok(mut vecs) => {
                if let Some(vec) = vecs.drain(..).next() {
                    if let Err(e) = store.upsert(db, fid, emb.id(), emb.dim(), &vec).await {
                        tracing::warn!("fact embed upsert failed (fact memory {fid}): {e}");
                    }
                }
            }
            Err(e) => tracing::warn!("fact embed failed (fact memory {fid}): {e}"),
        }
    }
}

/// Store an explicit, user-curated memory (the Supermemory "add memory" pattern):
/// insert the memory + meta, tag it with scope/kind (both clamped to the known
/// sets), and best-effort embed it for semantic recall. Unlike compression there
/// is no session to summarize — `text` is stored verbatim as the memory.
/// `scope="user"` makes it a cross-project fact; `kind` classifies it. Returns
/// the new memory id.
#[allow(clippy::too_many_arguments)] // each arg is an independent field of the memory
pub async fn remember(
    db: &Database,
    embedder: Option<&dyn Embedder>,
    store: &dyn VectorStore,
    project: &str,
    scope: &str,
    kind: &str,
    text: &str,
    tags: Option<&str>,
) -> Result<i64> {
    remember_with_governance(
        db,
        embedder,
        store,
        project,
        scope,
        kind,
        text,
        tags,
        MemoryGovernance::explicit(),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn remember_with_governance(
    db: &Database,
    embedder: Option<&dyn Embedder>,
    store: &dyn VectorStore,
    project: &str,
    scope: &str,
    kind: &str,
    text: &str,
    tags: Option<&str>,
    governance: MemoryGovernance,
) -> Result<i64> {
    db::validate_memory_labels(scope, kind)?;
    governance.validate()?;
    // Explicit memories aren't tied to a compressed session; mark the origin so
    // they're distinguishable in session-history joins (no FK to sessions).
    let memory_id = db::insert_memory(db, project, "remember", text, tags).await?;
    // Deliberately curated → slightly above the neutral default importance.
    db::upsert_memory_meta(db, memory_id, 0.7).await?;
    db::set_memory_scope_kind(db, memory_id, scope, kind).await?;
    db::apply_memory_governance(
        db,
        memory_id,
        scope,
        kind,
        &governance,
        governance.writer_identity.as_deref(),
        "remember",
    )
    .await?;
    let explicit = CompressionResult {
        summary: text.to_string(),
        tags: tags.unwrap_or_default().to_string(),
        importance: 7,
        kind: db::clamp_kind(kind).to_string(),
        facts: if db::clamp_kind(kind) == "fact" {
            vec![text.to_string()]
        } else {
            Vec::new()
        },
        procedures: if db::clamp_kind(kind) == "procedural" {
            vec![text.to_string()]
        } else {
            Vec::new()
        },
        ..Default::default()
    };
    if let Err(e) =
        persist_memory_skim(db, memory_id, project, "remember", &explicit, &[], None).await
    {
        tracing::warn!("remember skim store failed (memory {memory_id}): {e}");
    }

    if let Some(emb) = embedder {
        let embed_text = match tags {
            Some(t) if !t.is_empty() => format!("{text} {t}"),
            _ => text.to_string(),
        };
        match emb.embed(&[embed_text]).await {
            Ok(mut vecs) => {
                if let Some(vec) = vecs.drain(..).next() {
                    if let Err(e) = store.upsert(db, memory_id, emb.id(), emb.dim(), &vec).await {
                        tracing::warn!("remember embed upsert failed (memory {memory_id}): {e}");
                    }
                }
            }
            Err(e) => tracing::warn!("remember embed failed (memory {memory_id}): {e}"),
        }
    }

    tracing::info!(
        "Remembered {}/{} memory → memory_id={memory_id} project={project}",
        db::clamp_scope(scope),
        db::clamp_kind(kind),
    );

    // Best-effort: keep the user profile fresh as cross-project memories grow.
    // Uses the deterministic local rollup (cfg=None → no network), so it never
    // blocks remember and never makes a surprise API call.
    if db::clamp_scope(scope) == "user" {
        let n = db::count_user_memories(db).await.unwrap_or(0);
        let no_profile = matches!(db::get_profile_memory(db).await, Ok(None));
        if no_profile || (n > 0 && n % crate::profile::PROFILE_REFRESH_EVERY == 0) {
            if let Err(e) = crate::profile::regenerate(db, embedder, store, None).await {
                tracing::warn!("profile auto-refresh failed: {e}");
            }
        }
    }

    Ok(memory_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::create_session;
    use crate::embedder::FakeEmbedder;
    use crate::vectorstore::SqliteVecStore;

    #[tokio::test]
    async fn persist_writes_memory_meta_and_embedding() {
        let path = std::env::temp_dir().join(format!("ironmem-cmp-{}.db", uuid::Uuid::new_v4()));
        let db = Database::new(&path.to_string_lossy()).await.unwrap();
        db.migrate().await.unwrap();
        db.ensure_ann(8).await.unwrap();
        let session = create_session(&db, "/tmp/p").await.unwrap();

        let emb = FakeEmbedder::new(8);
        let store = SqliteVecStore;
        let result = CompressionResult {
            summary: "implemented retrieval".into(),
            tags: "rust retrieval rrf".into(),
            importance: 8,
            kind: "architecture".into(),
            ..Default::default()
        };

        let id = persist(&db, Some(&emb), &store, "/tmp/p", &session, result)
            .await
            .unwrap();

        // Memory row exists.
        assert!(db::get_memory_by_id(&db, id).await.unwrap().is_some());
        // Importance persisted as 0.8 (8/10), and the classified kind landed on
        // the meta row at the default project scope.
        let info = db::get_memory_meta_full(&db, id).await.unwrap();
        assert!((info.importance - 0.8).abs() < 1e-9);
        assert_eq!(
            (info.scope.as_str(), info.kind.as_str()),
            ("project", "architecture")
        );
        // Embedding persisted under the embedder's model id.
        assert!(db::get_embedding(&db, "memory", id, emb.id())
            .await
            .unwrap()
            .is_some());
        let chunks = db::chunks_for_memories(&db, &[id]).await.unwrap();
        let memory_chunks = chunks.get(&id).expect("skim chunks written");
        assert!(memory_chunks
            .iter()
            .any(|c| c.chunk_id == format!("mem:{id}:overview")
                && c.density == "high"
                && c.kind == "architecture"));

        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn persist_stores_facts_as_searchable_memories() {
        let path = std::env::temp_dir().join(format!("ironmem-facts-{}.db", uuid::Uuid::new_v4()));
        let db = Database::new(&path.to_string_lossy()).await.unwrap();
        db.migrate().await.unwrap();
        db.ensure_ann(8).await.unwrap();
        let session = create_session(&db, "/tmp/p").await.unwrap();

        let emb = FakeEmbedder::new(8);
        let store = SqliteVecStore;
        let result = CompressionResult {
            summary: "Caroline attended community events".into(),
            tags: "caroline community".into(),
            importance: 6,
            kind: "session".into(),
            facts: vec![
                "Caroline joined the LGBTQ support group on 7 May 2023".into(),
                "Melanie painted a sunrise in 2022".into(),
            ],
            ..Default::default()
        };

        let id = persist(&db, Some(&emb), &store, "/tmp/p", &session, result)
            .await
            .unwrap();

        // Narrative memory exists.
        assert!(db::get_memory_by_id(&db, id).await.unwrap().is_some());

        // The date-bearing fact is retrievable by its date and tagged kind=fact,
        // as a memory distinct from the narrative.
        let hits = db::search_memories(&db, "/tmp/p", "7 May 2023", 10)
            .await
            .unwrap();
        let fact_hit = hits
            .iter()
            .find(|m| m.summary.contains("7 May 2023"))
            .expect("date fact must be retrievable by its date");
        assert_ne!(
            fact_hit.id, id,
            "fact is a memory distinct from the narrative"
        );
        let meta = db::get_memory_meta_full(&db, fact_hit.id).await.unwrap();
        assert_eq!(meta.kind, "fact", "fact memory must be tagged kind=fact");
        assert_eq!(meta.parent_memory_id, Some(id));
        let expected_source_ref = format!("mem:{id}:fact:1");
        assert_eq!(
            meta.source_ref.as_deref(),
            Some(expected_source_ref.as_str())
        );

        // The fact also carries an embedding (semantic recall path).
        assert!(db::get_embedding(&db, "memory", fact_hit.id, emb.id())
            .await
            .unwrap()
            .is_some());

        // The second fact is its own memory too.
        let melanie = db::search_memories(&db, "/tmp/p", "Melanie sunrise", 10)
            .await
            .unwrap();
        assert!(melanie.iter().any(|m| m.summary.contains("Melanie")));

        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn persist_date_stamps_facts_when_session_dated() {
        let path = std::env::temp_dir().join(format!("ironmem-df-{}.db", uuid::Uuid::new_v4()));
        let db = Database::new(&path.to_string_lossy()).await.unwrap();
        db.migrate().await.unwrap();
        let session = create_session(&db, "/tmp/p").await.unwrap();
        let store = crate::vectorstore::BruteForceStore;
        let result = CompressionResult {
            summary: "Caroline talked about adoption".into(),
            tags: "caroline".into(),
            importance: 6,
            kind: "session".into(),
            facts: vec!["Caroline researched adoption agencies".into()],
            event_time: Some("2023-05-08".into()),
            ..Default::default()
        };

        persist(&db, None, &store, "/tmp/p", &session, result)
            .await
            .unwrap();

        // The fact's stored text carries the date, and the fact memory is tagged
        // with event_time (both retrieval paths for temporal questions).
        let hits = db::search_memories(&db, "/tmp/p", "adoption 2023", 10)
            .await
            .unwrap();
        let fact = hits
            .iter()
            .find(|m| m.summary.contains("researched adoption agencies"))
            .expect("dated fact retrievable");
        assert!(
            fact.summary.contains("2023-05-08"),
            "fact text must carry the date"
        );
        let meta = db::get_memory_meta_full(&db, fact.id).await.unwrap();
        assert_eq!(meta.event_time.as_deref(), Some("2023-05-08"));
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn persist_stores_procedures_as_typed_memories() {
        let path = std::env::temp_dir().join(format!("ironmem-proc-{}.db", uuid::Uuid::new_v4()));
        let db = Database::new(&path.to_string_lossy()).await.unwrap();
        db.migrate().await.unwrap();
        let session = create_session(&db, "/tmp/p").await.unwrap();
        let store = crate::vectorstore::BruteForceStore;
        let result = CompressionResult {
            summary: "Operator OS memory planning".into(),
            tags: "operator-os memory".into(),
            importance: 7,
            kind: "session".into(),
            entities: vec!["Operator OS".into()],
            procedures: vec![
                "For Operator OS, keep tenant isolation explicit before shared memory.".into(),
            ],
            ..Default::default()
        };

        let parent = persist(&db, None, &store, "/tmp/p", &session, result)
            .await
            .unwrap();
        let hits = db::search_memories(&db, "/tmp/p", "tenant isolation", 10)
            .await
            .unwrap();
        let proc_mem = hits
            .iter()
            .find(|m| m.summary.contains("tenant isolation"))
            .expect("procedural memory should be searchable");
        assert_ne!(proc_mem.id, parent);
        let meta = db::get_memory_meta_full(&db, proc_mem.id).await.unwrap();
        assert_eq!(meta.kind, "procedural");
        assert_eq!(meta.parent_memory_id, Some(parent));
        let expected_source_ref = format!("mem:{parent}:procedure:1");
        assert_eq!(
            meta.source_ref.as_deref(),
            Some(expected_source_ref.as_str())
        );
        assert!(meta.importance >= 0.75);

        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn skim_fact_and_procedure_chunks_keep_source_spans() {
        let path = std::env::temp_dir().join(format!("ironmem-span-{}.db", uuid::Uuid::new_v4()));
        let db = Database::new(&path.to_string_lossy()).await.unwrap();
        db.migrate().await.unwrap();
        let session = create_session(&db, "/tmp/p").await.unwrap();
        let store = crate::vectorstore::BruteForceStore;
        let result = CompressionResult {
            summary: "Source-grounded memory upgrade".into(),
            tags: "source spans".into(),
            importance: 8,
            kind: "session".into(),
            facts: vec!["Caroline joined the LGBTQ support group on 7 May 2023".into()],
            procedures: vec!["For IronMem, preserve source spans for extracted facts.".into()],
            ..Default::default()
        };
        let observations = vec![db::Observation {
            id: 42,
            session_id: session.clone(),
            project: "/tmp/p".into(),
            tool: "note".into(),
            input: Some("Caroline joined the LGBTQ support group on 7 May 2023.".into()),
            output: Some("For IronMem, preserve source spans for extracted facts.".into()),
            created_at: 1,
        }];

        let memory_id = persist(&db, None, &store, "/tmp/p", &session, result.clone())
            .await
            .unwrap();
        let hash = store_session_transcript(&db, memory_id, &observations)
            .await
            .unwrap()
            .expect("transcript blob hash");
        persist_memory_skim(
            &db,
            memory_id,
            "/tmp/p",
            &session,
            &result,
            &observations,
            Some(&hash),
        )
        .await
        .unwrap();

        let chunks = db::chunks_for_memories(&db, &[memory_id]).await.unwrap();
        let chunks = chunks.get(&memory_id).unwrap();
        for kind in ["fact", "procedural"] {
            let chunk = chunks
                .iter()
                .find(|chunk| chunk.kind == kind)
                .expect("source-linked derived chunk");
            assert_eq!(chunk.source_hash.as_deref(), Some(hash.as_str()));
            assert!(chunk.source_start.is_some());
            assert!(chunk.source_end > chunk.source_start);
        }

        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn persist_stores_structured_relations_as_graph_edges() {
        let path = std::env::temp_dir().join(format!("ironmem-rel-{}.db", uuid::Uuid::new_v4()));
        let db = Database::new(&path.to_string_lossy()).await.unwrap();
        db.migrate().await.unwrap();
        let session = create_session(&db, "/tmp/p").await.unwrap();
        let store = crate::vectorstore::BruteForceStore;
        let result = CompressionResult {
            summary: "Caroline moved work forward".into(),
            tags: "caroline acme".into(),
            importance: 7,
            kind: "session".into(),
            event_time: Some("2026-06-05".into()),
            relations: vec![provider::MemoryRelation {
                source: "Caroline".into(),
                relation: "status".into(),
                target: "approved".into(),
                valid_from: None,
                valid_until: None,
                confidence: 0.88,
            }],
            ..Default::default()
        };

        let memory_id = persist(&db, None, &store, "/tmp/p", &session, result)
            .await
            .unwrap();

        let edges = db::memory_edges_for_entity(&db, Some("/tmp/p"), "Caroline", false, 10)
            .await
            .unwrap();
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].memory_id, memory_id);
        assert_eq!(edges[0].source, "Caroline");
        assert_eq!(edges[0].relation, "status");
        assert_eq!(edges[0].target, "approved");
        assert_eq!(edges[0].valid_from.as_deref(), Some("2026-06-05"));
        assert!((edges[0].confidence - 0.88).abs() < 1e-9);

        // Relation endpoints are also indexed as entities on the narrative row.
        assert_eq!(
            db::memories_for_entity(&db, Some("/tmp/p"), "approved", 10)
                .await
                .unwrap(),
            vec![memory_id]
        );

        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn persist_without_embedder_still_writes_meta() {
        let path = std::env::temp_dir().join(format!("ironmem-cmp2-{}.db", uuid::Uuid::new_v4()));
        let db = Database::new(&path.to_string_lossy()).await.unwrap();
        db.migrate().await.unwrap();
        let session = create_session(&db, "/tmp/p").await.unwrap();
        let store = crate::vectorstore::BruteForceStore;
        let result = CompressionResult {
            summary: "no embedder path".into(),
            tags: "fts only".into(),
            importance: 3,
            kind: "session".into(),
            ..Default::default()
        };

        let id = persist(&db, None, &store, "/tmp/p", &session, result)
            .await
            .unwrap();
        assert!(db::get_memory_by_id(&db, id).await.unwrap().is_some());
        assert!((db::get_memory_meta(&db, id).await.unwrap() - 0.3).abs() < 1e-9);
        // No embedding written.
        assert!(db::get_embedding(&db, "memory", id, "fake")
            .await
            .unwrap()
            .is_none());
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn remember_writes_typed_memory_and_embeds() {
        let path = std::env::temp_dir().join(format!("ironmem-rem-{}.db", uuid::Uuid::new_v4()));
        let db = Database::new(&path.to_string_lossy()).await.unwrap();
        db.migrate().await.unwrap();
        db.ensure_ann(8).await.unwrap();
        let emb = FakeEmbedder::new(8);
        let store = SqliteVecStore;

        // A user-scope preference stored from project A.
        let id = remember(
            &db,
            Some(&emb),
            &store,
            "/tmp/projA",
            "user",
            "preference",
            "prefers tabs over spaces",
            Some("style editor"),
        )
        .await
        .unwrap();

        // scope/kind landed; importance bumped above the neutral default.
        let info = db::get_memory_meta_full(&db, id).await.unwrap();
        assert_eq!(
            (info.scope.as_str(), info.kind.as_str()),
            ("user", "preference")
        );
        assert!((info.importance - 0.7).abs() < 1e-9);
        // Embedding written under the embedder's model id.
        assert!(db::get_embedding(&db, "memory", id, emb.id())
            .await
            .unwrap()
            .is_some());
        // Retrievable via the global user scope, irrespective of which project
        // it was created in (the cross-project guarantee).
        let users = db::get_recent_memories_scoped(&db, "user", None, 10)
            .await
            .unwrap();
        assert!(
            users.iter().any(|m| m.id == id),
            "user memory must be globally visible"
        );
        // It must NOT appear under another project's project-scope view.
        let proj_b = db::get_recent_memories_scoped(&db, "project", Some("/tmp/projB"), 10)
            .await
            .unwrap();
        assert!(!proj_b.iter().any(|m| m.id == id));

        // Supplied, unrecognized labels must not create a differently classified row.
        for (scope, kind) in [("bogus", "session"), ("project", "bogus")] {
            assert!(
                remember(&db, None, &store, "/tmp/projB", scope, kind, "x", None)
                    .await
                    .is_err()
            );
        }
        assert!(
            db::get_recent_memories_scoped(&db, "project", Some("/tmp/projB"), 10)
                .await
                .unwrap()
                .is_empty()
        );
        let plain = remember(
            &db,
            None,
            &store,
            "/tmp/projB",
            "project",
            "session",
            "x",
            None,
        )
        .await
        .unwrap();
        assert_eq!(
            db::get_memory_meta_full(&db, plain).await.unwrap().kind,
            "session"
        );

        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn store_session_transcript_round_trips() {
        let path = std::env::temp_dir().join(format!("ironmem-cmp3-{}.db", uuid::Uuid::new_v4()));
        let db = Database::new(&path.to_string_lossy()).await.unwrap();
        db.migrate().await.unwrap();
        let session = create_session(&db, "/tmp/p").await.unwrap();
        let store = crate::vectorstore::BruteForceStore;

        db::insert_observation(
            &db,
            &session,
            "/tmp/p",
            "Read",
            Some("src/main.rs"),
            Some("fn main(){}"),
            2048,
        )
        .await
        .unwrap();
        db::insert_observation(
            &db,
            &session,
            "/tmp/p",
            "Bash",
            Some("cargo test"),
            Some("ok"),
            2048,
        )
        .await
        .unwrap();
        let observations = db::get_observations_for_session(&db, &session)
            .await
            .unwrap();

        let result = CompressionResult {
            summary: "s".into(),
            tags: "t".into(),
            importance: 5,
            kind: "session".into(),
            ..Default::default()
        };
        let memory_id = persist(&db, None, &store, "/tmp/p", &session, result)
            .await
            .unwrap();

        let hash = store_session_transcript(&db, memory_id, &observations)
            .await
            .unwrap()
            .expect("transcript stored");

        // Linked on the memory and retrievable byte-exact.
        assert_eq!(
            db::get_memory_session_blob(&db, memory_id).await.unwrap(),
            Some(hash.clone())
        );
        let restored = crate::ccr::load_blob(&db, &hash).await.unwrap();
        let expected = build_transcript(&observations);
        assert_eq!(String::from_utf8(restored).unwrap(), expected);
        assert!(expected.contains("## Read"));

        // No observations → nothing stored.
        assert!(store_session_transcript(&db, memory_id, &[])
            .await
            .unwrap()
            .is_none());

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn local_compression_requires_no_provider_and_digests_the_session() {
        let observations = vec![db::Observation {
            id: 1,
            session_id: "session-1".to_string(),
            project: "/tmp/project".to_string(),
            tool: "shell".to_string(),
            input: Some("cargo test".to_string()),
            output: Some(
                "test result: ok\n\
                 FACT: IronMem records extraction receipts for local sessions.\n\
                 RELATION: Run:proof-1 | completed_for | Project:operator-os\n\
                 RELATION: Project:operator-os | part_of | Repository:BMC-INC/operator-os"
                    .to_string(),
            ),
            created_at: 1,
        }];

        let result = local_compression_result(&observations);

        assert_eq!(result.kind, "session");
        assert!(result.tags.contains("local-compression"));
        // The digest names what happened and points at the retained transcript.
        // It does not carry the transcript: `test result: ok` is raw tool
        // output, and lives in the CCR blob rather than in every future
        // session's context window.
        assert!(result.summary.contains("1 observation,"));
        assert!(result.summary.contains("shell x1"));
        assert!(result.summary.contains("extraction receipts"));
        assert!(!result.summary.contains("cargo test"));
        assert!(result.summary.contains("retrieve_original"));
        assert!(!result.summary.contains("test result: ok"));
        assert_eq!(
            result.facts,
            vec!["IronMem records extraction receipts for local sessions."]
        );
        assert_eq!(result.relations.len(), 2);
        assert_eq!(result.relations[0].source, "Run:proof-1");
        assert_eq!(result.relations[0].relation, "completed_for");
        assert_eq!(result.relations[0].target, "Project:operator-os");
        assert_eq!(result.relations[0].confidence, 1.0);
    }

    #[test]
    fn local_summary_reserves_expansion_pointer() {
        let extraction = crate::local_extractor::LocalExtraction {
            facts: vec!["✓".repeat(10_000); 8],
            procedures: vec![],
        };
        let summary = local_summary(&[], &extraction);
        assert!(summary.len() <= LOCAL_SUMMARY_MAX_BYTES);
        assert!(summary.ends_with("retrieve it with `retrieve_original` on this memory."));
    }

    #[test]
    fn local_summary_stays_small_for_a_large_session() {
        // The regression this guards: the local summary used to be the whole
        // transcript truncated at 48 KB, and `ironmem inject` writes summaries
        // into IRONMEM.md, so a handful of offline sessions put hundreds of
        // kilobytes of raw tool output into every later session's context.
        let observations = (0..500)
            .map(|i| db::Observation {
                id: i,
                session_id: "session-1".to_string(),
                project: "/tmp/project".to_string(),
                tool: if i % 2 == 0 { "Bash" } else { "Edit" }.to_string(),
                input: Some(format!("command number {i}")),
                output: Some("x".repeat(4_000)),
                created_at: i,
            })
            .collect::<Vec<_>>();

        let result = local_compression_result(&observations);

        assert!(
            result.summary.len() <= LOCAL_SUMMARY_MAX_BYTES,
            "summary was {} bytes",
            result.summary.len()
        );
        assert!(result.summary.contains("500 observations,"));
        assert!(!result.summary.contains(&"x".repeat(100)));
    }

    #[test]
    fn local_summary_is_stable_across_runs() {
        let observations = vec![
            db::Observation {
                id: 1,
                session_id: "s".to_string(),
                project: "/tmp/p".to_string(),
                tool: "Edit".to_string(),
                input: Some("{\"file_path\": \"src/lib.rs\"}".to_string()),
                output: Some("ok".to_string()),
                created_at: 1,
            },
            db::Observation {
                id: 2,
                session_id: "s".to_string(),
                project: "/tmp/p".to_string(),
                tool: "Bash".to_string(),
                input: Some("cargo test".to_string()),
                output: Some("test result: ok".to_string()),
                created_at: 2,
            },
        ];

        // Two tools appear once each, so only a deterministic tie-break keeps
        // the digest byte-identical between runs.
        let first = local_compression_result(&observations).summary;
        let second = local_compression_result(&observations).summary;
        assert_eq!(first, second);
        assert!(first.contains("Bash x1, Edit x1"));
    }

    #[test]
    fn cloud_enrichment_preserves_local_extraction_and_deduplicates() {
        let local = CompressionResult {
            summary: "local".into(),
            facts: vec!["Local fact".into()],
            procedures: vec!["Local rule".into()],
            ..Default::default()
        };
        let cloud = CompressionResult {
            summary: "enriched".into(),
            facts: vec!["local FACT".into(), "Cloud fact".into()],
            procedures: vec!["Cloud rule".into()],
            ..Default::default()
        };
        let result = enrich_local_result(local, cloud);
        assert_eq!(result.summary, "enriched");
        assert_eq!(result.facts, vec!["Local fact", "Cloud fact"]);
        assert_eq!(result.procedures, vec!["Local rule", "Cloud rule"]);
    }

    #[tokio::test]
    async fn local_mode_graduates_session_without_cloud_authentication() {
        let path =
            std::env::temp_dir().join(format!("ironmem-local-cmp-{}.db", uuid::Uuid::new_v4()));
        let db = Database::new(&path.to_string_lossy()).await.unwrap();
        db.migrate().await.unwrap();
        let session = create_session(&db, "/tmp/local-first").await.unwrap();
        db::insert_observation(
            &db,
            &session,
            "/tmp/local-first",
            "Bash",
            Some("cargo test"),
            Some("test result: ok"),
            2048,
        )
        .await
        .unwrap();
        let cfg = Config {
            provider: crate::provider::Provider::Vertex,
            vertex_project: Some("must-not-be-called".to_string()),
            compression: crate::config::CompressionConfig {
                mode: CompressionMode::Local,
            },
            ..Config::default()
        };
        let store = crate::vectorstore::BruteForceStore;

        let memory_id = run(&db, None, &store, &cfg, &session).await.unwrap();

        let saved = db::get_memory_by_id(&db, memory_id).await.unwrap().unwrap();
        assert!(saved.summary.contains("Local session archive"));
        assert!(!saved.summary.contains("cargo test"));
        assert!(
            db::get_session(&db, &session)
                .await
                .unwrap()
                .unwrap()
                .compressed
        );
        let hash = db::get_memory_session_blob(&db, memory_id)
            .await
            .unwrap()
            .unwrap();
        let source = crate::ccr::load_blob(&db, &hash).await.unwrap();
        assert!(String::from_utf8(source).unwrap().contains("cargo test"));
        let _ = std::fs::remove_file(path);
    }
}
