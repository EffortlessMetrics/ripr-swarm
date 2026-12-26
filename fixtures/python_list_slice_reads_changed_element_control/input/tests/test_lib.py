from src.lib import triple


def test_triple_starts_with_the_first_two_values():
    assert triple(1, 2, 3)[:2] == [1, 4]
