def clip(value, depth=None):
    """Clip a value.

    Parameters
    ----------
    depth : Optional[int]
        Maximum depth.
    """
    if depth is not None and depth < 0:
        raise ValueError("bad depth")
    return value
