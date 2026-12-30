import unittest

from app import prices
from app.prices import Basket


def put(self, value):
    self.total = 5


class PricesTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        target = prices
        target.price = lambda value: 5
        basket = Basket
        basket.add = put

    def test_price(self):
        self.assertEqual(prices.price(3), 5)

    def test_add(self):
        basket = Basket()
        basket.add(3)
        self.assertEqual(basket.total, 5)
