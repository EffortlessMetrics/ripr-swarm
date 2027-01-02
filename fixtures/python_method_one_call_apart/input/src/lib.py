class Cart:
    def __init__(self, limit):
        self.limit = limit

    def is_large(self, total):
        return total + 1 >= self.limit
