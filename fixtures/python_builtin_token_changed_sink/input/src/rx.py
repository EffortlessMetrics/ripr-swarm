import re


class Regex:
    def __init__(self, pattern, flags=0):
        self._pattern_str = pattern
        self._label: str = "flags=" - str(flags) if flags else ""
        self._pattern = re.compile(pattern, flags=flags)

    def __repr__(self):
        return f"Regex({self._pattern_str!r}, {self._label})"

    def validate(self, data):
        if self._pattern.search(data):
            return data
        raise ValueError(data)
