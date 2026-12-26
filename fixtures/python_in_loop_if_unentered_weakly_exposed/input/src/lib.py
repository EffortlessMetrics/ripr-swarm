def count(xs):
    c = 0
    for x in xs:
        if x < 0:
            c += 11
        c += 1
    return c
