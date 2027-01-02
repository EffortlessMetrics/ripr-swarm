from app.svc import put


def test_put():
    cache = {}
    assert put(cache, 3) == 3
    assert cache == {"last": 4}
