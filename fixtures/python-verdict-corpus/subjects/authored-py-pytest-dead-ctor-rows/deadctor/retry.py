class Retry:
    def __init__(self, count=3):
        self.count = count
        if self.count <= 0:
            raise ValueError("count must be positive")
