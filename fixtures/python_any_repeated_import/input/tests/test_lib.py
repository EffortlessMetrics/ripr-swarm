from unittest.mock import ANY

from src.lib import f


def test_f():
    assert f(2) == {"a": ANY}


def test_other():
    from unittest.mock import ANY

    assert 1 == ANY
