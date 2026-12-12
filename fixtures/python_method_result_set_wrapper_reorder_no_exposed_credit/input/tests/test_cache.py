import unittest

from src.cache import Cache


class CacheTest(unittest.TestCase):
    def test_expire(self):
        cache = Cache()
        items = cache.expire(3)
        self.assertEqual({1, 2}, set(items))
