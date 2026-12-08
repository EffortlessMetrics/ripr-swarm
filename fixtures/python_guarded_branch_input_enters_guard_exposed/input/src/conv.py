def to_bool(val):
    if isinstance(val, str):
        val = val.upper()
    if val in ("true", "on", "1", True):
        return True
    if val in ("false", "off", "0", False):
        return False
    raise ValueError("Cannot convert value to bool")
