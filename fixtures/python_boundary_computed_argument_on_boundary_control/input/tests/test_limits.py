from src.limits import clamp


def test_edge():
    x = 1
    assert clamp(x - 2) == "ok"
