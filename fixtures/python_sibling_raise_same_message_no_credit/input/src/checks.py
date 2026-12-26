def check(x):
    if x < 0:
        raise ValueError("negative value: must be at most zero")
    if x > 9:
        raise ValueError("negative value: must be at least zero")
    return x
