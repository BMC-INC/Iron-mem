//! Verify persisted behavior across independent CLI processes.
use std::process::Command;

#[test]
fn governed_cli_lifecycle_and_namespace_isolation() {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("settings.json");
    std::fs::write(
        &settings,
        serde_json::json!({
            "db_path": dir.path().join("local.db"),
            "embedding": {"provider":"none"}
        })
        .to_string(),
    )
    .unwrap();
    let run = |args: &[&str], expected: bool| {
        let result = Command::new(env!("CARGO_BIN_EXE_ironmem"))
            .current_dir(dir.path())
            .env_remove("DATABASE_URL")
            .env("HOME", dir.path())
            .env("USERPROFILE", dir.path())
            .arg("--config")
            .arg(&settings)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            result.status.success(),
            expected,
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap()
    };
    run(&["remember", "   "], false);
    let saved = run(
        &[
            "remember",
            "cobalt fixture",
            "--tags",
            "integration",
            "--kind",
            "preference",
            "--writer",
            "test",
            "--source-ref",
            "local:test",
        ],
        true,
    );
    let id = saved
        .split("id=")
        .nth(1)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap();
    for args in [
        &["search", "cobalt"][..],
        &["search-global", "cobalt"],
        &["list", "--limit", "1"],
    ] {
        assert!(run(args, true).contains("cobalt"), "{args:?}");
        let mut scoped = args.to_vec();
        scoped.extend(["--namespace", "other"]);
        assert!(!run(&scoped, true).contains("cobalt fixture"));
    }
    for args in [
        &["projects"][..],
        &["sessions"],
        &["profile"],
        &["corrections", "--all"],
        &["graph", "cobalt", "--history", "--at", "2026-01-01"],
        &["reconcile", "--dry-run"],
        &["sweep", "--dry-run"],
        &["dream", "--dry-run"],
        &["reflect", "--list"],
        &["snapshot", "list"],
        &["influence", "get", id],
        &["access-stats", id],
        &["lineage", id],
        &["extraction-status"],
    ] {
        run(args, true);
    }
    assert!(run(&["forget", id, "--reason", "fixture cleanup"], true).contains("Forgot memory"));
    assert!(!run(&["list"], true).contains("cobalt"));
    assert!(run(&["forget", id], true).contains("No memory found"));
}
