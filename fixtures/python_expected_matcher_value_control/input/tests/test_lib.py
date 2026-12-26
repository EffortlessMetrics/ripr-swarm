from src.lib import price


class Six:
    def __eq__(self, other):
        return other == 6


def test_price():
    assert price(2) == Six()
