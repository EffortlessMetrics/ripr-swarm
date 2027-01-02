from types import SimpleNamespace

from app.svc import price


def find(item, currency):
    return {"amount": {"usd": 4, "eur": 3}[currency]}


def test_price_doubles_the_amount():
    assert price(SimpleNamespace(find=find), "tea") == 8
