from size import size


def test_size_one():
    assert size(1, gnu=False) == "1 Byte"
