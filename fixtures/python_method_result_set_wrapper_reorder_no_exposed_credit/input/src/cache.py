class Cache:
    def __init__(self):
        self.entries = {1: 10, 2: 20}

    def expire(self, limit):
        keys = sorted(self.entries, reverse=True)
        return [key for key in keys if key < limit]
