import unittest

from src.lib import months


class TestMonths(unittest.TestCase):
    def setUp(self):
        self.big = months(137)

    def test_months(self):
        self.assertEqual(months(31), 1)
        self.assertEqual(self.big, 5)
