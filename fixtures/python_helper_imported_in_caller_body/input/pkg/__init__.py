def cached(cache):
    from ._impl import _wrapper

    def decorator(func):
        return _wrapper(func, cache)

    return decorator
