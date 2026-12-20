def _wrapper(func, cache, info=None):
    if info is None:
        cache["info"] = info
    return func
