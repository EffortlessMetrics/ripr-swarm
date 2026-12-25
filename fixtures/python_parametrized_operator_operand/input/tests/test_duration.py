import pytest

from isodate import Duration

ADD_CASES: list[tuple[Duration, Duration, int]] = [
    (Duration(3), Duration(4), 7),
    (Duration(11), Duration(4), 15),
]


@pytest.mark.parametrize("left, right, months", ADD_CASES)
def test_add(left: Duration, right: Duration, months: int):
    assert left + right == months
