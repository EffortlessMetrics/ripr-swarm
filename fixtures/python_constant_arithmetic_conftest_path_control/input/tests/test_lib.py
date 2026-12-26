from conftest import BIG
from src.lib import months


def test_months():
    assert months(31) == 1
    assert BIG == 5
