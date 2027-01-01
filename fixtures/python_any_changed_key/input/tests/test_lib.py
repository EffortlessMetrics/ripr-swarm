from src.lib import f


def test_f():
    from unittest.mock import ANY

    assert f(2) == {"a": ANY}
