"""Offline, preview-first account archives. No network, live config or model."""
import argparse
import datetime
import hashlib
import json
import os
from pathlib import Path
import re
import sqlite3
import sys


def digest(data):
    return hashlib.sha256(data).hexdigest()


def key(value):
    if not isinstance(value, str) or not re.fullmatch(r"[a-zA-Z0-9_.:@-]{1,200}", value):
        raise ValueError("missing or invalid source identity")
    return value


def timestamp(value):
    if isinstance(value, str):
        dt = datetime.datetime.fromisoformat(value)
        if dt.tzinfo is None:
            raise ValueError("timestamp needs a time zone")
        value = dt.timestamp()
    if type(value) not in (int, float) or not 0 < value < 253402300800:
        raise ValueError("invalid Unix timestamp")
    return value


def records(source, export):
    if not isinstance(export, list) or not export:
        raise ValueError("expected a nonempty JSON array")
    for thread in export:
        if source == "chatgpt":
            thread_id = key(thread.get("conversation_id") or thread.get("id"))
            for node_id, node in thread["mapping"].items():
                m = node.get("message")
                if not m:
                    continue  # structural root
                parts = m["content"].get("parts")
                if not isinstance(parts, list) or not all(isinstance(x, str) for x in parts):
                    raise ValueError("map non-text parts to reviewed events first")
                yield (thread_id, key(node_id), node.get("parent"), m["author"]["role"],
                       m["create_time"], m.get("update_time"), "\n".join(parts), False)
        elif source == "claude":
            for m in thread["chat_messages"]:
                yield (key(thread["uuid"]), key(m["uuid"]), m.get("parent_message_uuid"),
                       m["sender"], m["created_at"], m.get("updated_at"), m["text"], False)
        else:
            m = thread
            yield (key(m["thread"]), key(m["id"]), m.get("parent"), m["role"],
                   m["created"], m.get("updated"), m.get("text"), m.get("deleted", False))


def parse(data, source, redact):
    seen = set()
    for thread, event, parent, role, created, updated, text, deleted in records(source, json.loads(data)):
        if parent is not None:
            key(parent)
        if (thread, event) in seen or parent == event:
            raise ValueError("ambiguous event")
        seen.add((thread, event))
        created = timestamp(created)
        updated = timestamp(updated) if updated is not None else created
        if updated < created or type(deleted) is not bool:
            raise ValueError("invalid revision")
        if deleted:
            text = ""
        elif not isinstance(text, str) or not text.strip():
            raise ValueError("empty or unmapped text")
        for literal in redact:
            if literal:
                text = text.replace(literal, "[redacted]")
        if re.search(r"(?i)bearer\s+\S+|(?:password|api[_-]?key|access_token)\s*[:=]|sk-[\w-]{15,}", text):
            raise ValueError("review and redact possible credentials")
        yield (thread, event, parent, key(role), created, updated, text, deleted)


SCHEMA = [
    "CREATE TABLE identity(scope TEXT PRIMARY KEY)",
    "CREATE TABLE batches(id TEXT PRIMARY KEY, imported INTEGER DEFAULT(unixepoch()))",
    """CREATE TABLE revisions(thread TEXT,event TEXT,parent TEXT,role TEXT,created REAL,
       updated REAL,body TEXT,deleted INTEGER,batch TEXT REFERENCES batches(id),
       PRIMARY KEY(thread,event,updated))""",
    """CREATE VIEW latest AS SELECT * FROM revisions r WHERE deleted=0 AND NOT EXISTS
       (SELECT 1 FROM revisions n WHERE n.thread=r.thread AND n.event=r.event AND n.updated>r.updated)"""
]


def archive(path, scope, write):
    if not path.is_absolute() or path.resolve() != path or path.suffix != ".imhistory":
        raise ValueError("choose a real absolute path ending in .imhistory")
    if path.exists() and (not path.is_file() or path.stat().st_nlink != 1):
        raise ValueError("refusing aliases")
    empty = not path.exists()
    db = sqlite3.connect(":memory:" if empty and not write else
                         path.as_uri() + ("?mode=rwc" if write else "?mode=ro"), uri=True)
    db.execute("PRAGMA trusted_schema=OFF")
    db.execute("PRAGMA foreign_keys=ON")
    db.execute("BEGIN IMMEDIATE" if write else "BEGIN")
    try:
        if empty:
            for statement in SCHEMA:
                db.execute(statement)
            db.execute("INSERT INTO identity VALUES(?)", (scope,))
        if db.execute("SELECT scope FROM identity").fetchall() != [(scope,)]:
            raise ValueError("wrong archive mapping")
        return db
    except Exception:
        db.close()
        raise


def run(args):
    scope = json.dumps([args.source, key(args.account), key(args.workspace)])
    if args.apply and not args.approved:
        raise ValueError("verify account, workspace and consent before applying")
    if args.file:
        data = args.file.read_bytes()
        redactions = args.redactions.read_text().splitlines() if args.redactions else []
        batch = digest(json.dumps([scope, digest(data), redactions]).encode())
        if args.apply and args.apply != batch:
            raise ValueError("preview this exact export and mapping first")
        rows = list(parse(data, args.source, redactions))
        if not rows:
            raise ValueError("no messages")
    elif not args.archive.exists():
        raise ValueError("no archive")
    db = archive(args.archive, scope, bool(args.apply))
    try:
        if args.search:
            if args.apply:
                raise ValueError("read-only operation")
            return [dict(thread=t, event=e, role=r, created=c, untrusted_text=b)
                    for t, e, r, c, b in db.execute(
                        "SELECT thread,event,role,created,body FROM latest WHERE instr(lower(body),lower(?))>0 ORDER BY created DESC LIMIT 20",
                        (args.search,))]
        if args.rollback:
            if args.apply and args.apply != args.rollback:
                raise ValueError("confirm the exact batch")
            count = db.execute("SELECT count(*) FROM revisions WHERE batch=?", (args.rollback,)).fetchone()[0]
            if args.apply:
                db.execute("DELETE FROM revisions WHERE batch=?", (args.rollback,))
                db.execute("DELETE FROM batches WHERE id=?", (args.rollback,))
                db.commit()
            return dict(rollback=args.rollback, revisions=count, applied=bool(args.apply))
        changes = []
        for row in rows:
            old = db.execute("SELECT * FROM revisions WHERE thread=? AND event=? ORDER BY updated DESC LIMIT 1",
                             row[:2]).fetchone()
            if old:
                if old[:5] != row[:5] or (old[5] == row[5] and old[:8] != row):
                    raise ValueError("identity or revision conflict")
                if old[5] >= row[5]:
                    continue
            changes.append((*row, batch))
        if args.apply and changes:
            db.execute("INSERT INTO batches(id) VALUES(?)", (batch,))
            db.executemany("INSERT INTO revisions VALUES(?,?,?,?,?,?,?,?,?)", changes)
            db.commit()
        return dict(batch=batch, revisions=len(changes), skipped=len(rows)-len(changes),
                    tombstones=sum(r[7] for r in changes), applied=bool(args.apply))
    finally:
        db.close()


def main():
    os.umask(0o077)
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--source", choices=("claude", "chatgpt", "events"), required=True)
    p.add_argument("--account", required=True, help="verified opaque account label")
    p.add_argument("--workspace", required=True)
    p.add_argument("--archive", type=Path, required=True)
    m = p.add_mutually_exclusive_group(required=True)
    m.add_argument("--file", type=Path)
    m.add_argument("--search")
    m.add_argument("--rollback")
    p.add_argument("--redactions", type=Path, help="private file of literal strings, one per line")
    p.add_argument("--apply", metavar="BATCH")
    p.add_argument("--approved", action="store_true")
    try:
        print(json.dumps(run(p.parse_args()), ensure_ascii=True))
    except (ValueError, TypeError, AttributeError, KeyError, sqlite3.Error, OSError):
        sys.exit("No import committed. Check export structure, identity, timestamps, redactions and consent.")


if __name__ == "__main__":
    main()
