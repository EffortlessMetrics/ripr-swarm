def fee(amount):
    return amount * 3


def check(name):
    if not name:
        raise KeyError("blank")
    return name


def say(name):
    print("hey " + name)
