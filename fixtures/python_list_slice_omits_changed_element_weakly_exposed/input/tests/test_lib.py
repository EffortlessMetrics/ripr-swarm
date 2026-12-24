from src.lib import triple


def test_triple_starts_with_the_first_argument():
    assert triple(1, 2, 3)[:1] == [1]
