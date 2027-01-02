from src.lib import pick


def test_pick():
    assert sorted(pick(3)) == [1, 3]
