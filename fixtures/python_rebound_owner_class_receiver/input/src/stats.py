class Stats:
    def __init__(self):
        self.writes = 0

    def record(self, value):
        self.writes += 2
        return value
