class Box:
    def __init__(self, spec):
        self.spec = spec

    def label(self):
        return self.spec + "!"
