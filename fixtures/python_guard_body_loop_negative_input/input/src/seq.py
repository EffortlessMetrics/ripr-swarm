def nth(pool, index):
    n = len(pool)
    if index < 0:
        index = n
    if not 0 <= index < n:
        raise IndexError
    return pool[index]
