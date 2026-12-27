def put(cache, count):
    cache["last"] = count + 1
    return count
