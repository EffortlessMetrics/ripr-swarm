def one(items, too_short=None):
    it = iter(items)
    for first in it:
        for second in it:
            raise ValueError(f"got {first!r}, {second!r}, and more")
        return first
    if too_short is not None:
        raise too_short
    raise ValueError("too few items (expected 2)")
