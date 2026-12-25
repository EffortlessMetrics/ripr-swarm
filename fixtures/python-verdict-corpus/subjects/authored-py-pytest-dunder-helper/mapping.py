class Cache:
    def __init__(self):
        self.data = {}

    def __setitem__(self, key, value):
        self.data[key] = self._stored(value)

    def _stored(self, value):
        return value + 1


def plain_helper(value):
    return value + 3
