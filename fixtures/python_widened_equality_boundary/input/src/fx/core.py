def label(n, unit="B"):
    if n <= 1:
        return "one"
    return f"{n}{unit}"
