def display_name(name, fallback):
    if name is not None and name.strip():
        return "member"
    return fallback
