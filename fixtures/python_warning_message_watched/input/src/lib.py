import warnings


def distance(value):
    if value < 0:
        warnings.warn(
            "negative values will raise",
            DeprecationWarning,
        )
    return abs(value)
