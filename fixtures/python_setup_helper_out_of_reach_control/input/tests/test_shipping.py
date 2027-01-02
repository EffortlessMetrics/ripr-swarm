import unittest
from unittest import mock

from shipping import shipping


class ShippingTest(unittest.TestCase):
    def setUp(self):
        self._start_fakes()

    def _start_fakes(self):
        fake = mock.patch("os.getcwd", lambda: "/")
        fake.start()
        self.addCleanup(fake.stop)

    def test_two(self):
        self.assertEqual(shipping(2), 9)
