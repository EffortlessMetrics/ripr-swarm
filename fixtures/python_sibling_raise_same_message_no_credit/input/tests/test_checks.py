import unittest

from src.checks import check


class CheckTests(unittest.TestCase):
    def test_large_message(self):
        self.assertRaisesRegex(
            ValueError, "at least zero", lambda: check(int("10"))
        )
