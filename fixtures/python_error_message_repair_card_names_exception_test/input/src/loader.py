def load(fp):
    b = fp.read()
    try:
        s = b.decode()
    except AttributeError:
        raise TypeError("File should be opened in binary mode") from None
    return s
