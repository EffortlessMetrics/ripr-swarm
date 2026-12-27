class Limit:
    def __init__(self, size=3):
        self.size = size
        if self.size <= 0:
            raise ValueError("size must be positive")
