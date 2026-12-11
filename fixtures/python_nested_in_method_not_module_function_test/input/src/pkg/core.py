def render(value):
    return "string" if isinstance(value, str) else "other"


class Box:
    def render(self, value):
        def _name(kind):
            if kind != str:
                return "string"
            return "other"

        return _name(type(value))
