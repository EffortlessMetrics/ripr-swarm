from unittest.mock import Mock

from app.svc import price


def test_price():
    api = Mock()
    api.fetch.return_value = {"amount": 5}

    assert price(api, "tea") == 10
