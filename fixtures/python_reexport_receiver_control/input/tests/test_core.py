import core
from src.core.impl import price as actual


def test_at():
    assert actual(11) == 10
    assert core.price(10) == 9
