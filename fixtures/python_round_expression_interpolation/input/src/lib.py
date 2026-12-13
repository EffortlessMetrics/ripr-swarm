def pretty_size(size: int) -> str:
    if size < 1024:
        return f"{size} bytes"
    elif size < 1024**2:
        return f"{round(size / 1024, 2)} KB"
    else:
        return f"{round(size / 1024 / 1024, 0)} MB"
