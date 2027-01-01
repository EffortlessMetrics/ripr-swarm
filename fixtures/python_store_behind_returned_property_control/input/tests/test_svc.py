from app.svc import Order, settle


def test_settle():
    order = Order(4)
    assert settle(order) == 12
