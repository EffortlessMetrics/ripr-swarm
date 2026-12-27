def total(a, b):
    if not isinstance(b, int):
        raise TypeError("Expected an int")
    result = a + b
    scaled = result * 3
    return scaled
