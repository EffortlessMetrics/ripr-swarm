from src.lib import months
from tests.helpers import BIG


def test_months():
    assert months(31) == 1
    assert BIG == 5
