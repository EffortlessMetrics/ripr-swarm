class PositiveCache:
    def __init__(self):
        self.data = {}

    def get(self, key, default=None):
        if key in self.data:
            return self.data[key]
        return default


class PositiveOther:
    def get(self, key, default=None):
        return default
