class BadNameError(ValueError):
    pass


def _reason(name):
    if not name.isidentifier():
        return "is not a valid Python name"
    if name == "class":
        return "is a reserved Python word"
    return None


def _check(names):
    for name in names:
        reason = _reason(name)
        if reason:
            raise BadNameError(f"The name {name!r} {reason}.")


def make(names):
    _check(names)
    return list(names)
