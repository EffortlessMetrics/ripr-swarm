class Counter:
    def __init__(self, v):
        self.v = v

    @classmethod
    def parse(cls, text):
        return cls(int(text))

    def bump(self):
        tmp = self.v * 4
        return self.v
