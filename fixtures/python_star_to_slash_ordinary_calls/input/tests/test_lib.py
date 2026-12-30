from src.lib import load


def test_load():
    assert load("1") == 1.0
    assert load("1", kind=int) == 1
