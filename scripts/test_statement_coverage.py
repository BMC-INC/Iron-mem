"""Small independent fixtures for source coordinate and hit classification."""
import unittest

from statement_coverage import classify


class StatementCoverage(unittest.TestCase):
    def test_declarations_expressions_and_exclusions(self):
        src = b"fn f() {\n let a = 7;\n call(a);\n skip();\n}"
        segments = [[2, 10, 1, True, True, False], [2, 11, 0, False, False, False],
                    [3, 2, 0, True, True, False], [3, 9, 0, False, False, False]]
        self.assertEqual(classify(src, segments, set()), [1, 1, 1])
        self.assertEqual(classify(src, segments, {4}), [1, 1, 0])

    def test_gap_and_missing_data_do_not_count(self):
        src = b"fn f() { work(); }"
        self.assertEqual(classify(src, [], set()), [0, 0, 1])
        self.assertEqual(classify(src, [[1, 10, 3, True, False, True]], set()), [0, 0, 1])


if __name__ == "__main__":
    unittest.main()
