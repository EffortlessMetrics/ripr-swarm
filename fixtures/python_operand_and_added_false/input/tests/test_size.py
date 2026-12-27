from size import size


def test_size_one_gnu():
    assert size(1, gnu=True) == "1B"
