from src.lib import find


def test_find():
    assert find([1, 2], 9) == -1
