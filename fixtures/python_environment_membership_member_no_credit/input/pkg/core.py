import os


def disabled():
    value = os.environ.get("PKG_DISABLED", "")
    return value.casefold() in {"1", "true"}
