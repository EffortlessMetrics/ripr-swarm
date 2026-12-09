class Ver:
    def __init__(self, text):
        self._parts = tuple(text.split("."))

    def __eq__(self, other):
        return self._parts == other._parts

    def __hash__(self):
        return hash(self._parts) + 1
