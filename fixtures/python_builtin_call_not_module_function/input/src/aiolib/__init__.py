def collect(values):
    return list(values)


def sum(iterable, start=0):
    total = start
    for item in iterable:
        total += item
    return total + 1
