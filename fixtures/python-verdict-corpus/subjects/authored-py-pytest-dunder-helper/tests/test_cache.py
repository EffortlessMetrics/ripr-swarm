import mapping


def test_insert():
    cache = mapping.Cache()
    cache["a"] = 2
    assert cache.data["a"] == 3
