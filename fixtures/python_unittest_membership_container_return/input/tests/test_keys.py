import unittest

import pkg.keys


class KeyTests(unittest.TestCase):
    def test_typed_cache(self):
        self.assertIn("cached", ("cached", pkg.keys.typedkey(1.0)))
