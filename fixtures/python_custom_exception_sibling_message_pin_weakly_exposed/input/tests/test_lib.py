import pytest
from src.lib import ParseError, parse


def test_empty():
    with pytest.raises(ParseError, match="Empty document"):
        parse(" ".strip())
