from src.shop import total


def test_total():
    assert total([1, 2, 3], 2) == 6
    assert total([1, 2, 3], 3) == -1
