from src.pricing import price
from tests.support import TestCase


class PriceChecks(TestCase):
    def test_price(self):
        self.assertEqual(price(2), 6)


class TestPrices(PriceChecks):
    pass
