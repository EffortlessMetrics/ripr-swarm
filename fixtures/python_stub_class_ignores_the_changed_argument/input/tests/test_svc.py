from app.svc import price


class Api:
    def __init__(self, amount):
        self.amount = amount

    def find(self, item, currency):
        return {"amount": self.amount}


def test_price():
    api = Api(5)

    assert price(api, "tea") == 10
