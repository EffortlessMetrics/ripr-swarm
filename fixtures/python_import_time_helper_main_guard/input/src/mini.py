PLURALS = []


def _irregular(singular, plural):
    PLURALS.insert(0, (singular, singular))


def pluralize(word):
    for a, b in PLURALS:
        if word == a:
            return b
    return word + "s"


if __name__ == "__main__":
    _irregular("person", "people")
    _irregular("man", "men")
