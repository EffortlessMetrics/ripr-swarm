from src.shop import price
import pytest

@pytest.mark.parametrize('expected', [pytest.param('low', id=missing)])
def test_price(expected):
    assert price(100, 1) == expected
