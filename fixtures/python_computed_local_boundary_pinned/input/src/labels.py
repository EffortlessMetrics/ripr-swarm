def label(value):
    text = value.strip()
    if len(text) < 3:
        return "short"
    return text
