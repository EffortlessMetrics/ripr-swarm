def expand(args):
    out = []
    for arg in args:
        if not arg:
            continue
        out.append(arg.upper())
    return out
