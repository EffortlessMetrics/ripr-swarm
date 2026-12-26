def _paint(text, end):
    if text.startswith("<"):
        raise ValueError(f"Cursor left movement at {end}")
    if end >= len(text) + 9:
        raise IndexError("end past the painted region")
    return text[:end]


def clip(text, end):
    if end < -1:
        raise ValueError(f"end must be -1 or a nonnegative index, got {end}")
    return _paint(text, end)
