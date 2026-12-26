from src.shop import size


def test_size():
    assert size(5) == "mid"
    assert size(6) == "mid"
