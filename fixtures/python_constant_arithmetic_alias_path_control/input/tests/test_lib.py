from src.lib import months
from src.lib import months as m

EXPECTED = m(137)


def test_months():
    assert months(31) == 1
    assert EXPECTED == 5
