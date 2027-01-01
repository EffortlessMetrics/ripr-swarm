class Box:
    def __init__(self, size):
        self.size = size

    def __setstate__(self, state):
        self.__dict__.update(state)


def cached(cache):
    if cache is None:
        raise TypeError("cache must not be None here")
    if not callable(cache):
        raise TypeError("cache must be callable")
    return cache
