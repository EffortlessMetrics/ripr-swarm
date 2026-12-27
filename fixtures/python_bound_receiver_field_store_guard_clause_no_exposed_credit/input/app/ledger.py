class Ledger:
    def __init__(self):
        self.total = 0

    def add(self, amount):
        if amount > 100:
            return self.total
        self.total += amount * 3
        return amount
