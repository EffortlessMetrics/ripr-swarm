from unittest import TestCase

from src.lib import at_least


class AtLeastTests(TestCase):
    def test_small(self):
        self.assertFalse(at_least([], 1))

    def test_boundary(self):
        self.assertTrue(at_least([1, 2], 2))
