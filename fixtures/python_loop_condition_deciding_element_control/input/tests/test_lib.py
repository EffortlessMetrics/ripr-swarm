from src.lib import tally


def test_tally():
    assert tally([15, 10]) == 2
