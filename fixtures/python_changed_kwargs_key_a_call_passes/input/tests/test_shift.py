from shift import shift


def test_shift():
    assert shift(1) == 1
    assert shift(1, pad=2) == 3
