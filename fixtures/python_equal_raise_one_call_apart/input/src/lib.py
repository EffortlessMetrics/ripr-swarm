def checked(amount):
    if amount is None:
        raise ValueError("no amount")
    amount = float(amount)
    if amount <= 0:
        raise ValueError("negative amount")
    return amount
