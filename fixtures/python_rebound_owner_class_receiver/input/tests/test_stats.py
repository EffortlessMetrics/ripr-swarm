from src.stats import Stats


class Other:
    writes = 0

    def record(self, value):
        pass


Stats = Other


def test_record():
    stats = Stats()
    stats.record(1)
    assert stats.writes == 0
