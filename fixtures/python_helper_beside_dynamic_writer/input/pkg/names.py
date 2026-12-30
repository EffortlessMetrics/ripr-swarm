_OBJ_SETATTR = object.__setattr__


def invalid_reason(name):
    if name == "__debug__":
        return "is reserved by Python"
    return None


def check(names):
    for name in names:
        if reason := invalid_reason(name):
            raise ValueError(f"{name} {reason}")
    return len(names)
