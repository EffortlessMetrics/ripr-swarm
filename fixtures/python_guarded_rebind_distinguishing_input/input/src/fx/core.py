def label(n, unit="B"):
    if unit == "K":
        n = n // 1024
    if n <= 1:
        return "one"
    return f"{n}{unit}"
