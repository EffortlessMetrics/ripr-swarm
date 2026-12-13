from kwlib import Lock


def test_default_lock_yields():
    lock = Lock()
    assert lock.yields is True
