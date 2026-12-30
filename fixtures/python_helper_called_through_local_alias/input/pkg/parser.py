def parse_escape(src, pos):
    if src[pos] == "n":
        return pos + 2, "\n"
    return pos + 1, src[pos]


def parse_escape_multiline(src, pos):
    return pos + 1, src[pos]


def parse_str(src, multiline):
    if multiline:
        parse_escapes = parse_escape_multiline
    else:
        parse_escapes = parse_escape
    pos, value = parse_escapes(src, 0)
    return value


def loads(src):
    return parse_str(src, False)
