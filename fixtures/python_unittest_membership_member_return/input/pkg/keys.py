def typedkey(*args):
    return args + tuple(map(type, args[1:]))
