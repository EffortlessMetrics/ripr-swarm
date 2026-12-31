class Cached:
    def __init__(self, func, size):
        self.func = func
        self.size = size
        self.values = {}

    def __call__(self, key):
        if key not in self.values:
            self.values[key] = self.func(key)
        return self.values[key]

    def info(self):
        return (self.size, self._used())

    def _used(self):
        return len(self.values)


def cached(func):
    return Cached(func, 8)
