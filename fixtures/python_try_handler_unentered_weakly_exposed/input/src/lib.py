def to_int(s):
    try:
        r = int(s)
    except ValueError:
        r = -2
    return r
