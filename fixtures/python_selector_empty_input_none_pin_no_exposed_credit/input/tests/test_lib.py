from src.lib import largest


def test_largest():
    assert largest([1, 5, 3]) == 5
    assert largest([]) is None
