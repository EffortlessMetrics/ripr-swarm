def f(xs, strict=False):
    if len(xs) > 2 or strict:
        return 'no'
    return 'ok'
