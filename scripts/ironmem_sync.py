"""One scheduled pass over a private drop folder or an approved read-only feed."""
import argparse
import gzip
import http.client
import io
import json
import os
from pathlib import Path
import re
import sys
import time
from urllib.parse import urlencode, urlsplit

import ironmem_history as history


def check(ok):
    if not ok:
        raise ValueError("scope, schema or cursor mismatch")


def bounded(stream):
    limit = 64 << 20
    data = stream.read(limit + 1)
    check(len(data) <= limit)
    return data


def fetch(host, path, headers, download_host=None):
    conn = http.client.HTTPSConnection(host, timeout=30)
    try:
        conn.request("GET", path, headers=headers)
        response = conn.getresponse()
        if response.status in (302, 303, 307, 308) and download_host:
            dest = urlsplit(response.getheader("Location"))
            check(dest.scheme == "https" and dest.netloc == download_host and
                  re.fullmatch(r"[A-Za-z0-9.-]+", download_host))
            # Never forward an API credential to signed storage.
            return fetch(download_host, dest.path + "?" + dest.query, {})
        if response.status != 200:
            raise ConnectionError(response.status)
        body = bounded(response)
        if body.startswith(b"\x1f\x8b"):
            with gzip.GzipFile(fileobj=io.BytesIO(body)) as stream:
                return bounded(stream)
        return body
    finally:
        conn.close()


def resource(value):
    check(isinstance(value, str) and re.fullmatch(r"[A-Za-z0-9_-]{1,200}", value))
    return value


def claude(args, after, get):
    params = {"order_by": "updated_at", "limit": 10}
    if after:
        params["after_id"] = after
    base = "/v1/compliance/apps/chats"
    page = json.loads(get(base + "?" + urlencode(params)))
    events, deleted = [], []
    skipped = 0
    for chat in page["data"]:
        if chat["organization_uuid"] != args.workspace or chat["user"]["id"] != args.account:
            continue
        thread = resource(chat["id"])
        if chat["deleted_at"]:
            deleted.append((thread, history.timestamp(chat["deleted_at"])))
            continue
        full = json.loads(get(f"{base}/{thread}/messages"))
        check(full["id"] == thread and full["organization_uuid"] == args.workspace
              and full["user"]["id"] == args.account and full["has_more"] is False)
        if full["deleted_at"]:
            deleted.append((thread, history.timestamp(full["deleted_at"])))
            continue
        for m in full["chat_messages"]:
            text = "\n".join(b["text"] for b in m["content"] if b["type"] == "text")
            if not text.strip() or m["role"] not in ("assistant", "user"):
                skipped += 1
                continue
            events.append(dict(thread=thread, id=m["id"], role=m["role"], text=text,
                               created=m["created_at"], updated=m.get("updated_at")))
    return page, events, deleted, skipped, page.get("last_id")


def chatgpt(args, after, get):
    base = "/v1/compliance/workspaces/" + resource(args.workspace) + "/logs"
    params = dict(event_type="CONVERSATION_MESSAGE", limit=5, after=after or args.since)
    page = json.loads(get(base + "?" + urlencode(params)))
    events = []
    skipped = 0
    for item in page["data"]:
        for line in get(base + "/" + resource(item["id"])).splitlines():
            if not line.strip():
                continue
            row = json.loads(line)
            check(row["type"] == "CONVERSATION_MESSAGE" and
                  row["principal"]["type"] == "CHATGPT_WORKSPACE" and
                  row["principal"]["id"] == args.workspace)
            if row["actor"].get("user_id") != args.account:
                continue
            m, thread = row["message"], row["conversation"]
            role = m["author"]["type"]
            if (thread.get("is_temporary_chat") is not False or role not in ("user", "assistant")
                    or m["content"]["type"] != "text"):
                skipped += 1
                continue
            events.append(dict(thread=thread["id"], id=m["id"], role=role,
                               text=m["content"]["value"], created=m["created_at"],
                               updated=m.get("updated_at")))
    return page, events, [], skipped, page.get("last_end_time")


def cursor(db):
    return db.execute("SELECT token FROM sync_state WHERE id=1").fetchone()[0]


def sync_page(args, get):
    scope = json.dumps([args.source, history.key(args.account), history.key(args.workspace)])
    db = history.archive(args.archive, scope, True)
    try:
        db.execute("CREATE TABLE IF NOT EXISTS sync_state(id INTEGER PRIMARY KEY,token TEXT,checked INTEGER)")
        db.execute("INSERT OR IGNORE INTO sync_state(id) VALUES(1)")
        before = cursor(db)
        db.commit()
        reader = claude if args.source == "claude-feed" else chatgpt
        page, events, deletes, skipped, after = reader(args, before, get)
        more = page["has_more"]
        check(isinstance(page["data"], list) and type(more) is bool)
        if more or page["data"]:
            check(isinstance(after, str) and 0 < len(after) <= 4096 and after != before)
        redactions = args.redactions.read_text().splitlines() if args.redactions else []
        db.execute("BEGIN IMMEDIATE")
        check(cursor(db) == before)
        # Collapse identical deliveries, reject conflicting versions through stage().
        rows = list(dict.fromkeys(history.parse(json.dumps(events), "events", redactions, revisions=True))) if events else []
        batch = history.digest(json.dumps([scope, before, after, rows, deletes]).encode())
        count = 0
        for row in sorted(rows, key=lambda r: r[5]):
            count += history.stage(db, [row], batch, True)["revisions"]
        for thread, when in deletes:
            for old in db.execute("SELECT * FROM latest WHERE thread=?", (thread,)).fetchall():
                check(when > old[5])
                count += history.stage(db, [(*old[:5], when, "", True)], batch, True)["revisions"]
        db.execute("UPDATE sync_state SET token=?,checked=? WHERE id=1",
                   (after if page["data"] else before, int(time.time())))
        db.commit()
        return dict(batch=batch, revisions=count, omitted=skipped, more=more)
    finally:
        db.close()


def inbox(args):
    root = args.inbox
    check(os.name == "posix" and root.resolve() == root and root.is_dir() and root.stat().st_uid == os.getuid()
          and not root.stat().st_mode & 0o077)
    for file in sorted(root.iterdir()):
        if file.suffix not in (".zip", ".json"):
            continue
        check(file.resolve() == file and file.is_file() and file.stat().st_nlink == 1
              and file.stat().st_uid == os.getuid() and not file.stat().st_mode & 0o022)
        options = argparse.Namespace(**vars(args), file=file, apply=None, search=None, rollback=None)
        # Preview is bound to the bytes, even if an operator replaces a
        # staged file between the two opens. Old revisions never win.
        preview = history.run(options)
        if args.approved and not preview.get("unchanged"):
            options.apply = preview["batch"]
            yield history.run(options)
        else:
            yield preview


def run(args):
    if args.source in ("chatgpt", "claude", "events"):
        check(args.inbox is not None)
        yield from inbox(args)
        return
    check(args.approved and args.inbox is None)
    if args.source == "claude-feed":
        check(os.environ.get("ANTHROPIC_COMPLIANCE_ACCESS_KEY"))
        headers = {"x-api-key": os.environ["ANTHROPIC_COMPLIANCE_ACCESS_KEY"],
                   "anthropic-version": "2026-10-21"}
        host = "api.anthropic.com"
    else:
        check(os.environ.get("COMPLIANCE_API_KEY"))
        history.timestamp(args.since)
        headers = {"Authorization": "Bearer " + os.environ["COMPLIANCE_API_KEY"]}
        host = "api.chatgpt.com"
    for _ in range(args.pages):
        result = sync_page(args, lambda path: fetch(host, path, headers,
                           args.download_host if host == "api.chatgpt.com" and "?" not in path else None))
        yield result
        if not result["more"]:
            return


def main():
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", choices=("chatgpt", "claude", "events", "claude-feed", "chatgpt-feed"), required=True)
    parser.add_argument("--account", required=True)
    parser.add_argument("--workspace", required=True)
    parser.add_argument("--archive", type=Path, required=True)
    parser.add_argument("--inbox", type=Path)
    parser.add_argument("--redactions", type=Path)
    parser.add_argument("--approved", action="store_true")
    parser.add_argument("--since", help="initial ChatGPT log time, ISO 8601 with timezone")
    parser.add_argument("--download-host", help="approved exact host for signed ChatGPT log downloads")
    parser.add_argument("--pages", type=int, choices=range(1, 101), default=1, metavar="1..100")
    try:
        for result in run(parser.parse_args()):
            print(json.dumps(result), flush=True)
    except ConnectionError as err:
        code = err.args[0] if type(err) is ConnectionError and type(err.args[0]) is int else "transport"
        sys.exit(f"Feed stopped ({code}). Check access and retry from last committed page.")
    except Exception as err:
        sys.exit(f"Sync stopped ({type(err).__name__}). Check approval, scope, format and redaction.")


if __name__ == "__main__":
    main()
