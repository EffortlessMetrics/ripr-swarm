from unittest import TestCase

from src.sequences import exactly_n


class ExactlyNTests(TestCase):
    def test_false(self):
        self.assertFalse(exactly_n([True], -1))
        self.assertFalse(exactly_n([], -1))

    def test_empty(self):
        self.assertTrue(exactly_n([], 0))
        self.assertFalse(exactly_n([], 1))
