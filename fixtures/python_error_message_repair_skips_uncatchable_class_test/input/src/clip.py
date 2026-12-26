def clip(text, end):
    if end < -1:
        raise ValueError(f"end must be -1 or a non-negative index, got {end}")
    if end > len(text):
        raise IndexError("past the painted region")
    return text[:end] if end >= 0 else text
