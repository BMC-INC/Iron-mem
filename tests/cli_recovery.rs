//! Exercise the actual command boundary without touching an operator's database.
use std::process::Command;

#[test]
fn snapshot_sync_and_report_round_trip() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let settings = dir.join("settings.json");
    std::fs::write(
        &settings,
        serde_json::json!({
            "db_path":dir.join("fixture.db"), "embedding":{"provider":"none"},
            "compression":{"mode":"local"}, "auto_dream":{"enabled":false}
        })
        .to_string(),
    )
    .unwrap();
    let run = |args: &[&str], success: bool| {
        let output = Command::new(env!("CARGO_BIN_EXE_ironmem"))
            .current_dir(dir)
            .env_remove("DATABASE_URL")
            .env("HOME", dir)
            .env("USERPROFILE", dir)
            .arg("--config")
            .arg(&settings)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            output.status.success(),
            success,
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    run(&["remember", "copper recovery record"], true);
    let create = run(&["snapshot", "create"], true);
    let id = create.split_whitespace().nth(2).unwrap();
    assert!(create.contains("memories=1"));
    assert!(run(&["snapshot", "list"], true).contains(id));
    run(&["snapshot", "export", id, "checkpoint.json"], true);
    assert!(dir.join("checkpoint.json").metadata().unwrap().len() > 0);
    run(
        &["snapshot", "import", "checkpoint.json", "--dry-run"],
        true,
    );
    std::fs::write(dir.join("broken.json"), b"{").unwrap();
    run(&["snapshot", "import", "broken.json", "--dry-run"], false);
    assert!(run(&["snapshot", "restore", id, "--dry-run"], true).contains("memories_in_snapshot=1"));
    assert!(run(&["search", "copper"], true).contains("copper recovery record"));
    assert!(run(
        &[
            "sync",
            "publish",
            "--node",
            "lab",
            "--op",
            "remember",
            "--payload",
            r#"{"memory_id":1,"marker":"bronze"}"#
        ],
        true
    )
    .contains("inserted=true"));
    assert!(run(&["sync", "export"], true).contains("bronze"));
    assert!(!run(&["sync", "export", "--after-lamport", "99999"], true).contains("bronze"));
    run(&["compliance-report", "--out", "report"], true);
    assert!(dir.join("report").read_dir().unwrap().count() >= 2);
    run(&["ledger-migrate", "--out", "ledger"], true);
    assert!(dir.join("ledger").read_dir().unwrap().next().is_some());
    for args in [
        &["graph-backfill", "--dry-run"][..],
        &["extraction-backfill", "--dry-run"],
        &["code-relink", "--dry-run"],
        &["ccr-convert"],
        &["gc"],
    ] {
        run(args, true);
    }
    run(&["snapshot", "delete", id], true);
    assert!(!run(&["snapshot", "list"], true).contains(id));
    run(&["snapshot", "restore", id, "--dry-run"], false);
    assert!(run(&["list"], true).contains("copper recovery record"));
}
