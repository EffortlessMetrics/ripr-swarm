import unittest

from mined.cache_positive import PositiveCache, PositiveOther

from . import CacheTestMixin


class PositiveCacheTest(unittest.TestCase, CacheTestMixin):
    Cache = PositiveCache


class PositiveOtherTest(unittest.TestCase):
    def test_other_get(self):
        self.assertEqual(PositiveOther().get("missing", 7), 7)


if __name__ == "__main__":
    unittest.main()
