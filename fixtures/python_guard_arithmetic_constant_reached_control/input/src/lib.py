KB = 1024
MB = 1024**2
GB = 1024**3


def unit(size):
    if size < KB:
        return "B"
    elif size < MB:
        return "KB"
    elif size < GB:
        return "MB"
    else:
        return "GiB"
