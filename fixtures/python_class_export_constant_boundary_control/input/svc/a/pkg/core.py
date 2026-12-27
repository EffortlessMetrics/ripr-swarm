LIMIT = 10_000


class Pricing:
    def discount(self, amount):
        if amount >= LIMIT:
            return amount - amount // 10
        return amount
