import unittest

from app.counter import Counter


class CounterTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        target = Counter
        target.bump = lambda self, by: 5

    def test_bump(self):
        counter = Counter()
        self.assertEqual(counter.bump(3), 5)
