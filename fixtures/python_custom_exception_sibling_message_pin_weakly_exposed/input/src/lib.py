class ParseError(ValueError):
    pass


def parse(src):
    if src == "":
        raise ParseError("Empty document")
    if not src.endswith("\n"):
        raise ParseError("expected newline at end of document")
    return src.strip().split("=")
