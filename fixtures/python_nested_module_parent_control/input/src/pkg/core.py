def render(value):
    def _name(kind):
        if kind != str:
            return "string"
        return "other"

    return _name(type(value))
