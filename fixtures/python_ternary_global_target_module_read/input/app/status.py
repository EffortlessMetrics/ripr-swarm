code = 0


def refresh(ok):
    global code
    code = 200 if ok else 503
    return ok
