import pytest

from src.lib import price


class Base:
    pytestmark = pytest.mark.skipif(False, reason="offline")


class TestPrice(Base):
    def test_price(self):
        assert price(2) == 6
