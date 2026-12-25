import pytest

from src.loader import find_root


def test_loader():
    with pytest.raises(ValueError, match="the loader understands"):
        find_root("res", "templates", [])
