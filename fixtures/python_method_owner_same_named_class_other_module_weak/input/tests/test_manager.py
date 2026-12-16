from rival import Manager


def test_is_blocked():
    pm = Manager("example")
    assert pm.is_blocked(0) is False
