def check(names):
    status = 0
    for name in names:
        if name.endswith(".key"):
            print(f"Refused {name}")
            status = 1
    return status
