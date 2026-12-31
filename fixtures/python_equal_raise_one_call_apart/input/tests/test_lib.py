import pytest

from src.lib import checked


def test_a_negative_amount_is_refused():
    with pytest.raises(ValueError, match="negative amount"):
        checked(-10)


def test_zero_is_an_amount():
    assert checked(0) == 0.0
