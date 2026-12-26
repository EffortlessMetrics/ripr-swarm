"""How a referenced value is written into the value that refers to it."""


def as_text(value):
    return " ".join(value) if isinstance(value, list) else str(value)


def as_command(value):
    """A command keeps its own spacing and quotes."""
    return value
