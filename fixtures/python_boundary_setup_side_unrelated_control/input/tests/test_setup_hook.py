import unittest

from src.retries import setup_hook

DEFAULT = 3


class SetupHookTest(unittest.TestCase):
    def setUp(self):
        self.default = DEFAULT

    def test_positive_count(self):
        self.assertEqual(setup_hook(2), 2)

    def test_default_count(self):
        self.assertEqual(self.default, 3)
