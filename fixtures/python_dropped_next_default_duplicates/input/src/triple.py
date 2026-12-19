def drain(iterable):
    it = iter(iterable)
    next(it, None)
    next(it, None)
    next(it, )
    return "drained"
