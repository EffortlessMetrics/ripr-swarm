def rounding_by_fmt(format, value):
    result = format % value
    try:
        value = int(result)
    except ValueError:
        value = float(result) + 1e-9
    return value
