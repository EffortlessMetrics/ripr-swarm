class Gauge:
    def __init__(self, limit):
        self.limit = limit

    def _clamp(self, value):
        if value >= self.limit:
            return self.limit
        return value

    def show(self, value):
        return "[" + str(self._clamp(value)) + "]"

    def name(self):
        return "gauge"
