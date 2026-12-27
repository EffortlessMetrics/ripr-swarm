import pytest

from src.config import Config


def test_invalid():
    with pytest.raises(ValueError, match="invalid literal"):
        Config(retries=int("x"))
