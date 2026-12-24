from src.lib import months

EXPECTED = months(137)


def test_months():
    assert months(31) == 1
    assert EXPECTED == 5
