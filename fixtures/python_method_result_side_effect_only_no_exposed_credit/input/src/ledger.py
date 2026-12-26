class Ledger:
    def __init__(self):
        self.total = 0

    @classmethod
    def start(cls):
        return cls()

    def add(self, amount):
        self.total += amount * 2
        return amount
