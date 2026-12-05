from verlib.errors import InvalidVersion


def parse_release(text):
    parts = text.strip().split(".")
    if not all(part.isdigit() for part in parts):
        raise InvalidVersion("invalid version")
    return tuple(int(part) for part in parts)
