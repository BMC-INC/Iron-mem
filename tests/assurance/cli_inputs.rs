// Included by the binary's test module so we exercise the actual derived parser.
use super::Cli;
use clap::{Command, CommandFactory, Parser};

#[test]
fn cli_input_inventory() {
    fn exercise(cmd: &Command, path: Vec<String>, counts: &mut [usize; 2]) {
        if cmd.has_subcommands() {
            for child in cmd.get_subcommands().filter(|c| c.get_name() != "help") {
                let mut next = path.clone();
                next.push(child.get_name().into());
                exercise(child, next, counts);
            }
            return;
        }
        let mut args = path.clone();
        let mut fields = Vec::new();
        for field in cmd.get_arguments() {
            if matches!(field.get_id().as_str(), "help" | "version" | "config") {
                continue;
            }
            fields.push(field.get_id().as_str());
            if let Some(long) = field.get_long() {
                let min = field.get_num_args().unwrap().min_values();
                if min > 1 {
                    args.push(format!("--{long}"));
                    args.extend((1..=min).map(|i| i.to_string()));
                    continue;
                }
                let mut flag = format!("--{long}");
                if field.get_action().takes_values() {
                    flag.push_str(if field.is_require_equals_set() {
                        "=false"
                    } else {
                        "=7"
                    });
                }
                args.push(flag);
            } else {
                args.push("7".into());
            }
        }
        if cmd.get_name() == "index-sources" {
            assert!(Cli::try_parse_from(&args).is_err());
            let mut retire = path.clone();
            retire.push("--retire".into());
            assert!(Cli::try_parse_from(retire).is_ok());
            args.retain(|a| a != "--retire");
        }
        let parsed = Cli::try_parse_from(&args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
        assert_eq!(parsed.config.unwrap(), std::path::Path::new("fixture.json"));
        // Prevent misspellings from silently falling through to defaults.
        args.push("--ironmem-unknown-option".into());
        assert!(Cli::try_parse_from(&args).is_err());
        counts[0] += 1;
        counts[1] += fields.len();
        println!("{}: {}", path.join(" "), fields.join(", "));
    }
    let mut root = Cli::command();
    root.build();
    let mut counts = [0, 1]; // global --config counted once
    exercise(
        &root,
        vec!["ironmem".into(), "--config=fixture.json".into()],
        &mut counts,
    );
    println!(
        "CLI parser: {} leaf commands, {} fields",
        counts[0], counts[1]
    );
    assert!(counts[0] >= 40 && counts[1] >= 100);
    for invalid in ["NaN", "1.2", "9223372036854775808"] {
        assert!(Cli::try_parse_from(["ironmem", "search", "needle", "--limit", invalid]).is_err());
    }
}

// Keep process-global settings and credentials out of this worker. In particular,
// DATABASE_URL must never redirect a test to the operator's database.
#[tokio::test]
async fn isolated_worker_retrieves_without_cloud_credentials() -> anyhow::Result<()> {
    use serde_json::{json, Value};
    use std::time::Duration;
    if std::env::var_os("IRONMEM_WORKER_FIXTURE").is_none() {
        let dir = tempfile::tempdir()?;
        let mut cmd = std::process::Command::new(std::env::current_exe()?);
        cmd.env_clear().current_dir(dir.path());
        for key in [
            "PATH",
            "SystemRoot",
            "TMP",
            "TEMP",
            "TMPDIR",
            "LLVM_PROFILE_FILE",
            "ASAN_OPTIONS",
            "DYLD_INSERT_LIBRARIES",
            "LD_LIBRARY_PATH",
            "DYLD_LIBRARY_PATH",
        ] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        let status = cmd
            .env("HOME", dir.path())
            .env("USERPROFILE", dir.path())
            .env("IRONMEM_WORKER_FIXTURE", "1")
            .args([
                "--exact",
                "cli_inputs::isolated_worker_retrieves_without_cloud_credentials",
                "--nocapture",
            ])
            .status()?;
        assert!(status.success());
        return Ok(());
    }
    anyhow::ensure!(std::env::var_os("DATABASE_URL").is_none());
    let dir = tempfile::tempdir()?;
    let db = dir.path().join("worker.db");
    let model_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let model_addr = model_listener.local_addr()?;
    let model = axum::Router::new().route(
        "/api/embed",
        axum::routing::post(|axum::Json(body): axum::Json<Value>| async move {
            let rows: Vec<_> = body["input"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| {
                    if s.as_str().unwrap().contains("cobalt") {
                        [1, 0, 0, 0]
                    } else {
                        [0, 1, 0, 0]
                    }
                })
                .collect();
            axum::Json(json!({"embeddings": rows}))
        }),
    );
    let mock = tokio::spawn(async move { axum::serve(model_listener, model).await });
    let port = std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .port();
    let cfg: crate::config::Config = serde_json::from_value(json!({
        "db_path":db, "port":port, "auto_dream":{"enabled":true},
        "compression":{"mode":"local"},"multi_hop":{"enabled":true,"max_hops":2},
        "embedding":{"provider":"ollama","model":"offline-fixture","ollama_url":format!("http://{model_addr}")}
    }))?;
    let server = tokio::spawn(super::run_server(cfg.clone(), None));
    let base = format!("http://127.0.0.1:{port}");
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()?;
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            assert!(!server.is_finished());
            if let Ok(res) = client.get(format!("{base}/status")).send().await {
                let state: Value = res.error_for_status()?.json().await?;
                assert_eq!(state["db_path"], json!(db));
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        anyhow::Ok(())
    })
    .await??;
    for text in [
        "cobalt before migration",
        "cobalt after migration",
        "orange survey",
    ] {
        let saved: Value = client
            .post(format!("{base}/remember"))
            .json(&json!({"project":"lab","text":text,"kind":"fact"}))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert!(saved["memory_id"].is_number());
    }
    super::run_embed(&cfg, Some("lab"), false, true).await?;
    super::run_embed(&cfg, None, true, false).await?;
    for (namespace, rerank) in [("local", true), ("local", false), ("separate", true)] {
        let response: Value = client
            .post(format!("{base}/context/evaluate"))
            .json(
                &json!({"project":"lab","query":"cobalt after migration","rerank":rerank,
              "namespace":namespace,"limit":2,"pool":5,"purpose":{"project":"lab",
              "request_id":uuid::Uuid::new_v4().to_string(),"namespace":namespace,
              "task_type":"coding","action_risk":"low"}}),
            )
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(
            response.to_string().contains("cobalt"),
            namespace == "local",
            "{response}"
        );
    }
    server.abort();
    mock.abort();
    Ok(())
}

#[test]
fn bounded_cli_limits() {
    use clap::Parser;
    for cmd in ["projects", "sessions", "search"] {
        for limit in ["0", "10001", "-1", "nan"] {
            let mut args = vec!["ironmem", cmd];
            if cmd == "search" {
                args.push("fixture");
            }
            let flag = format!("--limit={limit}");
            args.push(&flag);
            assert!(Cli::try_parse_from(args).is_err());
        }
    }
    for limit in ["1", "10000"] {
        assert!(Cli::try_parse_from(["ironmem", "projects", "--limit", limit]).is_ok());
    }
}
