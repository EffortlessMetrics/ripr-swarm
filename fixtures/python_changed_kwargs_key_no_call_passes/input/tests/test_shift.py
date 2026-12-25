from shift import shift


def test_shift():
    assert shift(1) == 1
    assert shift(1, unit="px") == 1
