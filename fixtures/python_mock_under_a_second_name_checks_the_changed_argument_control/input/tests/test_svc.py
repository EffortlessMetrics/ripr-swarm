from unittest.mock import Mock

from app.svc import price


def test_price_doubles_the_amount():
    api: Mock = Mock()
    find = api.find
    find.return_value = {"amount": 4}
    assert price(api, "tea") == 8
    find.assert_called_once_with("tea", currency="usd")
