from src.shop import price


def test_price():
    assert price(2, 2, False) == 9
