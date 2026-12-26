from src.ver import K


def test_size():
    k = K()
    expected = k.size()
    assert k.size() == expected
