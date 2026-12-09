import pytest
from src.lib import ParseError, parse


def test_empty():
    with pytest.raises(ParseError, match="Empty document"):
        parse("")


def test_missing_newline():
    with pytest.raises(ParseError, match="Expected newline"):
        parse("a=1")
