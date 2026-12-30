import unittest

from src.lib import price


class PriceTest(unittest.TestCase):
    def setUp(self):
        self.skipTest("service not available")

    def test_price(self):
        self.assertEqual(price(2), 6)
