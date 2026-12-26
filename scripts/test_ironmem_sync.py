import argparse
import json
from pathlib import Path
import sqlite3
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import ironmem_sync as sync


class Sync(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        root = Path(temp.name).resolve()
        self.args = argparse.Namespace(source="claude-feed", workspace="w", account="u",
            archive=root/"a.imhistory", inbox=None, approved=True, redactions=None,
            since="2026-01-01T00:00:00Z", pages=1, download_host=None)
        self.chat = dict(id="chat_1", organization_uuid="w", user={"id": "u"}, deleted_at=None)
        self.msg = dict(id="m", role="user", created_at=20, content=[dict(type="text", text="read me")])

    def stored(self):
        db = sqlite3.connect(self.args.archive)
        try:
            return sync.cursor(db), db.execute("SELECT body FROM latest ORDER BY created").fetchall()
        finally:
            db.close()

    def test_claude_delta_deletion_and_cursor(self):
        calls = []
        def get(path):
            calls.append(path)
            if path.endswith("/messages"):
                return json.dumps(dict(self.chat, has_more=False, chat_messages=[self.msg]))
            return json.dumps(dict(data=[dict(self.chat, user=dict(id="other")), self.chat],
                                   has_more=False, last_id="A+1"))
        a = self.args
        self.assertEqual(sync.sync_page(a, get)["revisions"], 1)
        self.assertEqual(len(calls), 2)
        self.assertEqual(self.stored(), ("A+1", [("read me",)]))
        with self.assertRaises(ValueError):
            sync.sync_page(a, get)
        self.assertIn("after_id=A%2B1", calls[2])
        self.chat["deleted_at"] = 25
        sync.sync_page(a, lambda p: json.dumps(dict(data=[self.chat], last_id="next", has_more=False)))
        self.assertEqual(self.stored(), ("next", []))
        a.workspace = "other"
        with self.assertRaises(ValueError):
            sync.sync_page(a, get)

    def test_chatgpt_retry_scope_and_conflicts(self):
        a = self.args
        a.source = "chatgpt-feed"
        message = dict(id="m", created_at=20, author=dict(type="assistant"),
                       content=dict(type="text", value="answer"))
        row = dict(type="CONVERSATION_MESSAGE", principal=dict(id="w", type="CHATGPT_WORKSPACE"),
                   actor=dict(user_id="u"), conversation=dict(id="t", is_temporary_chat=False), message=message)
        lines = [row, row, dict(row, actor=dict(user_id="x")),
                 dict(row, conversation=dict(id="other", is_temporary_chat=True))]
        def get(path):
            if path.endswith("/logs/file"):
                return "\n".join(map(json.dumps, lines))
            self.assertIn("CONVERSATION_MESSAGE", path)
            return json.dumps(dict(data=[dict(id="file")], has_more=True, last_end_time="end"))
        lines.append(dict(row, principal=dict(id="other", type="CHATGPT_WORKSPACE")))
        with self.assertRaises(ValueError):
            sync.sync_page(a, get)
        self.assertEqual(self.stored(), (None, []))
        lines[-1] = dict(row, message=dict(message, content=dict(type="text", value="conflict")))
        with self.assertRaises(ValueError):
            sync.sync_page(a, get)
        self.assertEqual(self.stored(), (None, []))
        lines.pop()
        self.assertEqual(sync.sync_page(a, get)["revisions"], 1)
        self.assertEqual(self.stored(), ("end", [("answer",)]))
        with self.assertRaises(ConnectionError):
            sync.sync_page(a, lambda p: (_ for _ in ()).throw(ConnectionError(401)))
        self.assertEqual(self.stored(), ("end", [("answer",)]))

    def test_inbox_zip_preview_delta_replay_and_alias(self):
        a = self.args
        a.source = "chatgpt"
        a.inbox = a.archive.parent
        def write(number, parts):
            m = dict(author=dict(role="assistant"), create_time=20, update_time=number, content=dict(parts=parts))
            with zipfile.ZipFile(a.inbox/f"{number}.zip", "w") as z:
                z.writestr("conversations-000.json", json.dumps([dict(id="t", mapping=dict(m=dict(message=m)))]))
                z.writestr("../unsafe", "unused")
        write(21, ["first", {"type": "audio"}])
        a.approved = False
        self.assertEqual(list(sync.run(a))[0]["revisions"], 1)
        self.assertFalse(a.archive.exists())
        a.approved = True
        list(sync.run(a))
        write(22, ["second"])
        self.assertEqual([x["revisions"] for x in sync.run(a)], [0, 1])
        self.assertEqual([x["revisions"] for x in sync.run(a)], [0, 0])
        unchanged = list(sync.run(a))
        self.assertTrue(all(r["unchanged"] for r in unchanged))
        options = argparse.Namespace(**vars(a), file=None, apply=None, search=None, rollback=None, health=True)
        self.assertEqual(sync.history.run(options)["visible"], 1)
        options.health = False
        options.apply = options.rollback = unchanged[1]["batch"]
        sync.history.run(options)
        self.assertEqual([r["revisions"] for r in sync.run(a)], [0, 1])
        (a.inbox/"alias.zip").symlink_to(a.inbox/"22.zip")
        with self.assertRaises(ValueError):
            list(sync.run(a))

    def test_no_implicit_access_or_redirect_credentials(self):
        self.args.approved = False
        with self.assertRaises(ValueError):
            list(sync.run(self.args))
        with patch("http.client.HTTPSConnection") as client:
            response = client.return_value.getresponse.return_value
            response.status = 302
            response.getheader.return_value = "https://wrong.example/download"
            with self.assertRaises(ValueError):
                sync.fetch("api.chatgpt.com", "/", {"Authorization": "fake"}, "signed.example")
            self.assertEqual(client.call_count, 1)


if __name__ == "__main__":
    unittest.main()
