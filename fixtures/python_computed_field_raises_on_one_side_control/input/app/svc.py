from typing import NamedTuple


class Total(NamedTuple):
    net: int
    lines: int


def total(price):
    return Total(net=price + 1, lines=1)
