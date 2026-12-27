from src.lib import floor_at_zero


def test_a_positive_amount_is_kept():
    assert floor_at_zero(5) == 5
