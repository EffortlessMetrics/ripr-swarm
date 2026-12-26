from demo.checkout_route import checkout


def test_checkout():
    checkout(coupon_expired=True)
