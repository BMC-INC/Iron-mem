//! Deterministic, extractive fact and procedure mining for offline mode.
//!
//! Every emitted item is either an explicit marker or an extractive sentence
//! from a natural-language observation. Tool activity stays in the transcript.
//! The extractor never generates content and never performs network I/O.

use std::collections::HashSet;

use crate::db::Observation;

const MAX_ITEMS: usize = 96;
const MAX_ITEM_BYTES: usize = 600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalExtraction {
    pub facts: Vec<String>,
    pub procedures: Vec<String>,
}

pub fn extract(observations: &[Observation]) -> LocalExtraction {
    let mut facts = Vec::new();
    let mut procedures = Vec::new();
    let mut seen_facts = HashSet::new();
    let mut seen_procedures = HashSet::new();

    for observation in observations {
        for text in [observation.input.as_deref(), observation.output.as_deref()]
            .into_iter()
            .flatten()
        {
            extract_markers(
                text,
                &mut facts,
                &mut procedures,
                &mut seen_facts,
                &mut seen_procedures,
            );
        }

        if is_natural_language_tool(&observation.tool) {
            if let Some(input) = &observation.input {
                // Hook clients serialize tool arguments as JSON. Only interpret
                // authored text fields; recipients, tool results and schemas
                // are not statements made by the author.
                let payload = serde_json::from_str::<serde_json::Value>(input).ok();
                let mut extract_text = |text: &str| {
                    extract_markers(
                        text,
                        &mut facts,
                        &mut procedures,
                        &mut seen_facts,
                        &mut seen_procedures,
                    );
                    extract_signal_sentences(
                        text,
                        &mut facts,
                        &mut procedures,
                        &mut seen_facts,
                        &mut seen_procedures,
                    );
                };
                match payload {
                    Some(serde_json::Value::Object(fields)) => {
                        for key in ["message", "text", "content", "description", "subject"] {
                            if let Some(text) = fields.get(key).and_then(|value| value.as_str()) {
                                extract_text(text);
                            }
                        }
                    }
                    Some(serde_json::Value::String(text)) => extract_text(&text),
                    None if !input.trim_start().starts_with(['{', '[']) => extract_text(input),
                    _ => {}
                }
            }
        }

        if facts.len() + procedures.len() >= MAX_ITEMS {
            break;
        }
    }

    LocalExtraction { facts, procedures }
}

fn extract_markers(
    text: &str,
    facts: &mut Vec<String>,
    procedures: &mut Vec<String>,
    seen_facts: &mut HashSet<String>,
    seen_procedures: &mut HashSet<String>,
) {
    for line in text.lines() {
        let line = line.trim().trim_start_matches(['-', '*']).trim();
        for prefix in ["FACT:", "MEMORY:"] {
            if let Some(value) = strip_prefix_ascii_case(line, prefix) {
                push_unique(facts, seen_facts, value.to_string());
            }
        }
        for prefix in ["PROCEDURE:", "RULE:"] {
            if let Some(value) = strip_prefix_ascii_case(line, prefix) {
                push_unique(procedures, seen_procedures, value.to_string());
            }
        }
    }
}

fn extract_signal_sentences(
    text: &str,
    facts: &mut Vec<String>,
    procedures: &mut Vec<String>,
    seen_facts: &mut HashSet<String>,
    seen_procedures: &mut HashSet<String>,
) {
    for raw in text.lines().flat_map(|line| line.split_inclusive(". ")) {
        let sentence = raw
            .trim()
            .trim_matches(|c| matches!(c, '"' | '\'' | '[' | ']' | '{' | '}' | ','));
        if !is_safe_sentence(sentence) {
            continue;
        }
        let lower = sentence.to_ascii_lowercase();
        if [" must ", " should ", " always ", " never ", " do not "]
            .iter()
            .any(|signal| format!(" {lower} ").contains(signal))
        {
            push_unique(procedures, seen_procedures, sentence.to_string());
        } else if [
            "decided",
            "implemented",
            "completed",
            "fixed",
            "configured",
            "deployed",
            "verified",
            "approved",
            "requires",
            "uses ",
            "agreed",
        ]
        .iter()
        .any(|signal| lower.contains(signal))
        {
            push_unique(facts, seen_facts, sentence.to_string());
        }
    }
}

fn is_safe_sentence(text: &str) -> bool {
    let words = text.split_whitespace().count();
    (4..=80).contains(&words)
        && text.len() <= MAX_ITEM_BYTES
        && !text.starts_with(['$', '#', '<'])
        && !text.contains("-----BEGIN")
        && !text.contains("api_key")
        && !text.contains("token=")
        && !text.contains("password=")
        && text.chars().filter(|c| *c == '{' || *c == '}').count() <= 2
}

fn is_natural_language_tool(tool: &str) -> bool {
    let lower = tool.to_ascii_lowercase();
    lower.contains("task")
        || lower.contains("approvedmemory")
        || lower.contains("askuser")
        || lower.contains("sendmessage")
        || matches!(
            lower.as_str(),
            "collaborationsend_message"
                | "collaboration.send_message"
                | "send_message_to_user_async"
                | "functions.send_message_to_user_async"
                | "remember"
        )
}

fn strip_prefix_ascii_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.get(..prefix.len())
        .filter(|head| head.eq_ignore_ascii_case(prefix))
        .map(|_| text[prefix.len()..].trim())
        .filter(|value| !value.is_empty())
}

fn push_unique(target: &mut Vec<String>, seen: &mut HashSet<String>, value: String) {
    let value = value.trim().trim_end_matches(',').trim().to_string();
    if value.is_empty()
        || value.len() > MAX_ITEM_BYTES
        || target.len() >= MAX_ITEMS
        || crate::activity::is_source_summary(&value)
    {
        return;
    }
    let key = value.to_ascii_lowercase();
    if seen.insert(key) {
        target.push(value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obs(tool: &str, input: &str, output: &str) -> Observation {
        Observation {
            id: 1,
            session_id: "s".into(),
            project: "/tmp/p".into(),
            tool: tool.into(),
            input: Some(input.into()),
            output: Some(output.into()),
            created_at: 1,
        }
    }

    #[test]
    fn extracts_explicit_markers_and_deduplicates() {
        let result = extract(&[obs(
            "Read",
            "FACT: IronMem stores archives locally\nPROCEDURE: Never send archives online",
            "fact: IronMem stores archives locally",
        )]);
        assert_eq!(result.facts, vec!["IronMem stores archives locally"]);
        assert_eq!(result.procedures, vec!["Never send archives online"]);
    }

    #[test]
    fn leaves_routine_tool_activity_in_the_transcript() {
        let result = extract(&[
            obs("Bash", "ls /tmp/execlayer", "Process exited with code 0"),
            obs(
                "Bash",
                "cargo test --all-targets",
                "test result: ok. 248 passed",
            ),
            obs("Edit", "src/compress.rs", "updated"),
            obs("Bash", "TOKEN=private cargo test", "test result: ok"),
            obs("Read", "FACT: Command `ls` completed successfully.", ""),
            obs(
                "TaskUpdate",
                "ExecLayer decided to require signed receipts.",
                "",
            ),
        ]);
        assert_eq!(
            result.facts,
            vec!["ExecLayer decided to require signed receipts."]
        );
        assert!(result.procedures.is_empty());
    }

    #[test]
    fn extracts_authored_sentences_from_codex_messages() {
        let result = extract(&[
            obs(
                "collaborationsend_message",
                r#"{"target":"This should remain metadata","message":"We verified the snapshot restore. Other checks are pending."}"#,
                "",
            ),
            obs(
                "send_message_to_user_async",
                r#"{"message":"The importer must preserve receipt identifiers."}"#,
                "",
            ),
            obs(
                "Bash",
                r#"{"message":"The importer must ignore shell output."}"#,
                "",
            ),
        ]);
        assert_eq!(result.facts, ["We verified the snapshot restore."]);
        assert_eq!(
            result.procedures,
            ["The importer must preserve receipt identifiers."]
        );
    }

    #[test]
    fn extracts_rules_and_decisions_from_natural_language_tools_only() {
        let result = extract(&[
            obs("TaskCreate", "IronMem must remain offline first", ""),
            obs(
                "TaskUpdate",
                "The team decided to use durable extraction receipts",
                "",
            ),
            obs("Read", "An example should not become a procedure", ""),
        ]);
        assert_eq!(result.procedures, vec!["IronMem must remain offline first"]);
        assert_eq!(
            result.facts,
            vec!["The team decided to use durable extraction receipts"]
        );
    }
}
