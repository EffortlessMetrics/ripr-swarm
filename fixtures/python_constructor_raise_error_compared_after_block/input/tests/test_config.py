import pytest

from src.config import Config


def test_negative():
    with pytest.raises(ValueError) as err:
        Config(retries=-1)
    assert str(err.value) == "retries must be non-negative"
