from src.lib import at_least


def test_small():
    assert not at_least([], 1)


def test_large():
    assert not at_least([], 5)
