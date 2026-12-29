"""Run complete command workflows in a disposable home, with no API credentials."""
import json
import os
from pathlib import Path
import signal
import socket
import sqlite3
import time
import urllib.error
import urllib.request
import subprocess
import sys
import tempfile


def exercise(binary, root):
    db = root / "fixture.db"
    config = root / "settings.json"
    # Keep the relative filename in settings and all values in a separate file.
    filename = "credentials.json"
    private_file = root / filename
    with os.fdopen(os.open(private_file, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w") as f:
        json.dump({"auth_token": "isolated-fixture-token"}, f)
    key = root / "key"
    with os.fdopen(os.open(key, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as f:
        f.write(os.urandom(32))
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    config.write_text(json.dumps({
        "db_path": str(db), "mcp_sse_port": port, "credentials_file": filename,
        "embedding": {"provider": "none"}, "compression": {"mode": "local"},
        "auto_dream": {"enabled": False}, "rerank": {"enabled": False},
        "observer": {"enabled": False},
        "influence": {"confirmation_key_file": str(key)},
    }))
    assert "isolated-fixture-token" not in config.read_text()
    env = {k: os.environ[k] for k in ("PATH", "LLVM_PROFILE_FILE", "TMPDIR") if k in os.environ}
    env.update(HOME=str(root), USERPROFILE=str(root), XDG_CONFIG_HOME=str(root))
    project = root / "project"
    project.mkdir()
    (project / ".git").mkdir()

    def run(*args, fails=False, extra=None):
        p = subprocess.run([binary, "--config", config, *args], cwd=project,
                           env={**env, **(extra or {})}, input="", capture_output=True, text=True, timeout=60)
        assert "isolated-fixture-token" not in p.stdout + p.stderr
        assert (p.returncode != 0) == fails, (args, p.stdout, p.stderr)
        return p.stdout

    assert json.loads(run("config"))["credentials_file"] == filename
    private_file.chmod(0o644)
    run("config", fails=True)
    private_file.chmod(0o600)
    strict = {"IRONMEM_INFLUENCE_ENABLED": "yes", "IRONMEM_INFLUENCE_MODE": "strict",
              "IRONMEM_INFLUENCE_REQUIRE_PURPOSE": "false", "IRONMEM_INFLUENCE_RECORD_DENIALS": "1",
              "IRONMEM_INFLUENCE_FAIL_CLOSED": "true"}
    policy = json.loads(run("config", extra=strict))["influence"]
    assert policy["require_purpose"] and policy["require_trusted_attestation"]
    run("config", extra={"IRONMEM_INFLUENCE_MODE": "unknown"}, fails=True)
    run("config", extra={"IRONMEM_INFLUENCE_ENABLED": "maybe"}, fails=True)
    for color in ("amber", "violet", "indigo"):
        run("remember", f"Copper project stores calibration logs in the {color} container")
    assert "amber" in run("search-global", "calibration")
    assert "project" in run("projects")
    run("inject")
    assert "calibration" in (project / "IRONMEM.md").read_text()
    # Three different colors are alternatives. Only the repeated statement qualifies.
    assert "proposals=0" in run("reflect", "--dry-run")
    run("remember", "Copper project stores calibration logs in the amber container")
    assert "proposals=1" in run("reflect", "--dry-run")
    assert "applied=1" in run("reflect", "--apply")
    proposal = run("reflect", "--list")
    assert "2 source(s)" in proposal and "amber" in proposal and "calibration" in proposal
    assert "violet" not in proposal and "indigo" not in proposal
    assert "applied=0" in run("reflect", "--apply")
    # Age the fixture to cross the scheduler's inactivity boundary.
    with sqlite3.connect(db) as conn:
        conn.execute("UPDATE memories SET created_at=1")
        conn.execute("UPDATE sessions SET started_at=1, ended_at=2")
    conn.close()
    assert "candidates=1" in run("sweep", "--dream-due", "--dry-run")
    assert "dreamed=1" in run("sweep", "--dream-due")
    assert "candidates=0" in run("sweep", "--dream-due")
    run("profile")
    assert "nothing to profile" in run("profile", "--refresh")
    run("embed", fails=True)
    assert "Aborted" in run("wipe")
    assert "calibration" in run("list")
    run("corrections")
    run("access-stats", "1")
    run("lineage", "1")
    run("feedback", "1", "--signal", "used")
    with sqlite3.connect(db) as conn:
        for session in ("session-a", "session-b"):
            conn.execute("INSERT INTO sessions (id, project, started_at) VALUES (?, ?, 1)",
                         (session, str(project)))
            conn.execute("""INSERT INTO observations
                (session_id, project, tool, input, output, created_at)
                VALUES (?, ?, 'shell', 'cargo test', ?, 2)""",
                (session, str(project), f"FACT: Copper keeps {session} receipts on disk.\n"
                 "PROCEDURE: Run cargo test before packaging the Copper project.\n"
                 "RELATION: Project:Copper | uses | Tool:Cargo"))
    conn.close()
    assert "session-a" in run("sessions")
    run("compress", "missing", fails=True)
    assert "Memory created" in run("compress", "session-a")
    run("sweep", "--min-observations", "1", "--dry-run")
    assert "compressed=1" in run("sweep", "--min-observations", "1")
    run("extraction-status")
    # Simulate archives created before extraction receipts existed.
    with sqlite3.connect(db) as conn:
        assert conn.execute("DELETE FROM extraction_receipts").rowcount == 2
    conn.close()
    run("extraction-backfill", "--dry-run")
    run("extraction-backfill")
    with sqlite3.connect(db) as conn:
        assert conn.execute("SELECT COUNT(*) FROM extraction_receipts WHERE status='complete'").fetchone()[0] == 2
    conn.close()
    run("extraction-backfill")
    assert "Cargo" in run("graph", "Project:Copper", "--history")
    run("graph-update", "1", "--source", "Project:Copper", "--relation", "uses",
        "--target", "Tool:Rust")
    assert "Rust" in run("graph", "Project:Copper", "--all")
    run("graph-delete", "1")
    run("reconcile", "--dry-run")
    conflict = json.loads(run("contradiction", "create", "--claim-key", "container",
                              "--members", "1", "2", "--project", project, "--reason", "color"))
    for action in ("prefer", "resolve"):
        version = str(conflict["version"])
        conflict = json.loads(run("contradiction", action, conflict["id"], "--memory", "1",
                                  "--expected-version", version, "--basis", "inspection"))
        assert conflict["preferred_memory_id"] == 1
        assert conflict["version"] == int(version) + 1
    assert json.loads(run("contradiction", "show", conflict["id"])) == conflict
    assert not json.loads(run("influence", "get", "3"))["explicit"]
    update = ["influence", "set", "3", "--expected-version", "1", "--reason", "review",
              "--state", "quarantined", "--max-risk", "low"]
    assert json.loads(run(*update))["explicit"]
    run(*update, fails=True)
    receipt = root / "receipt"
    confirm = ["influence", "confirm", "--request-id", "fixture", "--project", project,
               "--task-type", "coding", "--actor", "human", "--output", receipt]
    run(*confirm, "--ttl-seconds", "0", fails=True)
    assert not receipt.exists()
    run(*confirm)
    assert receipt.stat().st_size and receipt.stat().st_mode & 0o077 == 0
    checkpoint = run("snapshot", "create", "--incremental").split()[2]
    assert "ledger recorded" in run("forget", "3", "--reason", "retention period ended")
    assert "No memory found" in run("forget", "999999")
    run("wipe", "--force")
    assert "calibration" not in run("list")

    # Restore must not revive memories explicitly revoked after the checkpoint.
    restored = run("snapshot", "restore", checkpoint)
    assert "restored_memories=0," not in restored and checkpoint in restored
    assert "calibration" not in run("list", "--limit", "100")
    assert "No memories found" in run("search", "calibration")

    # A clean Ctrl-C also lets LLVM flush the long-lived workers' profiles.
    for args in (["serve"], ["scheduler", "run"]):
        log = root / "worker.log"
        with log.open("w") as stream:
            worker = subprocess.Popen([binary, "--config", config, *args], env=env,
                                      cwd=project, stdout=stream, stderr=stream)
            try:
                for _ in range(200):
                    assert worker.poll() is None, log.read_text()
                    if args[0] == "serve":
                        try:
                            urllib.request.build_opener(urllib.request.ProxyHandler({})).open(
                                f"http://127.0.0.1:{port}/mcp", timeout=1).close()
                            raise AssertionError("server accepted anonymous client")
                        except urllib.error.HTTPError as error:
                            assert error.code == 401
                            break
                        except urllib.error.URLError:
                            pass
                    elif "sleep-cycle dream:" in log.read_text():
                        break
                    time.sleep(0.1)
                else:
                    raise AssertionError(log.read_text())
                worker.send_signal(signal.SIGINT)
                assert worker.wait(timeout=10) == 0, log.read_text()
                assert "isolated-fixture-token" not in log.read_text()
            finally:
                if worker.poll() is None:
                    worker.kill()
                    worker.wait()

    run("remember", "I prefer amber calibration markers", "--scope", "user")
    assert "amber" in run("profile", "--refresh")
    data = root / "fixture.json"
    data.write_text(json.dumps([{
        "conversation": {"session_1": [{"speaker": "Lee", "text": "Copper uses Cargo.",
                                         "caption": "a copper box"}],
                         "session_1_date_time": "2026-06-01"},
        "qa": [{"category": n, "question": "What does Copper use?",
                "answer": "Cargo; Rust"} for n in range(1, 6)]
    }]))
    for mode in ("retrieval", "baseline"):
        out = root / mode
        args = ["bench", "locomo", "--data", data, "--out", out, "--dry-run",
                "--stratified-per-ability", "1"]
        if mode == "baseline":
            args.append("--full-context")
        run(*args)
        report = next(out.glob("*.jsonl"))
        results = [json.loads(line) for line in report.read_text().splitlines()]
        assert len(results) == 4 and all(row["correct"] is None for row in results)
        assert all("harness error" not in row["hypothesis"] for row in results)
        assert all((row["retrieved"] > 0) == (mode == "retrieval") for row in results)
        run(*args)
        run(*args, "--retrieve-k", "2", fails=True)
        run(*args, "--min-accuracy", "0.5", fails=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="offline-ironmem-") as directory:
        exercise(Path(sys.argv[1]).resolve(), Path(directory).resolve())
    print("Offline CLI workflows passed")
