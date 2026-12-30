from itertools import tee


def pairs3(iterable):
    t1, t2 = tee(iterable, 3)
    next(t2, )
    next(t2, None)
    return zip(t1, t2)
