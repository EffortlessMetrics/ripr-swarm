import pkg
from pkg import Pricing


def test_below():
    assert Pricing().discount(5_000) == 5_000


def test_above():
    assert Pricing().discount(20_000) == 18_000


def test_at():
    assert Pricing().discount(10_000) == 9_000
