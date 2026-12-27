from src.lib import floor_at_zero


def test_a_positive_amount_is_kept():
    assert floor_at_zero(5) == 5


def test_a_negative_amount_is_raised():
    assert floor_at_zero(-3) == 0
