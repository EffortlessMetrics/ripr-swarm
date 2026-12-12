import pytest
from m import price


@pytest.mark.slow
def test_price_table():
    assert all(price(n) >= 0 for n in range(1000))


def test_price():
    assert price(2) == 6
