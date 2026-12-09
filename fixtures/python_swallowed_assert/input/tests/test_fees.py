import contextlib

import pytest

from swallow.fees import dead_fee, raises_fee, suppress_fee


def test_suppress_fee():
    with contextlib.suppress(AssertionError):
        assert suppress_fee(2) == 6


def test_raises_fee():
    with pytest.raises(AssertionError):
        assert raises_fee(2) == 7


def test_dead_fee():
    with pytest.raises(ZeroDivisionError):
        1 / 0
        assert dead_fee(2) == 6
