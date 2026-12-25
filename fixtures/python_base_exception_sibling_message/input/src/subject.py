def check(x):
    if x < 0:
        raise BaseException("negative value: must be at most zero")
    if x > 9:
        raise BaseException("too large")
    return x
