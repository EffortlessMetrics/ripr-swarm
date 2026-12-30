import re


def _render(value, pattern):
    def repl(match):
        if match.group(0) == "%d":
            return "%03d" % value
        return match.group(0)

    return re.sub("%d|%%", repl, pattern)


def render(value, pattern):
    return _render(value, pattern)
