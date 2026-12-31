from src.lib import Cart


def test_is_large():
    assert Cart(1000).is_large(3) is False
