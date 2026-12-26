from src.lib import expand


def test_expand():
    assert expand(["a", "b"]) == ["A", "B"]
