import pytest
from src.lib import schedule


def test_not_ready():
    with pytest.raises(RuntimeError, match="not ready"):
        schedule(None)
