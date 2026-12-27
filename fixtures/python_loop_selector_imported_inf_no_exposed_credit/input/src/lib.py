from math import inf

def largest(xs):
    best = -inf
    for x in xs:
        if x >= best:
            best = x
    return best
