from src.lib import Box


def test_dump():
    assert Box().dump(2) == "aa"
