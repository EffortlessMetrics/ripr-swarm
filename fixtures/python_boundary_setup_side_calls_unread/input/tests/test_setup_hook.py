import unittest

from src.retries import setup_hook


class SetupHookTest(unittest.TestCase):
    def setUp(self):
        self.zero = setup_hook(0)

    def test_positive_count(self):
        self.assertEqual(setup_hook(2), 2)

    def test_zero_count(self):
        self.assertEqual(self.zero, 0)
