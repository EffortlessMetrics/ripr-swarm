from typing import overload


@overload
def total(prices: dict) -> int: ...
@overload
def total(prices: list | tuple) -> int: ...
def total(prices):
    return sum(prices)
