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
    d = log("FS-23D", "blocked", 17, "negative", cwd=other, requires=[b])
    x = log("FS-23X", "separate", 18, "verified")
    y = log("FS-23X", "alternate", 20, "measured")
    log("dependent", "sensitive", 21, "verified", requires=[x])
    log("test", "checked", 22, "verified", requires=[d])
    log("test", "tentative", 23, "estimate", reliability=0.3)
    for budget in (16, 32, 64, 128):
        cache = Session([str(project), str(other)], budget)

        def read(subject, at=22):
            data = cache.export(db, evidence, subject, at, [b])
            assert len(encode(data)) <= cache.limit and not data["execution_authorized"]
            return data

        assert read("FS-23C", 12)["evidence"][0]["id"] == a
        assert read("FS-23C")["evidence"][0]["id"] == b
        chain = read("FS-23D")["evidence"]
        assert [i["id"] for i in chain] == [b, d] and chain[-1]["kind"] == "negative"
        assert not cache.export(db, evidence, "FS-23D", 22, context_bytes=440)["evidence"]
        assert not read("dependent")["evidence"] and read("dependent")["requires_review"]
        assert len(read("test")["evidence"]) == 3
        assert not read("test", 19)["evidence"]
        assert not read("FS-23")["evidence"]
        assert read("FS-23X")["requires_review"]
        cache.adapt([x], [y])
        assert read("FS-23X")["evidence"][0]["id"] == x
        assert cache.heat[x] > 0 and cache.heat[y] < 0
        assert len(cache.recent) <= 16
        for _ in range(10):
            read("FS-23C")
        assert not cache.heat
        assert read("FS-23X")["evidence"][0]["id"] == y
        for invalid in (evidence[::-1], evidence[:-1], [dict(evidence[0], claim="altered"), *evidence[1:]]):
            try:
                cache.export(db, invalid, "test", 23)
            except ValueError:
                pass
            else:
                raise AssertionError("rewritten session history")
        cache.reset()
        assert not cache.heat
        assert not cache.export(db, evidence, "FS-23C", 22, context_bytes=145)["evidence"]
    cache = Session([str(project), str(other)], 16)
    assert read("FS-23D")["evidence"]
    manifest = root/"evidence.json"
    manifest.write_text(json.dumps(evidence))
    turns = [{"subject": "FS-23X"}, {"subject": "FS-23X", "useful": [x]},
             {"reset": True}, {"subject": "FS-23X"}]
    process = subprocess.run([sys.executable, Path(__file__).with_name("ironmem_experience.py"),
                              "--copy", path, "--manifest", manifest, "--turns", "--context-bytes", "2048",
                              "--approved-project", project, "--approved-project", other],
                             text=True, capture_output=True, check=True,
                             input="\n".join(map(json.dumps, turns)))
    results = [json.loads(line) for line in process.stdout.splitlines()]
    assert [results[n]["evidence"][0]["id"] for n in (0, 1, 3)] == [y, x, y]
    assert results[2] == {"reset": True}
    db.execute("UPDATE memory_meta SET consent_state='revoked' WHERE memory_id=?", (b,))
    db.commit()
    assert not read("FS-23D")["evidence"] and not read("FS-23C")["evidence"]
    assert not read("test")["evidence"]
    db.close()


def pressure():
    # Exercise eviction without creating thousands of synthetic database rows.
    from unittest.mock import patch
    db = sqlite3.connect(":memory:")
    try:
        records = [dict(id=i, subject="stress", claim="界" * 500, condition=f"run{i}",
                        project="p", kind="measured", hash=f"{i:064x}", confidence=1,
                        **{"from": i}) for i in range(1, 401)]
        def note(_, project, mid, expected):
            return f"stress run{mid} " + "界" * 500
        with patch("ironmem_experience.eligible", note):
            for mib in (16, 32, 64, 128):
                session = Session(["p"], mib)
                for i in range(10):
                    packet = session.export(db, records, "stress", 500, [i+1], context_bytes=7000)
                    assert len(encode(packet)) <= 7000 and packet["requires_review"]
                    assert packet["evidence"][0]["id"] == i+1
                    assert len(packet["evidence"]) == 2 and len(session.recent) <= 16
                    session.adapt([i+1])
                session.reset()
                assert not session.previous and not session.pins and not session.recent
    finally:
        db.close()


if __name__ == "__main__":
    pressure()
    with tempfile.TemporaryDirectory() as folder:
        exercise(Path(sys.argv[1]).resolve(), Path(folder).resolve())
