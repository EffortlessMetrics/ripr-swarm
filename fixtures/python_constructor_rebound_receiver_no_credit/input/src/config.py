class Config:
    def __init__(self, retries=3):
        self.retries = retries
        from src import defaults as self
        if self.retries <= 0:
            raise ValueError("retries must be non-negative")
