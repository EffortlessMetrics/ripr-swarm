from functools import partial

from src.cookies import parse_cookie

first = partial(parse_cookie, limit=1)


def test_parse_cookie():
    assert parse_cookie("a=1; b=2") == {"a": "1", "b": "2"}


def test_first():
    assert first("a=1; b=2; c=3") == {"a": "1", "b": "2"}
