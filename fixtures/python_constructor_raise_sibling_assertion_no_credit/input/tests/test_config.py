import pytest

from src.config import Config


def test_invalid():
    with pytest.raises(ValueError, match="invalid literal"):
        Config(retries=int("x"))


def test_other():
    Config(retries=2)
    with pytest.raises(ValueError, match="invalid literal"):
        int("x")
