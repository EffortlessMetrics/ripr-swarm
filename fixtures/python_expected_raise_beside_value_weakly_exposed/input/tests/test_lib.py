import pytest

from src.lib import clamp


def test_clamp():
    with pytest.raises(TypeError):
        clamp("a", 5)
    assert clamp(4, 5) == 4
