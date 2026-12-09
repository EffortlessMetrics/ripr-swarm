def _cmp(a, b):
    return (a < b) - (a > b)


class Version:
    def __init__(self, major):
        self.major = major

    def compare(self, other):
        return _cmp(self.major, other.major)

    def __lt__(self, other):
        return self.compare(other) < 0
