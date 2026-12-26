class Ledger:
    def __init__(self):
        self.total = 0

    def add(self, amount):
        self.total += amount * 2
        return self.total
