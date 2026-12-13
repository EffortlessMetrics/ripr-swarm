from unittest.mock import MagicMock

from m import A


def test_make():
    a = A()
    a.make = MagicMock(return_value=6)
    assert a.make(2) == 6
