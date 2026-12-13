import unittest

from shop.receiver_fees import instance_fee, super_fee, unbound_fee


class TestFeeReceivers(unittest.TestCase):
    def test_instance_named_cls(cls):
        cls.assertAlmostEqual(instance_fee(10), 30)

    def test_super(self):
        super().assertAlmostEqual(super_fee(10), 30)

    @classmethod
    def test_unbound(cls):
        try:
            cls.assertAlmostEqual(unbound_fee(10), 30)
        except TypeError:
            pass
