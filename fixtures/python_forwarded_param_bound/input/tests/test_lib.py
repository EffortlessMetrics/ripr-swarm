import io

from src.lib import load


def test_load():
    assert load(io.StringIO('{"one": 1, "two": "two"}')) == {"one": 1, "two": "two"}


def test_load_parse_float():
    assert load(io.StringIO('{"x": 1.5}'), parse_float=str) == {"x": "1.5"}
