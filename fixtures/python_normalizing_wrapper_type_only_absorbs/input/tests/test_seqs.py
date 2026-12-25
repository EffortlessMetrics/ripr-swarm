from seqs import tail


def test_tail():
    assert list(tail(2, (3, 2, 1))) == list((2, 1))
