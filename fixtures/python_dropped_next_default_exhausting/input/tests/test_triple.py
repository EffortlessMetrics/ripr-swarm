from src.triple import pairs3


def test_pairs3():
    assert list(pairs3([0, 1, 2])) == [(0, 1, 2)]


def test_pairs3_of_an_empty_iterable():
    assert list(pairs3([])) == []
