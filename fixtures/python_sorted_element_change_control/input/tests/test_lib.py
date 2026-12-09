from src.lib import pair


def test_pair():
    assert sorted(pair(2)) == [1, 2]
