def take(items, size):
    if size < 0:
        raise ValueError(f"size (n) is {size}. Use zero for an empty slice")
    return items[:size]
