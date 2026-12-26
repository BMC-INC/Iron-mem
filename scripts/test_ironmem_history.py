import argparse
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import sqlite3
import tempfile
import unittest

import ironmem_history as history


class History(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        root = Path(folder.name).resolve()
        self.args = dict(archive=root/"a.imhistory", account="a", workspace="personal",
                         source="events", file=root/"events.json", search=None, rollback=None,
                         redactions=None, approved=False, apply=None)
        self.row = dict(thread="one", id="start", created=10, role="user", text="original")
        self.write(self.row)

    def write(self, *rows):
        self.args["file"].write_text(json.dumps(rows))

    def run_op(self, **kwargs):
        return history.run(argparse.Namespace(**(self.args | kwargs)))

    def apply(self):
        batch = self.run_op()["batch"]
        return self.run_op(approved=True, apply=batch)["batch"]

    def search(self, text):
        return self.run_op(file=None, search=text)

    def test_revisions_retry_and_rollback(self):
        token = self.run_op()["batch"]
        self.assertFalse(self.args["archive"].exists())
        with self.assertRaises(ValueError):
            self.run_op(apply=token)
        self.apply()
        self.assertEqual(self.run_op()["skipped"], 1)
        self.write(dict(self.row, updated=11, text="edit"))
        with self.assertRaises(ValueError):
            self.run_op(apply=token, approved=True)
        self.apply()
        self.assertFalse(self.search("original"))
        self.write(dict(self.row, deleted=True, updated=12))
        batch = self.apply()
        self.assertFalse(self.search("edit"))
        self.run_op(file=None, rollback=batch, apply=batch, approved=True)
        self.assertEqual(len(self.search("edit")), 1)
        for kwargs in [dict(account="b"), dict(workspace="company"), dict(source="claude")]:
            with self.assertRaises(ValueError):
                self.run_op(file=None, search="edit", **kwargs)

    def test_out_of_order_recovery_never_promotes_old_text(self):
        self.write(dict(self.row, text="current", updated=30))
        latest = self.apply()
        self.write(self.row)
        self.assertEqual(self.run_op()["revisions"], 1)
        self.apply()
        self.assertEqual(self.run_op()["skipped"], 1)
        self.assertFalse(self.search("original"))
        self.write(dict(self.row, text="conflict"))
        with self.assertRaises(ValueError):
            self.run_op()
        self.run_op(file=None, rollback=latest, apply=latest, approved=True)
        self.assertEqual(self.search("original")[0]["updated"], 10)

    def test_redaction_failure_and_race(self):
        self.apply()
        self.write(dict(self.row, id="b", parent="start", text="password=unsafe offline"))
        with self.assertRaises(ValueError):
            self.run_op()
        path = self.args["file"].with_suffix(".txt")
        path.write_text("password=unsafe")
        self.args["redactions"] = path
        with ThreadPoolExecutor(2) as pool:
            self.assertEqual(len(set(pool.map(lambda _: self.apply(), range(2)))), 1)
        self.assertFalse(self.search("unsafe"))
        self.assertEqual(len(self.search("offline")), 1)
        self.write(dict(self.row, text="ambiguous"))
        with self.assertRaises(ValueError):
            self.apply()
        self.assertEqual(len(self.search("original")), 1)
        with sqlite3.connect(self.args["archive"]) as db:
            self.assertEqual(db.execute("pragma integrity_check").fetchone(), ("ok",))

    def test_exports(self):
        self.args["source"] = "chatgpt"
        self.write(dict(id="t", mapping={"a": dict(message=dict(author=dict(role="assistant"),
                   content=dict(parts=["quoted input"]), create_time=3))}))
        self.apply()
        self.assertEqual(self.search("quoted")[0]["role"], "assistant")
        self.args.update(source="claude", archive=self.args["archive"].with_name("b.imhistory"))
        self.write(dict(uuid="t", chat_messages=[dict(uuid="b", sender="human",
                   created_at="2025-01-01T00:00:00Z", text="reviewed")]))
        self.apply()
        self.assertEqual(self.search("reviewed")[0]["created"], 1735689600)


if __name__ == "__main__":
    unittest.main()
