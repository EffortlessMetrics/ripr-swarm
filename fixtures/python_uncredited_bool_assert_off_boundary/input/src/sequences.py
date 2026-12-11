def exactly_n(iterable, n, predicate=bool):
    iterator = filter(predicate, iterable)
    if n <= 0:
        if n < -1:
            return False
        for _ in iterator:
            return False
        return True
    return sum(1 for _ in iterator) == n
