import pytest
from src.lib import distance


def test_distance():
    with pytest.warns(DeprecationWarning, match="negative values will raise"):
        assert distance(-3) == 3
