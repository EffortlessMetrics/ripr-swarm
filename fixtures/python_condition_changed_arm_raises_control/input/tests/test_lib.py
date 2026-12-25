import pytest
from src.lib import schedule


def test_bad_delay():
    with pytest.raises(ValueError, match="bad delay"):
        schedule(7, 1)
