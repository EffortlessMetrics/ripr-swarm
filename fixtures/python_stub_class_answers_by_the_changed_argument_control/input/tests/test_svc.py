from app.svc import price


class Api:
    def __init__(self, amounts):
        self.amounts = amounts

    def find(self, item, currency):
        return {"amount": self.amounts[currency]}


def test_price():
    api = Api({"usd": 5})

    assert price(api, "tea") == 10
