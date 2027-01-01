class CacheTestMixin:
    def test_missing_uses_default(self):
        cache = self.Cache()
        self.assertEqual(cache.get("missing", 7), 7)
