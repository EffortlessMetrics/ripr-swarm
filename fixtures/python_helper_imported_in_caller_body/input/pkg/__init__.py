def cached(cache, info=None):
    from ._impl import _wrapper

    def decorator(func):
        return _wrapper(func, cache, info)

    return decorator
