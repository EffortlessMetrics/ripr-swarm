from parser import parse


def test_parse_strips_names():
    assert parse(" a=1, b=2") == {"a": "1", "b": "2"}
