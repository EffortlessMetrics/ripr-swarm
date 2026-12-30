import io

from src.lib import load


def test_load():
    assert load(io.StringIO('{"one": 1, "two": "two"}')) == {"one": 1, "two": "two"}
