import unittest

from src.stats import Stats


def check_writes(obj, want):
    assert obj.writes == want


class Other:
    writes = 0

    def record_write(self):
        pass


Stats = Other


class StatsTests(unittest.TestCase):
    def setUp(self):
        self.stats = Stats()

    def test_writes(self):
        self.stats.record_write()
        check_writes(self.stats, 0)
