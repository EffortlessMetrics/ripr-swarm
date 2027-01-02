class Order:
    def __init__(self, total):
        self.net = total
        self.fee = 0

    @property
    def total(self):
        return self.net + self.fee


def settle(order):
    order.fee = 2
    return order.total * 2
