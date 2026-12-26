"""One-shot local context selection from reviewed, source-pinned research.

Only IDs from the same IronMem namespace are candidates. A session remembers
priorities, never raw context or a previous authorization decision.
"""
import argparse
from collections import Counter
from compression import zstd
import hashlib
import json
from pathlib import Path
import re
import sqlite3
import time

KINDS = {"hypothesis", "estimate", "measured", "simulated", "negative", "verified", "correction"}


def encode(value):
    return json.dumps(value, separators=(",", ":"), allow_nan=False).encode()


def require(condition):
    if not condition:
        raise ValueError("invalid research manifest or scope")


def eligible(db, project, mid, expected):
    # Restrict to explicit local notes. Hosted, policy-bound, ambiguous and
    # derived evidence must go through the appropriate IronMem client.
    row = db.execute("""
        SELECT mm.session_blob,b.data,b.orig_len,b.codec,b.dict_hash
        FROM memories m JOIN memory_meta mm ON mm.memory_id=m.rowid
        JOIN blobs b ON b.hash=mm.session_blob
        WHERE m.rowid=? AND m.project=? AND m.tags='approved-note'
          AND mm.namespace='local' AND mm.kind='session' AND mm.scope='project'
          AND mm.classification IN ('internal','public')
          AND (mm.consent_state IS NULL OR mm.consent_state='granted')
          AND mm.tombstoned_at IS NULL AND mm.parent_memory_id IS NULL
          AND mm.retention_policy_id IS NULL AND mm.residency IS NULL
          AND (mm.expires_at IS NULL OR mm.expires_at>unixepoch())
          AND NOT EXISTS(SELECT 1 FROM memory_influence_policy WHERE memory_id=m.rowid)
          AND NOT EXISTS(SELECT 1 FROM memory_edges WHERE memory_id=m.rowid AND superseded_by IS NOT NULL)
          AND NOT EXISTS(SELECT 1 FROM assertion_events WHERE memory_id=m.rowid)
          AND NOT EXISTS(SELECT 1 FROM contradiction_members WHERE memory_id=m.rowid)
          AND b.orig_len BETWEEN 1 AND 524288 AND length(b.data)<=524288
    """, (mid, project)).fetchone()
    if not row or row[0] != expected or row[4] or row[3] != "zstd":
        return None
    decoder = zstd.ZstdDecompressor()
    data = decoder.decompress(row[1], max_length=row[2]+1)
    if not decoder.eof or len(data) != row[2] or hashlib.sha256(data).hexdigest() != expected:
        return None
    if not data.startswith(b"## ApprovedMemory\ninput: "):
        return None
    return json.loads(data.split(b"input: ", 1)[1])["message"]


class Session:
    def __init__(self, projects, mib):
        require(mib in (16, 32, 64, 128) and 0 < len(projects) <= 64)
        self.limit = mib * 1024 * 1024
        self.projects = frozenset(projects)
        require(all(isinstance(p, str) and p and not p.startswith("/benchmark/") for p in projects))
        self.heat = Counter()

    def reset(self):
        self.heat.clear()

    def export(self, db, findings, subject, at, immediate=()):
        require(type(at) is int and len(findings) <= 4096 and len(immediate) <= 16)
        require(all(type(x) is int for x in immediate))
        reviewed = {}
        for f in findings:
            mid = f["id"]
            require(type(mid) is int and mid > 0 and mid not in reviewed and f["project"] in self.projects)
            require(f["kind"] in KINDS and type(f["confidence"]) in (float, int)
                    and 0 <= f["confidence"] <= 1 and type(f["from"]) is int)
            require(all(isinstance(f[k], str) and 0 < len(f[k]) <= 512
                        for k in ("subject", "condition", "claim", "hash")))
            require(re.fullmatch(r"[a-f0-9]{64}", f["hash"]))
            require(type(f.get("until", at+1)) is int and len(f.get("requires", [])) <= 32)
            require(all(type(x) is int and x in reviewed for x in f.get("requires", [])))
            old = f.get("supersedes")
            if old is not None:
                require(type(old) is int and old in reviewed and f["kind"] == "correction"
                        and reviewed[old]["subject"] == f["subject"] and reviewed[old]["from"] <= f["from"])
            reviewed[mid] = f

        # Corrections remain effective after their own expiry. A missing
        # replacement never silently reinstates a stale specification.
        retired = {f["supersedes"] for f in findings if "supersedes" in f and f["from"] <= at}
        valid = {}
        for mid, f in reviewed.items():
            if mid in retired or not f["from"] <= at < f.get("until", at+1):
                continue
            if any(x not in valid or valid[x]["kind"] in {"estimate", "hypothesis"}
                   for x in f.get("requires", [])):
                continue
            note = eligible(db, f["project"], mid, f["hash"])
            if note and all(f[k] in note for k in ("claim", "condition", "subject")):
                valid[mid] = f

        # Only retain metadata for IDs still allowed, capped independently
        # from the serialized context. No authority is inherited by a hit.
        self.heat = Counter({i: n for i, n in self.heat.items() if i in valid})
        candidates = [i for i, f in valid.items() if f["subject"] == subject]
        candidates.sort(key=lambda i: (i in immediate, valid[i]["kind"] not in {"estimate", "hypothesis"},
                                       valid[i]["confidence"], self.heat[i], valid[i]["from"]), reverse=True)
        packet = dict(schema="ironmem.context.v1", namespace="local", as_of=at,
                      execution_authorized=False, requires_review=False, evidence=[])
        seen = set()
        size = len(encode(packet))
        for mid in candidates:
            f = valid[mid]
            identity = (f["condition"], f["claim"])
            if identity in seen:
                continue
            item = {k: f[k] for k in ("id", "hash", "subject", "claim", "kind", "condition",
                                      "confidence", "from", "until", "requires", "supersedes") if k in f}
            size += len(encode(item)) + 1
            if size > self.limit:
                packet["requires_review"] = True
                break
            if any(c == f["condition"] for c, _ in seen):
                packet["requires_review"] = True
            seen.add(identity)
            packet["evidence"].append(item)
            self.heat[mid] = min(8, self.heat[mid]+1)
        self.heat = Counter(dict(self.heat.most_common(256)))
        require(len(encode(packet)) <= self.limit)
        return packet


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--copy", type=Path, required=True)
    parser.add_argument("--approved-project", action="append", required=True)
    parser.add_argument("--manifest", type=Path, required=True)
    parser.add_argument("--mib", type=int, default=16)
    parser.add_argument("--subject", required=True)
    parser.add_argument("--at", type=int, default=int(time.time()))
    args = parser.parse_args()
    require(args.copy.resolve() == args.copy and args.copy.stat().st_nlink == 1)
    require(args.manifest.stat().st_size <= 8 * 1024 * 1024)
    session = Session(args.approved_project, args.mib)
    db = sqlite3.connect(args.copy.as_uri()+"?mode=ro", uri=True)
    try:
        db.execute("PRAGMA trusted_schema=OFF")
        db.execute("BEGIN")
        print(encode(session.export(db, json.loads(args.manifest.read_bytes()),
                                    args.subject, args.at)).decode())
    finally:
        session.reset()
        db.close()


if __name__ == "__main__":
    main()
