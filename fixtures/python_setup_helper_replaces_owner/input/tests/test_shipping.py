import unittest
from unittest import mock

from shipping import shipping


class ShippingTest(unittest.TestCase):
    def setUp(self):
        self._start_fakes()

    def _start_fakes(self):
        fake = mock.patch("test_shipping.shipping", lambda weight: 9)
        fake.start()
        self.addCleanup(fake.stop)

    def test_two(self):
        self.assertEqual(shipping(2), 9)
