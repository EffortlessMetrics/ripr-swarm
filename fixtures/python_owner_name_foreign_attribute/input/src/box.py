class Box:
    def render(self, value):
        kind = type(value)
        if kind != str:
            return "other"
        return "string"
