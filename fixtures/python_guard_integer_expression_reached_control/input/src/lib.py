def unit(size):
    if size < 1024:
        return "B"
    elif size < 1024**2:
        return "KB"
    elif size < 1024**3:
        return "MB"
    else:
        return "GiB"
