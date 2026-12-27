from src.limits import clamp


def test_ok():
    x = 3
    assert clamp(x + 2) == "ok"
