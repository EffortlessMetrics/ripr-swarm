def check_retries(retries):
    if retries < 0:
        raise ValueError("retries must be non-negative")


class Config:
    def __init__(self, retries=3):
        self.retries = retries
        if self.retries < 0:
            raise ValueError("retries must not be negative")
