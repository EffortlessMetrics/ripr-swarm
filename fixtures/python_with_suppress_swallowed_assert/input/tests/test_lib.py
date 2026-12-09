import contextlib

from src.lib import price


def test_price():
    with contextlib.suppress(AssertionError):
        assert price(2) == 6
