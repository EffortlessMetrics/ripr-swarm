import aiolib as a


def test_collect():
    values = a.collect([1, 2, 3])
    assert sum(values) == 6
