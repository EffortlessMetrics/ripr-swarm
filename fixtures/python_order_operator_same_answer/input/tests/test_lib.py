from src.lib import size


def test_size():
    assert size(1) == "one"
    assert size(2) == "many"
