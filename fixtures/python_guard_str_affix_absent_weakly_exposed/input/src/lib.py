def language(path):
    if path.endswith((".py", ".pyi")):
        return "Python"
    if path.startswith("docs/"):
        return "text"
    return "other"
