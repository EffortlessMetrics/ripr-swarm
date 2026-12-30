import pytest

from src.shipping import shipping_fee


@pytest.mark.parametrize(
    "enabled, total, expected",
    [
        (False, 100, 5),
        (True, 101, 0),
    ],
)
def test_shipping_fee(enabled, total, expected):
    if enabled:
        assert shipping_fee(total) == expected
