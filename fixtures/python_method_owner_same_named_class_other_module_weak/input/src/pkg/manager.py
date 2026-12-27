class Manager:
    def __init__(self, name):
        self.name = name
        self.blocked = []

    def is_blocked(self, n):
        return len(self.blocked) > n
