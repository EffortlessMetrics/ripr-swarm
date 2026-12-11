def rounding_by_fmt(format, value):
    result = format % value
    try:
        value = int(result)
    except ValueError:
        value = float(result) + 0.5
    return value
