import pytest

from src.convert import to_bool


def test_truthy():
    assert to_bool("on")


def test_unknown_word():
    with pytest.raises(ValueError, match="Cannot convert value to bool"):
        to_bool("maybe")
