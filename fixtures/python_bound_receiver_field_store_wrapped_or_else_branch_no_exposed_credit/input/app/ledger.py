class Ledger:
    def __init__(self):
        self.total = 0

    def add(self, amount):
        self.total += (
            amount * 3
        )
        return amount

    def take(self, amount):
        if amount:
            self.total -= amount * 3
        else:
            return self.total
        return amount
