//! Background reflection and consolidation.
//!
//! Consolidation is additive. Only duplicate statements in the same project
//! and kind qualify. Word overlap is useful for synthesis, not equivalence.

use anyhow::Result;
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::config::Config;
use crate::db::{self, Database, Memory, ReflectionProposal};
use crate::embedder::Embedder;
use crate::vectorstore::VectorStore;

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct ReflectionReport {
    pub scanned: usize,
    pub proposals: usize,
    pub applied: usize,
    pub dry_run: bool,
    pub proposals_written: Vec<i64>,
}

const REFLECT_KINDS: &[&str] = &[
    "fact",
    "procedural",
    "preference",
    "architecture",
    "learned_pattern",
    "project_config",
    "error_solution",
];

fn normalize(text: &str) -> Vec<String> {
    let stop: HashSet<&str> = [
        "the", "and", "for", "with", "that", "this", "from", "into", "when", "then", "than",
        "should", "must", "will", "memory", "session",
    ]
    .into_iter()
    .collect();
    let mut terms: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| s.len() >= 3 && !stop.contains(s.as_str()))
        .collect();
    terms.sort();
    terms.dedup();
    terms
}

fn find_groups(memories: &[Memory]) -> Vec<Vec<Memory>> {
    // A short token, letter case, sign or word position can reverse a claim.
    // Keep the whole statement in the key instead of a lossy signature or score.
    let mut groups = BTreeMap::new();
    for memory in memories {
        let text = memory.summary.trim();
        if text.is_empty() || crate::activity::is_source_summary(text) {
            continue;
        }
        groups
            .entry((&memory.project, text))
            .or_insert_with(Vec::new)
            .push(memory.clone());
    }
    groups.into_values().filter(|g| g.len() > 1).collect()
}

pub async fn run(
    db: &Database,
    embedder: Option<&dyn Embedder>,
    store: &dyn VectorStore,
    project: Option<&str>,
    dry_run: bool,
    apply: bool,
    limit: i64,
) -> Result<ReflectionReport> {
    let mut report = ReflectionReport {
        dry_run,
        ..Default::default()
    };

    for kind in REFLECT_KINDS {
        let memories = db::reflection_inputs(db, project, kind, limit).await?;
        report.scanned += memories.len();
        for group in find_groups(&memories) {
            let mut ids: Vec<i64> = group.iter().map(|m| m.id).collect();
            ids.sort_unstable();
            let project_for_write = &group[0].project;
            if db::already_consolidated(db, project_for_write, kind, &ids).await? {
                continue;
            }
            let summary = format!(
                "Consolidated {kind} memory from {} duplicate fragments:\n- {}",
                group.len(),
                group[0].summary.trim()
            );
            report.proposals += 1;
            if !dry_run {
                let proposal_id =
                    db::insert_reflection_proposal(db, project_for_write, kind, &ids, &summary)
                        .await?;
                report.proposals_written.push(proposal_id);
                if apply {
                    crate::compress::remember(
                        db,
                        embedder,
                        store,
                        project_for_write,
                        "project",
                        kind,
                        &summary,
                        Some("reflection consolidated"),
                    )
                    .await?;
                    db::mark_reflection_proposal_applied(db, proposal_id).await?;
                    report.applied += 1;
                }
            }
        }
    }
    Ok(report)
}

// ── Transitive synthesis (Track B) ──────────────────────────────────────────
//
// Synthesis groups related facts for inference. It never treats word overlap
// as proof of a duplicate. Derived facts are quarantined for review.

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct SynthesisReport {
    pub scanned: usize,
    pub groups: usize,
    pub derived: usize,
    pub sources_reinforced: usize,
    pub dry_run: bool,
    pub derived_ids: Vec<i64>,
}

/// Group facts that share a salient (entity-like) term but aren't pure
/// duplicates, so the model has complementary material to chain. Each group is a
/// small set of distinct memories co-mentioning one term. Ubiquitous terms
/// (linking too many memories to be a specific entity) are skipped.
fn find_synthesis_groups(
    memories: &[Memory],
    max_group: usize,
    max_groups: usize,
) -> Vec<Vec<Memory>> {
    let normalized: HashMap<i64, Vec<String>> = memories
        .iter()
        .map(|m| (m.id, normalize(&m.summary)))
        .collect();
    let by_id: HashMap<i64, &Memory> = memories.iter().map(|m| (m.id, m)).collect();
    let mut by_term: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    for m in memories {
        if let Some(terms) = normalized.get(&m.id) {
            for t in terms.iter().filter(|t| t.len() >= 4) {
                by_term.entry(t.clone()).or_default().push(m.id);
            }
        }
    }
    let mut groups: Vec<Vec<Memory>> = Vec::new();
    let mut seen: HashSet<Vec<i64>> = HashSet::new();
    for (_term, mut ids) in by_term {
        ids.sort_unstable();
        ids.dedup();
        if ids.len() < 2 || ids.len() > max_group.saturating_mul(3) {
            continue;
        }
        ids.truncate(max_group);
        if !seen.insert(ids.clone()) {
            continue;
        }
        let group: Vec<Memory> = ids
            .iter()
            .filter_map(|id| by_id.get(id).map(|m| (*m).clone()))
            .collect();
        if group.len() >= 2 {
            groups.push(group);
            if groups.len() >= max_groups {
                break;
            }
        }
    }
    groups
}

fn build_synthesis_prompt(group: &[Memory]) -> String {
    let mut p = String::from(
        "You combine existing memory facts via multi-hop reasoning.\n\
         Below are related facts about overlapping entities. Output ONLY NEW facts \
         that REQUIRE combining two or more lines — facts not already stated by any \
         single line. Resolve pronouns and relative references to concrete entities \
         so each derived fact stands alone. One fact per line, terse. If nothing can \
         be soundly derived, output exactly: NONE\n\nFacts:\n",
    );
    let mut seen = HashSet::new();
    for m in group {
        let s = m.summary.trim();
        if seen.insert(s.to_ascii_lowercase()) {
            p.push_str("- ");
            p.push_str(s);
            p.push('\n');
        }
    }
    p.push_str("\nDerived facts:\n");
    p
}

fn parse_derived_facts(reply: &str, inputs: &[Memory], max_per_group: usize) -> Vec<String> {
    let input_set: HashSet<String> = inputs
        .iter()
        .map(|m| m.summary.trim().to_ascii_lowercase())
        .collect();
    let mut out = Vec::new();
    for raw in reply.lines() {
        let line = raw.trim().trim_start_matches(['-', '*', '•']).trim();
        // strip a leading enumerator like "1." / "2)"
        let line = line
            .trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ')' || c == ' ')
            .trim();
        if line.len() < 8 {
            continue;
        }
        let lc = line.to_ascii_lowercase();
        if lc == "none" || lc == "derived facts:" || input_set.contains(&lc) {
            continue;
        }
        out.push(line.to_string());
        if out.len() >= max_per_group {
            break;
        }
    }
    out
}

/// Derive new multi-hop facts from existing facts and store them additively,
/// reinforcing each source (which feeds the #5 trust signal). `apply=false` is a
/// dry run (counts only, no writes, no LLM-free — it still queries the model to
/// report how many facts WOULD be derived).
#[allow(clippy::too_many_arguments)]
pub async fn synthesize(
    db: &Database,
    embedder: Option<&dyn Embedder>,
    store: &dyn VectorStore,
    config: &Config,
    project: Option<&str>,
    apply: bool,
    limit: i64,
    max_groups: usize,
) -> Result<SynthesisReport> {
    let mut report = SynthesisReport {
        dry_run: !apply,
        ..Default::default()
    };
    // Facts are the multi-hop substrate.
    let memories = db::reflection_inputs(db, project, "fact", limit).await?;
    report.scanned = memories.len();
    let groups = find_synthesis_groups(&memories, 6, max_groups);
    report.groups = groups.len();

    for group in groups {
        let prompt = build_synthesis_prompt(&group);
        // A single group's LLM failure shouldn't abort the whole pass.
        let reply = match crate::provider::complete_with(&prompt, &config.model, config).await {
            Ok(r) => r,
            Err(_) => continue,
        };
        let derived = parse_derived_facts(&reply, &group, 4);
        if derived.is_empty() {
            continue;
        }
        let project_for_write = group
            .first()
            .map(|m| m.project.as_str())
            .or(project)
            .unwrap_or("global");
        if !apply {
            report.derived += derived.len();
            continue;
        }
        // Primary source for the governance parent link; the full source set is
        // captured as `derives` edges + a ledger entry below.
        let primary_source = group.first().map(|m| m.id).unwrap_or(0);
        let source_ids: Vec<i64> = group.iter().map(|m| m.id).collect();
        for fact in &derived {
            // Govern the derived memory: source_type=derived, trust=medium,
            // writer="ironmem:derive", and kind="inference" so it is QUARANTINED
            // from default retrieval (retrieval::exclude_derived) until a caller
            // explicitly asks for derived memories.
            let governance = crate::governance::MemoryGovernance::derived_from(primary_source);
            let id = crate::compress::remember_with_governance(
                db,
                embedder,
                store,
                project_for_write,
                "project",
                "inference",
                fact,
                Some("synthesized,derived"),
                governance,
            )
            .await?;
            db::add_supporting_evidence_from_memories(db, id, &source_ids).await?;
            report.derived_ids.push(id);
            report.derived += 1;

            // Provenance: a `derives` edge from each source memory to the derived
            // memory. memory_edges is an entity graph, so memories are addressed
            // as `memory:{id}` nodes — queryable via memory_edges_for_memory(id).
            for &src in &source_ids {
                let edge = db::NewMemoryEdge {
                    project: project_for_write.to_string(),
                    memory_id: id,
                    source: format!("memory:{src}"),
                    relation: "derives".to_string(),
                    target: format!("memory:{id}"),
                    valid_from: None,
                    valid_until: None,
                    confidence: 0.5,
                };
                let _ = db::insert_memory_edge(db, &edge).await;
            }

            // Tamper-evident ledger entry recording the inference and its
            // sources, so any derived fact can be traced back to its evidence.
            let payload = serde_json::json!({
                "derived_memory_id": id,
                "source_memory_ids": source_ids,
                "fact": fact,
            })
            .to_string();
            let _ = db::append_memory_ledger(
                db,
                crate::governance::DEFAULT_NAMESPACE,
                Some(id),
                "derive",
                Some("ironmem:derive"),
                &payload,
            )
            .await;
        }
        // Reinforce the sources: positive feedback bumps trust_ref_count +
        // trust_last_validated_at (the #5 signal), so facts that corroborated a
        // derivation rank higher when temporal_trust.weight > 0.
        for m in &group {
            if db::record_memory_feedback(
                db,
                m.id,
                project_for_write,
                "synthesized",
                0.5,
                Some("source of a synthesized fact"),
            )
            .await
            .is_ok()
            {
                report.sources_reinforced += 1;
            }
        }
    }
    Ok(report)
}

pub async fn list(
    db: &Database,
    project: Option<&str>,
    status: Option<&str>,
    limit: i64,
) -> Result<Vec<ReflectionProposal>> {
    db::reflection_proposals(db, project, status, limit).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn similar_fragments_are_not_proof_of_equivalence() {
        let a = Memory {
            id: 1,
            project: "p".into(),
            session_id: "s".into(),
            summary: "Always run cargo test before release".into(),
            tags: None,
            created_at: 1,
        };
        let b = Memory {
            id: 2,
            project: "p".into(),
            session_id: "s".into(),
            summary: "Run cargo test before releasing changes".into(),
            tags: None,
            created_at: 2,
        };
        assert!(find_groups(&[a, b]).is_empty());
    }

    #[test]
    fn does_not_consolidate_tool_activity_as_facts() {
        let memories: Vec<_> = [
            "The user executed the command `ls /tmp/execlayer` to list files in the project root.",
            "The user executed the command `ls /tmp/execlayer/api` to list files in the project.",
        ]
        .into_iter()
        .enumerate()
        .map(|(id, summary)| Memory {
            id: id as i64,
            project: "p".into(),
            session_id: "s".into(),
            summary: summary.into(),
            tags: Some("fact".into()),
            created_at: 1,
        })
        .collect();
        assert!(find_groups(&memories).is_empty());
    }

    #[tokio::test]
    async fn consolidation_preserves_distinctions_across_all_entry_points() -> Result<()> {
        let pairs = [
            ("allow production changes", "allow no production changes"),
            ("run the backup", "do not run the backup"),
            ("deploy on Friday", "never deploy on Friday"),
            ("prefer the blue theme", "prefer the red theme"),
            ("prefer the blue theme", "no longer prefer the blue theme"),
            ("use port 80", "correction: use port 81"),
            ("voltage limit 5 V", "voltage limit 9 V"),
            ("offset -12", "offset +12"),
            ("read 20 MB", "read 20 Mb"),
            ("Alice reports to Bob", "Bob reports to Alice"),
            (
                "a b c long alpha beta gamma delta omega theta sigma tau version 1",
                "a b c long alpha beta gamma delta omega theta sigma tau version 2",
            ),
            ("use local cache", "use local cache"),
            ("keep the backup", " keep the backup "),
        ];
        let store = crate::vectorstore::BruteForceStore;
        for mode in ["manual", "scheduled", "automatic"] {
            let path = std::env::temp_dir().join(format!("reflect-{}.db", uuid::Uuid::new_v4()));
            let db = Database::new(path.to_str().unwrap()).await?;
            db.migrate().await?;
            let mut cfg = Config::default();
            cfg.auto_dream.enabled = mode != "manual";
            let mut originals = Vec::new();
            let mut expected = Vec::new();
            for (i, (a, b)) in pairs.iter().enumerate() {
                let mut ids = Vec::new();
                for text in [a, b] {
                    let summary = format!("case{i} {}", text.trim_start());
                    let id = crate::compress::remember(
                        &db,
                        None,
                        &store,
                        "p",
                        "project",
                        "preference",
                        &summary,
                        None,
                    )
                    .await?;
                    originals.push((id, summary));
                    ids.push(id);
                }
                if a.trim() == b.trim() {
                    expected.push(ids);
                }
            }
            crate::compress::remember(
                &db,
                None,
                &store,
                "q",
                "project",
                "preference",
                "case0 allow production changes",
                None,
            )
            .await?;
            assert_eq!(
                run(&db, None, &store, None, true, false, 200)
                    .await?
                    .proposals,
                2
            );
            assert!(db::reflection_proposals(&db, None, None, 200)
                .await?
                .is_empty());
            run(&db, None, &store, Some("p"), false, false, 200).await?;
            let proposed = db::reflection_proposals(&db, None, Some("proposed"), 200).await?;
            assert_eq!(proposed.len(), 2);
            for p in proposed {
                assert!(expected.contains(&p.source_memory_ids));
            }
            match mode {
                "manual" => {
                    assert_eq!(
                        run(&db, None, &store, None, false, true, 200)
                            .await?
                            .applied,
                        2
                    );
                }
                "scheduled" => {
                    // Give the fixture a completed idle interval without a wall-clock sleep.
                    crate::sqlx::query("UPDATE memories SET created_at=created_at-3600")
                        .execute(&db.pool)
                        .await?;
                    let options = crate::sweep::DreamSweepOptions {
                        due_after_secs: 900,
                        apply: cfg.auto_dream.enabled,
                        dry_run: false,
                        limit: 200,
                    };
                    let report =
                        crate::sweep::run_dream_sweep(&db, &cfg, &options, None, &store).await?;
                    assert_eq!(report.failed, 0);
                    assert!(report.dreamed > 0);
                }
                _ => crate::auto_dream::run_pass(&db, &cfg, None, &store, "p", 3600).await,
            }
            assert_eq!(
                db::reflection_proposals(&db, None, Some("applied"), 200)
                    .await?
                    .len(),
                2,
                "{mode}"
            );
            assert_eq!(
                run(&db, None, &store, None, false, true, 200)
                    .await?
                    .applied,
                0
            );
            let retrieved = db::get_recent_memories_in_namespace(&db, "local", "p", 200).await?;
            for (id, text) in originals {
                assert!(retrieved.iter().any(|m| m.id == id && m.summary == text));
                assert!(db::feedback_for_memory(&db, id).await?.is_empty());
            }
            db.pool.close().await;
            std::fs::remove_file(path)?;
        }
        Ok(())
    }
}
