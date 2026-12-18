class Ledger:
    def __init__(self):
        self.log = []

    def add(self, amount):
        self.log.append(amount * 2)
        return self.log
