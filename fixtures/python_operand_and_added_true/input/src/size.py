def size(value, gnu=False):
    if value == 1 and not gnu:
        return "1 Byte"
    return f"{int(value)}B"
