from src.cookies import parse_cookie


def test_parse_cookie():
    assert parse_cookie("a=1; b=2") == {"a": "1", "b": "2"}
