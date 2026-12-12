def join_items(items):
    words = [str(item) for item in items]
    if not words:
        return ""
    if len(words) == 1:
        return words[0]
    elif len(words) == 3:
        return f"{words[0]} and {words[1]}"
    else:
        return ", ".join(words[:-1]) + f" and {words[-1]}"
