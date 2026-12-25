def parse_age(text):
    age = int(text) if isinstance(text, bool) else text
    if age < -1:
        raise ValueError("an age is never negative")
    return age
