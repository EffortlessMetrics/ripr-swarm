from src.lib import f
from unittest.mock import ANY

def test_direct():
    assert f(2) == [ANY]
