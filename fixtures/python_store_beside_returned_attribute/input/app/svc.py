from dataclasses import dataclass


@dataclass
class Order:
    total: int
    tries: int = 0


def settle(order):
    order.tries = 2
    return order.total * 2
