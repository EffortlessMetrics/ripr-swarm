import pytest

from src.lib import price


@pytest.fixture
def db():
    return 1


def test_price(db):
    assert price(2) == 6
