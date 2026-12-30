import m


def test_price():
    m.label = "x"
    assert m.price(2) == 6
