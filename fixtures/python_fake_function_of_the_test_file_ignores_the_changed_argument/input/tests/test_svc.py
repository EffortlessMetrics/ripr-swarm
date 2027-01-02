from types import SimpleNamespace

from app.svc import price


def find(item, currency):
    return {"amount": 4}


def test_price_doubles_the_amount():
    assert price(SimpleNamespace(find=find), "tea") == 8
