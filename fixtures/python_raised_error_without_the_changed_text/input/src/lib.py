def is_address(text):
    return text.count(":") > 1


def look_up(names, host):
    if host not in names:
        raise LookupError(f"{host!r} not found in {names}")


def check_host(names, host):
    plain = host.strip("[]x")
    if is_address(plain):
        host = plain
    look_up(names, host)
