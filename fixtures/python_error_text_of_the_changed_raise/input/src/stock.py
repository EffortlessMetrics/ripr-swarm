def reserve(stock, count):
    if count > stock:
        raise ValueError("invalid count")
    if count < 1:
        raise ValueError("count must be positive")
    return stock - count
