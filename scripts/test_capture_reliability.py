"""Offline worktree attribution and CLI contract checks using synthetic notes."""
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile


def exercise(binary, root):
    env = dict(PATH=os.environ["PATH"], HOME=str(root), GIT_CONFIG_NOSYSTEM="1")
    cfg = root / "config.json"
    db = root / "test.db"
    cfg.write_text(json.dumps({"db_path": str(db), "embedding": {"provider": "none"}}))
    primary = root / "primary"
    other = root / "secondary"
    primary.mkdir()

    def git(*args):
        subprocess.run(["git", *args], env=env, cwd=primary, check=True, capture_output=True)

    git("init", "-q")
    git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
        "commit", "--allow-empty", "-m", "fixture")
    git("remote", "add", "origin", "git@github.com:example/fixture.git")
    git("worktree", "add", "-b", "experiment", str(other))

    def cli(*args, cwd=primary, text="", success=True, research=False):
        child = env.copy()
        if research:
            child["IRONMEM_INCLUDE_BENCHMARKS"] = "1"
        run = subprocess.run([binary, "--config", str(cfg), *args], cwd=cwd,
                             env=child, input=text, text=True, capture_output=True, timeout=60)
        assert (run.returncode == 0) == success, run.stderr
        return run.stdout

    cli("projects")
    cli("index-sources", "--apply")
    with sqlite3.connect(db) as conn:
        for path in (primary, other):
            note = "Decision: retain the qualification logs."
            cli("capture-note", "--event-id", "evt1", cwd=path, text=note)
            cli("capture-note", "--event-id", "evt1", cwd=path, text=note)
            cli("capture-note", "--event-id", "evt1", cwd=path, text="conflict", success=False)
        rows = [json.loads(r[0]) for r in conn.execute("SELECT input FROM observations ORDER BY id")]
        assert len(rows) == 2
        assert rows[0]["repository"] == rows[1]["repository"] == "example/fixture"
        assert rows[0]["git_common_dir"] == rows[1]["git_common_dir"]
        assert rows[0]["workspace"] != rows[1]["workspace"]
        assert rows[1]["branch"] == "experiment"
        assert all(r["commit"] == rows[0]["commit"] for r in rows)
        assert "git@" not in str(rows)
        health = json.loads(cli("doctor", "--json"))
        assert health["empty_sessions"] == health["source_index_gaps"] == 0
        assert "last_closed" in cli("doctor")
        # An old client could stop after publishing just the event.
        legacy_id = "note-" + hashlib.sha256((str(primary)+"\0legacy").encode()).hexdigest()
        conn.execute("INSERT INTO sessions VALUES (?,?,10,11,0)", (legacy_id, str(primary)))
        conn.execute("INSERT INTO observations(session_id,project,tool,input,created_at) "
                     "VALUES (?,?, 'ApprovedMemory', ?, 10)",
                     (legacy_id, str(primary), json.dumps({"message": "legacyfixture"})))
        conn.commit()
        recovered = cli("capture-note", "--event-id", "legacy", text="legacyfixture")
        assert recovered == cli("capture-note", "--event-id", "legacy", text="legacyfixture")
        assert conn.execute("SELECT count(*) FROM observations WHERE session_id=?", (legacy_id,)).fetchone() == (1,)
        assert conn.execute("SELECT count(*) FROM memories WHERE session_id=?", (legacy_id,)).fetchone() == (1,)
        assert "Observed" in cli("search-global", "legacyfixture")
        conn.execute("INSERT INTO memories(project,session_id,summary,tags,created_at) "
                     "VALUES('/benchmark/locomo/conv-26__session','fixture','zzfixture42','',1)")
        conn.commit()
        assert "No memories found" in cli("search-global", "zzfixture42")
        assert "Project: /benchmark/locomo/conv-26__session" in cli("search-global", "zzfixture42", research=True)
        assert json.loads(cli("doctor", "--json"))["benchmark_rows"] == 1
        # A matching summary cannot bypass consent via lexical fallback.
        conn.execute("UPDATE memory_meta SET consent_state='revoked' WHERE memory_id=?", (int(recovered),))
        conn.commit()
        assert "No memories found" in cli("search-global", "legacyfixture")
        assert not conn.execute("SELECT 1 FROM iron_source_link_v2 WHERE memory_id=?",
                                (int(recovered),)).fetchone()
        cli("index-sources", "--retire")
        assert not conn.execute("SELECT name FROM sqlite_master WHERE name LIKE 'iron_retire_%'").fetchall()
        assert conn.execute("PRAGMA integrity_check").fetchone() == ("ok",)
        original = cfg.read_text()
        for bad in ({}, {"db_path": "test.db"}, {"db_path": "sqlite://remote"}):
            cfg.write_text(json.dumps(bad))
            cli("doctor", "--json", success=False)
        cfg.write_text(original)
        if os.name != "nt":
            alias = root/"alias.db"
            alias.symlink_to(db)
            cfg.write_text(json.dumps({"db_path": str(alias)}))
            cli("index-sources", "--apply", success=False)
            cfg.write_text(original)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        exercise(Path(sys.argv[1]).resolve(), Path(folder).resolve())
