LOG = []


def tick(hours, n):
    LOG.append(n + 1)
    return hours + n


def dump():
    return list(LOG)


def total():
    return len(dump()) * 2
