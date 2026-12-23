from cart import Cart
from rates import Monthly


def test_monthly():
    plan = Monthly()
    assert plan.label() == "monthly"
    assert Cart().total() == 0
