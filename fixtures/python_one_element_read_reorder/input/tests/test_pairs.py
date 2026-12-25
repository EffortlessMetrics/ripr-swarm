from pairs import pairs


def test_pairs():
    assert sum(pairs(3, 5)[0]) == 8
    assert pairs(3, 5)[0] == (3, 5)
