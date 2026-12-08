import unittest

from src.size import is_small



class SizeTests(unittest.TestCase):
    def test_limit(self):
        self.assertTrue(is_small(10))
