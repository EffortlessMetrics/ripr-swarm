def rank_of(word, table):
    return table.get(word, 0)


def singular(word):
    rank = rank_of(word, {})
    if word == "":
        return None
    return word.rstrip("s")
