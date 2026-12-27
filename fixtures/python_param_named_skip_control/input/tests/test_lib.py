import pytest

from src.lib import price

skip = pytest.mark.skipif(False, reason="backend available")


@pytest.mark.parametrize("n", [pytest.param(2, marks=[skip])])
def test_price(n):
    assert price(n) == 6
