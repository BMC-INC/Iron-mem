import json
from pathlib import Path
import tempfile
import unittest
from ironmem_relevance import prepare, score


class Review(unittest.TestCase):
    def test_pool_and_blinding(self):
        with tempfile.TemporaryDirectory() as root:
            paths = []
            for name, content in [("first", "one 5 [1, 2]\ntwo 2 []"),
                                  ("other", '"two" 4 [3]\n"one" 12 [2]')]:
                path = Path(root)/name/"delivered.txt"
                path.parent.mkdir()
                path.write_text(content)
                paths.append(path)
            folder = Path(root)/"packet"
            self.assertEqual(prepare(paths, folder), dict(questions=2, cards=3))
            with self.assertRaises(ValueError):
                score(folder)
            f = folder/"review.jsonl"
            cards = [json.loads(s) for s in f.read_text().splitlines()]
            for c in cards:
                self.assertEqual(set(c), {"case", "query", "memory_id", "label"})
                c["label"] = "diagnostic" if c["memory_id"] == 2 else "supported"
            f.write_text("\n".join(map(json.dumps, cards)))
            result = score(folder)["first"]
            self.assertEqual(result["precision_at_5"], 0.1)
            self.assertEqual(result["pooled_recall_at_5"], 0.5)
            self.assertEqual(result["empty"], 1)
            self.assertEqual(result["diagnostics"], 1)
            cards[0]["memory_id"] = 999
            f.write_text("\n".join(map(json.dumps, cards)))
            with self.assertRaises(ValueError):
                score(folder)


if __name__ == "__main__":
    unittest.main()
