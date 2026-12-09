import unittest

from src.size import is_small


class HelperMixin:
    def check(self, value):
        self.assertTrue(value)


class MixedTests(HelperMixin, unittest.TestCase):
    def test_helper(self):
        self.check(True)


class SizeTests(unittest.TestCase):
    def test_limit(self):
        self.assertTrue(is_small(3))
