import pytest
from m import price


@pytest.mark.slow
def test_price():
    assert price(2) == 6
