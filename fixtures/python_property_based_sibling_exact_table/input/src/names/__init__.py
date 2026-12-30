def canonicalize(name):
    value = name.lower().replace(".", "_").replace(".", "-")
    return value


def default_name():
    return "Default_Pkg"
