import pytest

from src.lib import total


def test_ok():
    assert total(1, 2)


def test_over_limit():
    with pytest.raises(ValueError, match="over the limit"):
        total(1, 5)
