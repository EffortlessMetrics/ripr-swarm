import pytest

from src.lib import price


class TestPrice:
    pytestmark = pytest.mark.skip(reason="backend retired")

    def test_price(self):
        assert price(2) == 6
