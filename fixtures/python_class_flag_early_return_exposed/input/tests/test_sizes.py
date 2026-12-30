import unittest

from pkg.sizes import size


class SizeTest(unittest.TestCase):
    enabled = True

    def test_one(self):
        if not self.enabled:
            return
        self.assertEqual(size(1), "1 Byte")
