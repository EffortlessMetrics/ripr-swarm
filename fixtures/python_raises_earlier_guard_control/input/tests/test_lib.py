import pytest
from src.lib import total


def test_ok():
    assert total(1, 2) == 9


def test_wrong_type():
    with pytest.raises(TypeError, match="Expected an int"):
        total(1, "x")
