import unittest

from src.shop import Cache


class CacheTest(unittest.TestCase):
    def test_expire(self):
        cache = Cache(1)
        cache.expire(1, 3)
        self.assertEqual([], cache.expire(3, 3))
