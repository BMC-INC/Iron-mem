"""Exercise real note storage and reversible originals, in a disposable home."""
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
from ironmem_experience import Session, encode


def exercise(binary, root):
    path = root/"test.db"
    cfg = root/"cfg.json"
    cfg.write_text(json.dumps({"db_path": str(path), "embedding": {"provider": "none"}}))
    project = root/"one"
    other = root/"two"
    project.mkdir()
    other.mkdir()

    def cli(*args, text="", cwd=project):
        return subprocess.run([binary, "--config", cfg, *args], cwd=cwd, text=True,
                              env=dict(PATH=os.environ["PATH"], HOME=str(root)),
                              input=text, check=True, capture_output=True).stdout

    cli("projects")
    db = sqlite3.connect(path)
    evidence = []

    def log(subject, claim, start, kind, cwd=project, **kw):
        text = f"{subject} bench-A {claim}"
        mid = int(cli("capture-note", "--event-id", str(start), text=text, cwd=cwd))
        sha = db.execute("SELECT session_blob FROM memory_meta WHERE memory_id=?", (mid,)).fetchone()[0]
        evidence.append(dict(id=mid, project=str(cwd), subject=subject, condition="bench-A",
                             claim=claim, kind=kind, confidence=0.9, hash=sha, **{"from": start}, **kw))
        return mid

    a = log("FS-23C", "5 ms", 10, "estimate")
    b = log("FS-23C", "9 ms", 15, "correction", supersedes=a)
    log("FS-23D", "blocked", 17, "negative", cwd=other, requires=[b])
    log("FS-23X", "separate", 18, "verified")
    log("FS-23X", "alternate", 20, "measured")
    for budget in (16, 32, 64, 128):
        cache = Session([str(project), str(other)], budget)

        def read(subject, at=22):
            data = cache.export(db, evidence, subject, at, [b])
            assert len(encode(data)) <= cache.limit and not data["execution_authorized"]
            return data

        assert read("FS-23C", 12)["evidence"][0]["id"] == a
        assert read("FS-23C")["evidence"][0]["id"] == b
        assert read("FS-23D")["evidence"][0]["kind"] == "negative"
        assert not read("FS-23")["evidence"]
        assert read("FS-23X")["requires_review"]
        cache.reset()
        assert not cache.heat
        cache.limit = 145
        assert not read("FS-23C")["evidence"]
    cache = Session([str(project), str(other)], 16)
    assert read("FS-23D")["evidence"]
    db.execute("UPDATE memory_meta SET consent_state='revoked' WHERE memory_id=?", (b,))
    db.commit()
    assert not read("FS-23D")["evidence"] and not read("FS-23C")["evidence"]
    db.close()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        exercise(Path(sys.argv[1]).resolve(), Path(folder).resolve())
