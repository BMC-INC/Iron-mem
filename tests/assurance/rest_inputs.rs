use super::*;
use serde_json::{json, Value};

async fn request(app: &Router, uri: &str, body: Value) -> Value {
    let method = if body.is_null() { "GET" } else { "POST" };
    let req = HttpRequest::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK, "{uri}");
    response_json(response).await
}

#[tokio::test]
async fn rest_input_matrix() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Database::new(dir.path().join("rest.db").to_str().unwrap())
        .await
        .unwrap();
    db.migrate().await.unwrap();
    let app = router(AppState {
        db,
        config: Config::default(),
        embedder: None,
        store: Arc::new(crate::vectorstore::BruteForceStore),
    });
    let start = request(&app, "/session/start", json!({"project":"matrix"})).await;
    assert!(start["session_id"].is_string());
    let event = request(
        &app,
        "/event",
        json!({"project":"matrix","session_id":start["session_id"],
        "tool":"fixture","input":"test","output":"cobalt"}),
    )
    .await;
    assert!(event["id"].is_number());
    let saved = request(
        &app,
        "/remember",
        json!({"project":"matrix","text":"cobalt fixture",
        "scope":"project","kind":"preference","tags":"fixture","namespace":"local",
        "source_type":"user_input","trust_tier":"high","writer_identity":"rest",
        "classification":"internal","consent_state":"granted","residency":"us-east-1",
        "retention_policy_id":"fixture","expires_at":4102444800_i64,"legal_hold":false,
        "source_ref":"fixture:rest"}),
    )
    .await;
    let id = saved["memory_id"].as_i64().unwrap();
    assert_eq!(saved["namespace"], "local");
    let feedback = request(
        &app,
        "/feedback",
        json!({"memory_id":id,"project":"matrix",
        "signal":"helpful","weight":0.5,"detail":"fixture"}),
    )
    .await;
    assert!(feedback["id"].is_number());
    let memories = request(
        &app,
        "/api/memories?project=matrix&query=cobalt&limit=1&namespace=local",
        Value::Null,
    )
    .await;
    assert!(memories.to_string().contains("cobalt fixture"));
    let hidden = request(
        &app,
        "/api/memories?project=matrix&query=cobalt&limit=1&namespace=other",
        Value::Null,
    )
    .await;
    assert!(!hidden.to_string().contains("cobalt fixture"));
    for uri in [
        "/context?project=matrix&query=cobalt&namespace=local&rerank=off&pool=5&limit=1",
        "/skim?project=matrix&global=false&namespace=local&limit=1",
        "/graph?entity=cobalt&project=matrix&history=true&at=2026-01-01&limit=1",
        "/api/graph/window?project=matrix&query=cobalt&history=false&at=2026-01-01&limit=1",
        "/api/projects?limit=2",
        "/api/sessions?project=matrix&limit=2",
        "/corrections?project=matrix&limit=1",
        "/snapshots?limit=1",
        "/sync/events?project=matrix&after_lamport=0&limit=1",
        &format!("/api/memories/{id}/evidence?namespace=local"),
        &format!("/memory/{id}/influence?namespace=local"),
    ] {
        let result = request(&app, uri, Value::Null).await;
        assert!(result.is_object() || result.is_array(), "{uri}");
    }
    for uri in ["/dream", "/reflect"] {
        let result = request(
            &app,
            uri,
            json!({"project":"matrix","dry_run":true,"apply":false,"limit":3}),
        )
        .await;
        assert!(result.is_object());
    }
    for body in [
        json!({"limit":-1}),
        json!({"limit":0}),
        json!({"limit":10001}),
        json!({"limit":1.5}),
    ] {
        let req = HttpRequest::builder()
            .method("POST")
            .uri("/reflect")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        assert_eq!(
            app.clone().oneshot(req).await.unwrap().status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    assert!(request(&app, "/api/projects?limit=10000", Value::Null)
        .await
        .is_array());
    for uri in [
        "/context?project=matrix&limit=-1",
        "/context?project=matrix&pool=10001",
        "/context?project=matrix&pool=0",
        "/skim?limit=18446744073709551615",
        "/api/memories?limit=0",
        "/api/sessions?limit=-1",
        "/graph?entity=x&limit=10001",
        "/snapshots?limit=10001",
        "/context?project=matrix&limit=bad",
        "/graph?entity=x&at=bad",
        "/api/projects?limit=1.5",
    ] {
        let req = HttpRequest::builder().uri(uri).body(Body::empty()).unwrap();
        assert!(
            app.clone()
                .oneshot(req)
                .await
                .unwrap()
                .status()
                .is_client_error(),
            "{uri}"
        );
    }
}

#[tokio::test]
async fn bad_remember_requests_never_write() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Database::new(dir.path().join("governance.db").to_str().unwrap())
        .await
        .unwrap();
    db.migrate().await.unwrap();
    let app = router(AppState {
        db: db.clone(),
        config: Config::default(),
        embedder: None,
        store: Arc::new(crate::vectorstore::BruteForceStore),
    });
    for key in [
        "source_type",
        "trust_tier",
        "classification",
        "consent_state",
        "kind",
        "scope",
        "clasification",
    ] {
        let mut body = json!({"project":"test","text":"test"});
        body[key] = json!("unknown");
        let req = HttpRequest::builder()
            .method("POST")
            .uri("/remember")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        assert!(
            app.clone()
                .oneshot(req)
                .await
                .unwrap()
                .status()
                .is_client_error(),
            "{key}"
        );
    }
    for path in [
        "/context?project=test&rerank=wrong",
        "/skim?project=test&global=maybe",
    ] {
        let req = HttpRequest::builder()
            .uri(path)
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(req).await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
    }
    let count: i64 = crate::sqlx::query_scalar("SELECT COUNT(*) FROM memories")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
    db.pool.close().await;
}
