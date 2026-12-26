"""Read-only, local worktree review. Suggestions never change attribution."""
import argparse
import collections
import json
from pathlib import Path
import sqlite3


def review(db):
    hints = collections.defaultdict(set)
    head = {}
    for oid, path, repo, common, branch, revision in db.execute("""
        SELECT o.id,o.project,json_extract(o.input,'$.repository'),
        json_extract(o.input,'$.git_common_dir'),json_extract(o.input,'$.branch'),
        json_extract(o.input,'$.commit') FROM observations o
        JOIN memories m ON m.session_id=o.session_id AND m.project=o.project
        JOIN memory_meta mm ON mm.memory_id=m.rowid
        WHERE o.tool='ApprovedMemory' AND m.tags='approved-note' AND json_valid(o.input)
        AND mm.namespace='local' AND mm.tombstoned_at IS NULL
        AND mm.classification IN ('public','internal')
        AND (mm.consent_state IS NULL OR mm.consent_state='granted')
        AND (mm.expires_at IS NULL OR mm.expires_at>unixepoch())
        AND NOT EXISTS(SELECT 1 FROM memory_influence_policy WHERE memory_id=m.rowid)
        ORDER BY o.id
    """):
        if repo and common:
            hints[path].add((repo, common))
            head[path] = dict(observation=oid, repository=repo, branch=branch, revision=revision)
    for mid, project, other, oid, events in db.execute("""
        SELECT m.rowid,m.project,o.project,min(o.id),count(*)
        FROM memories m JOIN memory_meta mm ON mm.memory_id=m.rowid
        JOIN observations o ON o.session_id=m.session_id
        WHERE m.project<>o.project AND mm.namespace='local' AND mm.kind='session'
        AND m.project NOT LIKE '/benchmark/%' AND o.project NOT LIKE '/benchmark/%'
        AND mm.classification IN ('internal','public') AND mm.tombstoned_at IS NULL
        AND (mm.consent_state IS NULL OR mm.consent_state='granted')
        AND (mm.expires_at IS NULL OR mm.expires_at>unixepoch())
        AND NOT EXISTS(SELECT 1 FROM memory_influence_policy WHERE memory_id=m.rowid)
        GROUP BY m.rowid,m.project,o.project
    """):
        shared = len(hints[project]) == 1 and hints[project] == hints[other]
        yield dict(memory=mid, observation=oid, events=events, project=project, candidate=other,
                   confidence="shared checkout evidence" if shared else "low - different observation path",
                   relationship="possible worktrees" if shared else "unknown")
    for path, identity in head.items():
        if len(hints[path]) == 1:
            yield dict(path=path, **identity, confidence="observed at capture")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--copy", required=True, type=Path)
    path = parser.parse_args().copy
    if path.resolve() != path or path.stat().st_nlink != 1:
        parser.error("use an absolute, unaliased SQLite copy")
    conn = sqlite3.connect(path.as_uri()+"?mode=ro", uri=True)
    conn.execute("PRAGMA trusted_schema=OFF")
    for suggestion in review(conn):
        print(json.dumps(suggestion))
    conn.close()
