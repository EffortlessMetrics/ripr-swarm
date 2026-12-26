from src.shop import price

def test_price():
    assert price(100, undefined_name) == 'low'
