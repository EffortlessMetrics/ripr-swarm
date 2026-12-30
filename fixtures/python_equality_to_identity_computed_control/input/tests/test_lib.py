from src.lib import truncate


def test_truncate():
    assert truncate("".join(["bu", "ild"])) == 1
