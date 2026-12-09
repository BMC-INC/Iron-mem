//! Multi-agent sync primitives.
//!
//! IronMem stays local-first, but teams can point multiple agents at Postgres.
//! This module records idempotent CRDT-style operations in an append-only log.
//! Events are immutable, ordered by Lamport clock, and safe to import more than
//! once because `event_id` is the conflict-free identity.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::{self, Database, SyncEvent};

#[derive(Debug, Serialize, Deserialize)]
pub struct SyncPayload {
    pub kind: String,
    pub memory_id: Option<i64>,
    pub edge_id: Option<i64>,
    pub body: serde_json::Value,
}

impl SyncPayload {
    pub fn from_body(node: &str, kind: &str, body: serde_json::Value) -> Result<Self> {
        anyhow::ensure!(
            !node.trim().is_empty() && !kind.trim().is_empty(),
            "node and operation must not be empty"
        );
        let id = |key: &str| {
            body.get(key)
                .map(|v| {
                    v.as_i64()
                        .filter(|n| *n > 0)
                        .ok_or_else(|| anyhow::anyhow!("{key} must be a positive integer"))
                })
                .transpose()
        };
        Ok(Self {
            kind: kind.into(),
            memory_id: id("memory_id")?,
            edge_id: id("edge_id")?,
            body,
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PublishResult {
    pub event_id: String,
    pub inserted: bool,
    pub lamport: i64,
}

pub async fn next_lamport(db: &Database, project: Option<&str>) -> Result<i64> {
    let events = db::list_sync_events(db, project, 0, i64::MAX).await?;
    events
        .iter()
        .map(|e| e.lamport)
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("sync clock exhausted"))
}

pub async fn publish(
    db: &Database,
    node_id: &str,
    project: Option<&str>,
    op_type: &str,
    payload: &SyncPayload,
) -> Result<PublishResult> {
    let lamport = next_lamport(db, project).await?;
    let event_id = format!("sync-{}", Uuid::new_v4());
    let raw = serde_json::to_string(payload)?;
    let inserted =
        db::insert_sync_event(db, &event_id, node_id, project, lamport, op_type, &raw).await?;
    Ok(PublishResult {
        event_id,
        inserted,
        lamport,
    })
}

#[allow(dead_code)]
pub async fn import_events(db: &Database, events: &[SyncEvent]) -> Result<usize> {
    for e in events {
        anyhow::ensure!(
            !e.event_id.trim().is_empty()
                && !e.node_id.trim().is_empty()
                && !e.op_type.trim().is_empty()
                && (1..i64::MAX).contains(&e.lamport),
            "invalid sync event identity or clock"
        );
        serde_json::from_str::<serde_json::Value>(&e.payload)?;
    }
    let mut inserted = 0;
    for event in events {
        if db::insert_sync_event(
            db,
            &event.event_id,
            &event.node_id,
            event.project.as_deref(),
            event.lamport,
            &event.op_type,
            &event.payload,
        )
        .await?
        {
            inserted += 1;
        }
    }
    Ok(inserted)
}

pub async fn export_events(
    db: &Database,
    project: Option<&str>,
    after_lamport: i64,
    limit: i64,
) -> Result<Vec<SyncEvent>> {
    anyhow::ensure!(after_lamport >= 0, "sync cursor must be nonnegative");
    db::list_sync_events(db, project, after_lamport, limit).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_rejects_invalid_identifiers_but_preserves_freeform_metadata() {
        use serde_json::json;
        for value in [json!("1"), json!(-1), json!(0), json!(null)] {
            assert!(
                SyncPayload::from_body("node", "feedback", json!({"memory_id":value})).is_err()
            );
        }
        assert!(SyncPayload::from_body(" ", "feedback", json!({})).is_err());
        assert!(SyncPayload::from_body("node", "", json!({})).is_err());
        let valid =
            SyncPayload::from_body("node", "custom", json!({"edge_id":1,"other":[1,2]})).unwrap();
        assert_eq!(valid.edge_id, Some(1));
        assert_eq!(valid.body["other"], json!([1, 2]));
    }

    #[tokio::test]
    async fn importing_same_event_is_idempotent() -> anyhow::Result<()> {
        let db_path = std::env::temp_dir().join(format!("ironmem-sync-test-{}.db", Uuid::new_v4()));
        let db_path_string = db_path.to_string_lossy().to_string();
        let db = Database::new(&db_path_string).await?;
        db.migrate().await?;
        let payload = SyncPayload {
            kind: "feedback".into(),
            memory_id: Some(1),
            edge_id: None,
            body: serde_json::json!({"signal":"used"}),
        };
        let published = publish(&db, "node-a", Some("/p"), "feedback", &payload).await?;
        let events = export_events(&db, Some("/p"), 0, 10).await?;
        assert_eq!(events.len(), 1);
        assert_eq!(import_events(&db, &events).await?, 0);
        assert!(published.inserted);
        let _ = std::fs::remove_file(db_path_string);
        Ok(())
    }
}
