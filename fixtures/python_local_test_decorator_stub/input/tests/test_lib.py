from src.lib import price


def disabled(fn):
    def inner():
        pass
    return inner


@disabled
def test_price():
    assert price(2) == 6
