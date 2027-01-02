from unittest.mock import Mock

from app.svc import price


def test_price():
    api = Mock()
    api.find.return_value = {"amount": 5}

    assert price(api, "tea") == 10
