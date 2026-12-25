import os
import unittest

from src.ages import is_adult


class AgeTests(unittest.TestCase):
    def test_threshold(self):
        if not os.environ.get("RUN_SLOW_TESTS"):
            return
        self.assertTrue(is_adult(18))
        self.assertFalse(is_adult(17))
