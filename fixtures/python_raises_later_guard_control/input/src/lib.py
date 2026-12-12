def total(a, b):
    limit = a + 3
    if b > limit:
        raise ValueError("over the limit")
    return b
