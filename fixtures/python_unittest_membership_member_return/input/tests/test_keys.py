import unittest

import pkg.keys


class KeyTests(unittest.TestCase):
    def test_typed_cache(self):
        cache = {pkg.keys.typedkey(1): "value"}
        self.assertNotIn(pkg.keys.typedkey(1.0), cache)
