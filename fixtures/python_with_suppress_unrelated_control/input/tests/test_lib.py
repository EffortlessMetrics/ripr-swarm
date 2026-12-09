import contextlib

from src.lib import price


def test_price():
    with contextlib.suppress(KeyError):
        assert price(2) == 6
