import unittest

from src.subject import check


class CheckTests(unittest.TestCase):
    def test_large(self):
        self.assertRaisesRegex(BaseException, "too large", lambda: check(int("10")))
