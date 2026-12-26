from seqs import tail


def test_tail():
    assert tail(2, [3, 2, 1]) == [2, 1]
