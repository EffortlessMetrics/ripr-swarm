from src.shop import price


def test_price():
    assert price(2, 2, True) == 7
    assert price(5, 2) == 5
