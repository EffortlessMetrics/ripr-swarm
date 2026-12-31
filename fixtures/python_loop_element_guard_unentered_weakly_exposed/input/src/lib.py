def expand(args):
    out = []
    for arg in args:
        if not arg:
            out.append("*")
            continue
        out.append(arg)
    return out
