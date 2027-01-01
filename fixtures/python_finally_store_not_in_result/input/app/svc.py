LAST = {}


def charge(amount):
    try:
        return amount + 1
    finally:
        LAST["amount"] = -amount
