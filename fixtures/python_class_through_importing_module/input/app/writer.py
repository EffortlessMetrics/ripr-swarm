class Writer:
    def __init__(self):
        self.parts = []

    def is_full(self, limit):
        return len(self.parts) > limit
