from src.lib import valid_len


def make_label(size):
    return "a" * size


def test_valid_len():
    assert valid_len(make_label(63))
    assert not valid_len(make_label(64))
