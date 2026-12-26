def join(items):
    names = [str(item) for item in items]
    if len(names) == 1:
        return names[-1]
    return ", ".join(names)
