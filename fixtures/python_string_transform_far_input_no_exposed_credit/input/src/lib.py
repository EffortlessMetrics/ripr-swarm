def canonicalize(name):
    value = name.lower().replace("_", "+").replace(".", "-")
    return value
