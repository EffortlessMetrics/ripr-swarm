import pytest

from src.loader import find_root


def test_loader():
    with pytest.raises(ValueError, match="could not find a 'templates' directory"):
        find_root("res", "templates", ["a"])
