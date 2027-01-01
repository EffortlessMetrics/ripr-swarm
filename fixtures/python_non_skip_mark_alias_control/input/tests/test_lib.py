import pytest

from src.lib import price

slow = pytest.mark.slow


@slow
def test_price():
    assert price(2) == 6
