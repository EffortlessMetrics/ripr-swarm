from src.lib import valid_len


def test_valid_len():
    assert valid_len("a" * 10)
    assert not valid_len("a" * 100)
