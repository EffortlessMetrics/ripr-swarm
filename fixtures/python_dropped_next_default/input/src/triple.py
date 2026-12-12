from itertools import tee


def pairs3(iterable):
    t1, t2, t3 = tee(iterable, 3)
    next(t3, )
    next(t3, None)
    next(t2, None)
    return zip(t1, t2, t3)
