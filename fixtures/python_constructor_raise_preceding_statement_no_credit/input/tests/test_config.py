import pytest

from src.config import Config, check_retries


def test_negative():
    with pytest.raises(ValueError, match="retries must be non-negative"):
        check_retries(-1); Config(retries=-1)
