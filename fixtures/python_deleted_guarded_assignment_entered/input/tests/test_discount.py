from src.cart import apply_discount


def test_discount():
    assert apply_discount(2000) == 1951
