def setup_hook(retries=3):
    if retries <= 0:
        raise ValueError("retries")
    return retries
