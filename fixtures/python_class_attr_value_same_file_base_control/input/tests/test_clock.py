from src.clock import Clock


def test_years():
    assert Clock(48).years(24) == 2
