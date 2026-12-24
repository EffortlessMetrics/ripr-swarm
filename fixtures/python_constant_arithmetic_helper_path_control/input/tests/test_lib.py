from src.lib import months


def twice(d):
    return 2 * months(d)


def test_months():
    assert months(31) == 1
    assert twice(137) == 10
