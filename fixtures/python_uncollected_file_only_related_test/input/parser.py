def parse(text):
    return dict(split_fields(text))


def split_fields(text):
    pairs = [part.split("=") for part in text.split(",")]
    return [(name, value) for name, value in pairs]
