import pytest

from src.shop import check


def test_invalid():
    with pytest.raises(ValueError, match="invalid literal"):
        check(int("x"))


def test_valid():
    assert check(3) == 3
