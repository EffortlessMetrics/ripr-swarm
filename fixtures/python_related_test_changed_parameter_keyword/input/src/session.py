def expired(age, max_age=None):
    if max_age is not None and age >= max_age:
        raise ValueError("expired")
    return age
