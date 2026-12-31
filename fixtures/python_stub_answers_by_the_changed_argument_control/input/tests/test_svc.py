from unittest.mock import Mock

from app.svc import price


def test_price():
    api = Mock()
    api.fetch.side_effect = lambda item, currency: {"usd": {"amount": 5}}[currency]

    assert price(api, "tea") == 10
