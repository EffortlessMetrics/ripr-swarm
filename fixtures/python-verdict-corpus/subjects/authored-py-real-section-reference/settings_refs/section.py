"""One section of a settings file."""


class Section:
    def __init__(self, name, values):
        self.name = name
        self._values = values

    def raw(self, key):
        return self._values[key]

    def load(self, key):
        value = self._values[key]
        return value.split() if key == "command" else value

    def env_lines(self):
        return [line.strip() for line in self._values["env"].splitlines() if line.strip()]
