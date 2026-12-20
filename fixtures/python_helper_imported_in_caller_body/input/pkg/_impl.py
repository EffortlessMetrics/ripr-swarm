def _wrapper(func, cache):
    def wrapper(*args):
        key = args
        if key not in cache:
            return cache[key]
        value = func(*args)
        cache[key] = value
        return value

    return wrapper
