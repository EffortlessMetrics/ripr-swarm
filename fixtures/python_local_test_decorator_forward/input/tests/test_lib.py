from src.lib import price


def disabled(fn):
    def inner():
        return fn()
    return inner


@disabled
def test_price():
    assert price(2) == 6
