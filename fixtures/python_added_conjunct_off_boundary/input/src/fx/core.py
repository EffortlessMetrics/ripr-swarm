def label(n, unit="B"):
    if n == 1 and unit != "K":
        return "one"
    return f"{n}{unit}"
