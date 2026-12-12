def is_named(name: str) -> bool:
    if name == "":
        return False
    return name.startswith("a") or name.endswith("y")
