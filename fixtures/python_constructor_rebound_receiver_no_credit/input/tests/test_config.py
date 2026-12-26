import pytest

from src.config import Config


def test_negative():
    with pytest.raises(ValueError, match="retries must be non-negative"):
        Config(retries=-1)


def test_kept():
    assert Config(retries=2).retries == 2


def test_zero():
    assert Config(retries=0).retries == 0
