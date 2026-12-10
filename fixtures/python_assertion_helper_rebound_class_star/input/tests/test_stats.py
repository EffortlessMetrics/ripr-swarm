from src.stats import Stats
from tests.other import *


def check_writes(obj, want):
    assert obj.writes == want


def test_writes():
    stats = Stats()
    stats.record_write()
    check_writes(stats, 0)
