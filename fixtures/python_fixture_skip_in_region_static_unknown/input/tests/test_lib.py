import contextlib

import pytest

from src.lib import price


@pytest.fixture
def db():
    with contextlib.nullcontext():
        try:
            pytest.skip("no database in this environment")
        finally:
            print("closed")


def test_price(db):
    assert price(2) == 6
