def check(retries):
    if retries < 0:
        raise ValueError("retries must not be negative")
    return retries
