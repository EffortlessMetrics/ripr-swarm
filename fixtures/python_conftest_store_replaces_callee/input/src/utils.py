def norm(text):
    return text.strip().upper()


def kind(text):
    if "INT" in norm(text):
        return "int"
    return "str"
