class Base:
    def describe(self):
        return type(self).__name__


class Config(Base):
    def __init__(self, retries=3):
        self.retries = retries
        if self.retries <= 0:
            raise ValueError("retries must be non-negative")
