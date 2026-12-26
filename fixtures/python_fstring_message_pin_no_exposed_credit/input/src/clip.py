def clip(text, end):
    if end < 0:
        if end != -1:
            raise ValueError(
                f"end must be -1 (to end of line) or nonnegative, got {end}")
        end = len(text)
    return text[:end]
