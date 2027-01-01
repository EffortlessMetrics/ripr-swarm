def put(cache, count):
    if count > 0:
        cache["last"] = count + 1
    return count
