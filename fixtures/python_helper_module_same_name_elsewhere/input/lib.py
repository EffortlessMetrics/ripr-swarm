def afterpoint(text):
    pos = text.rfind(".")
    return len(text) - pos - 1
