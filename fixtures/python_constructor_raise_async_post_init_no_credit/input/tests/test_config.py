import pytest

from src.config import Config


def test_negative():
    with pytest.raises(ValueError, match="retries must be non-negative"):
        Config(retries=-1)
