from pkg import cached


def square(number):
    return number * number


def test_cached_records_info():
    store = {}
    decorated = cached(store, info="hits")(square)
    assert decorated(3) == 9
    assert store == {"info": "hits"}
