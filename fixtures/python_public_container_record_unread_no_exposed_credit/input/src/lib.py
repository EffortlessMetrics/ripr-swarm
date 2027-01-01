class Clock:
    def __init__(self, hours):
        self.hours = hours
        self.seen = []

    def tick(self, n):
        self.seen.append(n + 1)
        return self.hours + n

    def count(self):
        return len(self.seen)

    def total(self):
        return self.count() * 2
