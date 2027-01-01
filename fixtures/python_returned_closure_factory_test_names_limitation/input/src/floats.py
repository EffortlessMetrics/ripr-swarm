def make_safe(parse_float):
    if parse_float is float:
        return float

    def safe(x):
        v = parse_float(x)
        if isinstance(v, (dict,)):
            raise ValueError("parse_float must not return dicts or lists")
        return v

    return safe
