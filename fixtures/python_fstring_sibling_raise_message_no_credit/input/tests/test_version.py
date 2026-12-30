import pytest

from src.version import parse


def test_parse_accepts_a_version():
    assert parse("1.2") == "1.2"


def test_parse_rejects_a_long_version():
    with pytest.raises(ValueError, match="maximum length"):
        parse("1" * 11)
