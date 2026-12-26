import pytest

from verlib.errors import InvalidVersion
from verlib.version import parse_release


def test_rejects_letters():
    with pytest.raises(InvalidVersion, match="invalid version"):
        parse_release("1.x")


def test_parses_digits():
    assert parse_release("1.2") == (1, 2)
