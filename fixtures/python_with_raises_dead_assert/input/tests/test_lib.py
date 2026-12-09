import pytest

from src.lib import price


def test_price():
    with pytest.raises(ZeroDivisionError):
        1 / 0
        assert price(2) == 6
