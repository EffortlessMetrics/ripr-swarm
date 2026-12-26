import unittest

from mined.table_negative import negative_fallback_total
from mined.table_positive import positive_fallback_total


class TestSubtestTables(unittest.TestCase):
    def test_positive_rows_vary_fallback(self):
        for items, fallback in [
            ([], None),
            (tuple(), 2),
        ]:
            with self.subTest(items=items, fallback=fallback):
                self.assertEqual(positive_fallback_total(items, fallback), fallback)

    def test_negative_rows_share_fallback(self):
        for items, fallback in [
            ([], None),
            (tuple(), None),
        ]:
            with self.subTest(items=items, fallback=fallback):
                self.assertEqual(negative_fallback_total(items, fallback), fallback)


if __name__ == "__main__":
    unittest.main()
