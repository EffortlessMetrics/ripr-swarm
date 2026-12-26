import unittest

from src.picks import one


class OneTests(unittest.TestCase):
    def test_basic(self):
        self.assertEqual(one(iter(["item"])), "item")

    def test_too_short(self):
        self.assertRaises(ValueError, lambda: one(iter([])))

    def test_too_long_message(self):
        self.assertRaisesRegex(
            ValueError, "got 0, 1, and more", lambda: one(iter(range(5)))
        )
