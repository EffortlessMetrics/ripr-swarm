import pytest

from src.lib import price


@pytest.fixture
def db():
    pytest.skip("no database in this environment")


def test_price():
    assert price(2) == 6
