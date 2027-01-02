from src.lib import KEPT, tally


def test_tally():
    assert tally([15, 3]) == 1


def test_kept():
    assert [kept([10]) for kept in KEPT] == [1]
