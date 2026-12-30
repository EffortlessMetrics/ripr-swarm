class Gauge:
    def __init__(self, limit):
        self.limit = limit

    def show(self, value):
        return "<" + str(value) + ">"
