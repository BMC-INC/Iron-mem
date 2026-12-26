"""Bounded local working memory from reviewed, source-pinned research.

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
import sys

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
        self.recent = []
        self.previous = set()
        self.pins = []
        self.snapshot = None

    def adapt(self, useful=(), dismiss=()):
        # Only explicit feedback on the last response can affect the next.
        require(len(useful) + len(dismiss) <= 32)
        require(all(type(i) is int and i in self.previous for i in (*useful, *dismiss)))
        require(not set(useful).intersection(dismiss))
        for i in set(useful):
            self.heat[i] = min(8, self.heat[i] + 4)
        for i in set(dismiss):
            self.heat[i] = -8
        self.previous.clear()

    def reset(self):
        self.heat.clear()
        self.previous.clear()
        self.recent.clear()
        self.pins.clear()
        self.snapshot = None

    def export(self, db, findings, subject, at, immediate=(), context_bytes=None):
        require(type(at) is int and isinstance(findings, list) and len(findings) <= 4096 and len(immediate) <= 16)
        require(all(type(x) is int for x in immediate))
        require(isinstance(subject, str) and 0 < len(subject) <= 512)
        # A session binds feedback to one database and an append-only prefix.
        source = db.execute("PRAGMA database_list").fetchone()[2]
        pins = [hashlib.sha256(encode(f)).hexdigest() for f in findings]
        require(self.snapshot in (None, source) and pins[:len(self.pins)] == self.pins)
        reviewed = {}
        for f in findings:
            mid = f["id"]
            require(type(mid) is int and 0 < mid < 2**63 and mid not in reviewed and f["project"] in self.projects)
            require(f["kind"] in KINDS and type(f["confidence"]) in (float, int)
                    and 0 <= f["confidence"] <= 1 and type(f["from"]) is int)
            require(all(isinstance(f[k], str) and 0 < len(f[k]) <= 512
                        for k in ("subject", "condition", "claim", "hash")))
            require(re.fullmatch(r"[a-f0-9]{64}", f["hash"]))
            require(type(f.get("until", at+1)) is int and len(f.get("requires", [])) <= 32)
            require(all(type(x) is int and x in reviewed and reviewed[x]["from"] <= f["from"]
                        for x in f.get("requires", [])))
            old = f.get("supersedes")
            if old is not None:
                require(type(old) is int and old in reviewed and f["kind"] == "correction"
                        and reviewed[old]["subject"] == f["subject"] and reviewed[old]["from"] <= f["from"])
                require(reviewed[old]["condition"] == f["condition"]
                        and reviewed[old]["project"] == f["project"])
            require(type(f.get("reliability", 1)) in (int, float) and 0 < f.get("reliability", 1) <= 1)
            require("until" not in f or f["until"] > f["from"])
            reviewed[mid] = f
        self.pins, self.snapshot = pins, source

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
            if isinstance(note, str) and all(re.search(r"(?<![\w.-])" + re.escape(f[k]) + r"(?![\w-])", note)
                                             for k in ("claim", "condition", "subject")):
                valid[mid] = f

        # A contradiction is reviewable itself, but cannot support another result.
        groups = {}
        for f in valid.values():
            groups.setdefault((f["project"], f["subject"], f["condition"]), set()).add(f["claim"])

        def ambiguous(f):
            return len(groups[f["project"], f["subject"], f["condition"]]) > 1

        blocked = set()
        for mid, f in valid.items():
            if any(x in blocked or ambiguous(valid[x]) for x in f.get("requires", [])):
                blocked.add(mid)
        for mid in blocked:
            del valid[mid]
        self.previous.clear()
        self.heat = Counter({i: n - (1 if n > 0 else -1) for i, n in self.heat.items()
                             if i in valid and abs(n) > 1})
        self.recent = list(dict.fromkeys(i for i in (*immediate, *self.recent)
                                         if i in valid and self.heat[i] >= 0))[:16]
        candidates = [i for i, f in valid.items() if f["subject"] == subject]

        def rank(i):
            f = valid[i]
            score = f["confidence"] * f.get("reliability", 1)
            return (i in immediate, self.heat[i] >= 0, f["kind"] not in {"estimate", "hypothesis"},
                    score + self.heat[i] / 40, i in self.recent, f["from"])

        candidates.sort(key=rank, reverse=True)
        review = any(ambiguous(valid[i]) for i in candidates) or any(
            reviewed[i]["subject"] == subject and i not in valid and i not in retired
            and reviewed[i]["from"] <= at for i in reviewed)
        packet = dict(schema="ironmem.context.v1", namespace="local", as_of=at,
                      execution_authorized=False, requires_review=review, evidence=[])
        # Reserve space for feedback and the source pins even at maximum occupancy.
        position = {mid: n for n, mid in enumerate(valid)}
        # Reserve every possible delivered ID plus room for the next 16 recent IDs.
        reserve = len(encode([self.recent, self.heat, pins, list(valid)])) + 512
        ceiling = max(0, self.limit - reserve)
        if context_bytes is not None:
            require(type(context_bytes) is int and 128 <= context_bytes <= self.limit)
            ceiling = min(ceiling, context_bytes)
        size = len(encode(packet))
        seen, included = set(), set()
        for mid in candidates:
            f = valid[mid]
            identity = (f["project"], f["condition"], f["claim"])
            if identity in seen or mid in included:
                continue
            # Send each supporting path in topological order or skip the
            # entire conclusion. Never leave an unresolved reference.
            needed = {mid}
            todo = [mid]
            while todo:
                for x in valid[todo.pop()].get("requires", []):
                    if x not in included and x not in needed:
                        needed.add(x)
                        todo.append(x)
            items = [{k: valid[i][k] for k in ("id", "hash", "project", "subject", "claim", "kind",
                      "condition", "confidence", "reliability", "from", "until", "requires",
                      "supersedes") if k in valid[i]} for i in sorted(needed, key=position.get)]
            cost = sum(len(encode(item)) + 1 for item in items)
            if size + cost > ceiling:
                packet["requires_review"] = True
                continue
            size += cost
            packet["evidence"].extend(items)
            seen.add(identity)
            included.update(needed)
        self.previous = included
        self.recent = list(dict.fromkeys([i for i in candidates if i in included
                                         and not ambiguous(valid[i]) and self.heat[i] >= 0]
                                        + self.recent))[:16]
        self.heat = Counter(dict(sorted(self.heat.items(), key=lambda x: -abs(x[1]))[:256]))
        require(len(encode(packet)) <= (context_bytes or self.limit))
        require(len(encode(packet)) + len(encode([self.recent, self.heat, pins, list(included)]))
                <= self.limit)
        return packet


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--copy", type=Path, required=True)
    parser.add_argument("--approved-project", action="append", required=True)
    parser.add_argument("--manifest", type=Path, required=True)
    parser.add_argument("--mib", type=int, default=16)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--subject")
    mode.add_argument("--turns", action="store_true", help="read local JSON requests from stdin")
    parser.add_argument("--context-bytes", type=int)
    parser.add_argument("--at", type=int)
    args = parser.parse_args()
    require(args.copy.resolve() == args.copy and args.copy.stat().st_nlink == 1)
    require(args.manifest.stat().st_size <= 8 * 1024 * 1024)
    session = Session(args.approved_project, args.mib)
    db = sqlite3.connect(args.copy.as_uri()+"?mode=ro", uri=True)
    try:
        db.execute("PRAGMA trusted_schema=OFF")
        for line in (sys.stdin if args.turns else [None]):
            request = json.loads(line) if line else {"subject": args.subject}
            if request == {"reset": True}:
                session.reset()
                print('{"reset":true}', flush=True)
                continue
            session.adapt(request.get("useful", []), request.get("dismiss", []))
            with args.manifest.open("rb") as stream:
                data = stream.read(8 * 1024 * 1024 + 1)
            require(len(data) <= 8 * 1024 * 1024)
            db.execute("BEGIN")
            packet = session.export(db, json.loads(data), request["subject"],
                                    request.get("at", args.at if args.at is not None else int(time.time())), request.get("immediate", []),
                                    args.context_bytes)
            db.rollback()
            print(encode(packet).decode(), flush=True)
    finally:
        session.reset()
        db.close()


if __name__ == "__main__":
    main()
