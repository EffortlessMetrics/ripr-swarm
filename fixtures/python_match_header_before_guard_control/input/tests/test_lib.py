from src.lib import clamp


def test_clamp_above():
    assert clamp(8, 4) == 0


def test_clamp_below():
    assert clamp(3, 4) == 5
