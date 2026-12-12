class Counter:
    def __init__(self, v):
        self.v = v

    @classmethod
    def parse(cls, text):
        return cls(int(text))

    def step(self):
        return self.v * 2
