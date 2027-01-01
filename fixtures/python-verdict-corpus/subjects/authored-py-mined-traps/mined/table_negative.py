def negative_fallback_total(rows, fallback=0):
    """Return the last row total, or the caller's fallback for no rows."""
    if rows:
        return rows[-1]
    return fallback
