from unittest import TestCase

from src.lib import valid_len


class ValidLenTests(TestCase):
    def test_valid_len(self):
        self.assertTrue(valid_len("a" * 63))
        self.assertFalse(valid_len("a" * 64))
