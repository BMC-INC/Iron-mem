use super::*;
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[tokio::test]
async fn mcp_input_inventory() {
    let (server, path) = test_server().await;
    let tools = IronMemServer::build_tool_list();
    let mut covered = BTreeSet::new();
    let mut called = BTreeSet::new();
    let project = "/fixture/input-matrix";
    let purpose = json!({"request_id":"matrix", "namespace":"local", "project":project,
        "task_type":"review","action_risk":"none"});
    let session = db::create_session(&server.db, project).await.unwrap();
    let mut memory = Value::Null;
    for (name, args, key) in [
        (
            "remember",
            json!({"project":project,"text":"cobalt input matrix","scope":"project",
            "kind":"preference","tags":"matrix","event_at":"2026-01-01","namespace":"local",
            "source_type":"user_input","trust_tier":"high","writer_identity":"fixture",
            "classification":"internal","consent_state":"granted","residency":"us-east-1",
            "retention_policy_id":"test","expires_at":4102444800_i64,"legal_hold":false,
            "source_ref":"fixture:matrix"}),
            "memory_id",
        ),
        ("session_start", json!({"project":project}), "session_id"),
        (
            "record_event",
            json!({"project":project,"session_id":session,"tool":"probe",
            "input":"α","output":"ok"}),
            "id",
        ),
        (
            "list_sessions",
            json!({"project":project,"limit":2}),
            "sessions",
        ),
        ("list_projects", json!({"limit":2}), "projects"),
        (
            "list_memories",
            json!({"project":project,"namespace":"local","limit":1,
            "max_summary_bytes":128,"purpose":purpose}),
            "memories",
        ),
        (
            "search_memories",
            json!({"project":project,"namespace":"local","limit":1,
            "max_summary_bytes":128,"purpose":purpose,"query":"cobalt","semantic":false}),
            "memories",
        ),
        (
            "search_global",
            json!({"namespace":"local","limit":1,
            "max_summary_bytes":128,"query":"cobalt","semantic":false}),
            "memories",
        ),
        (
            "get_context",
            json!({"project":project,"namespace":"local","limit":1,
            "query":"cobalt","purpose":purpose}),
            "evidence_chains",
        ),
        (
            "memory_skim",
            json!({"project":project,"namespace":"local","limit":1,
            "global":false,"purpose":purpose}),
            "chunks",
        ),
        (
            "memory_graph",
            json!({"project":project,"entity":"cobalt","limit":1,
            "include_superseded":true,"at_time":"2026-01-01"}),
            "edges",
        ),
        (
            "reconcile_memory_graph",
            json!({"project":project,"dry_run":true}),
            "report",
        ),
        (
            "dream_memory",
            json!({"project":project,"dry_run":true,"apply":false,"limit":3}),
            "report",
        ),
        (
            "list_corrections",
            json!({"project":project,"limit":1}),
            "corrections",
        ),
        (
            "wipe_project",
            json!({"project":project,"confirm":false}),
            "would_wipe",
        ),
    ] {
        let tool = tools.iter().find(|t| t.name == name).unwrap();
        let request = serde_json::from_value(json!({"name":name,"arguments":args})).unwrap();
        let CallToolResponse::Complete(response) = server.dispatch_tool(request).await.unwrap()
        else {
            panic!("incomplete {name}")
        };
        let text = result_text(&response);
        assert_ne!(response.is_error, Some(true), "{name}: {text}");
        let body: Value = serde_json::from_str(&text).unwrap();
        assert!(!body[key].is_null(), "{name}: {text}");
        match name {
            "remember" => memory = body[key].clone(),
            "search_memories" | "list_memories" | "search_global" => {
                assert_eq!(body[key][0]["id"], memory, "{name}");
            }
            "wipe_project" => {
                assert_eq!(body["wiped"], 0);
                assert_eq!(body[key], 1);
            }
            _ => {}
        }
        called.insert(name);
        for field in args.as_object().unwrap().keys() {
            assert!(
                tool.input_schema["properties"].get(field).is_some(),
                "{name}.{field}"
            );
            covered.insert((name, field.clone()));
        }
    }
    for invalid in [
        json!(-1),
        json!(0),
        json!(10_001),
        json!(u64::MAX),
        json!(1.5),
        json!("2"),
        json!(null),
        json!(true),
    ] {
        let request =
            serde_json::from_value(json!({"name":"list_projects","arguments":{"limit":invalid}}))
                .unwrap();
        let error = server.dispatch_tool(request).await.unwrap_err();
        assert!(error.message.contains("limit must be"), "{invalid}");
    }
    for valid in [1, 10_000] {
        let request =
            serde_json::from_value(json!({"name":"list_projects","arguments":{"limit":valid}}))
                .unwrap();
        assert!(server.dispatch_tool(request).await.is_ok());
    }
    let total: usize = tools
        .iter()
        .map(|t| t.input_schema["properties"].as_object().unwrap().len())
        .sum();
    println!(
        "MCP dispatch: {}/{} tools, {}/{} top-level fields",
        called.len(),
        tools.len(),
        covered.len(),
        total
    );
    assert!(called.len() * 2 > tools.len() && covered.len() * 2 > total);
    close_and_remove_test_db(server, &path).await;
}

#[tokio::test]
async fn rejects_malformed_fields_before_tool_execution() {
    let (server, path) = test_server().await;
    let project = "validation-fixture";
    for (name, args) in [
        (
            "remember",
            json!({"project":project, "text":"fixture", "source_type":"typo"}),
        ),
        (
            "remember",
            json!({"project":project, "text":"fixture", "trust_tier":"typo"}),
        ),
        (
            "remember",
            json!({"project":project, "text":"fixture", "classification":"typo"}),
        ),
        (
            "remember",
            json!({"project":project, "text":"fixture", "consent_state":"typo"}),
        ),
        (
            "remember",
            json!({"project":project, "text":"fixture", "scope":"typo"}),
        ),
        (
            "remember",
            json!({"project":project, "text":"fixture", "kind":"typo"}),
        ),
        (
            "remember",
            json!({"project":project, "text":"fixture", "classification":false}),
        ),
        (
            "remember",
            json!({"project":project, "text":"fixture", "legal_hold":"false"}),
        ),
        ("wipe_project", json!({"project":project, "confirm":17})),
        ("wipe_project", json!({"project":project, "confrim":false})),
        ("dream_memory", json!({"project":project, "dry_run":0})),
        (
            "list_memories",
            json!({"project":project, "max_summary_bytes":1.0}),
        ),
        (
            "memory_diagnose",
            json!({"request":{"namespace":"local","project":project,"query":"x","budget_bytes":1999}}),
        ),
    ] {
        let request = serde_json::from_value(json!({"name":name,"arguments":args})).unwrap();
        let err = server.dispatch_tool(request).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS, "{name}");
    }
    let stored: i64 = crate::sqlx::query_scalar("SELECT COUNT(*) FROM memories")
        .fetch_one(&server.db.pool)
        .await
        .unwrap();
    assert_eq!(stored, 0);
    close_and_remove_test_db(server, &path).await;
}
