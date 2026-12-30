from deadrows.checks import at_least_ten, nonnegative, positive


def test_positive_dead_branch():
    assert positive(5) is True
    if False:
        assert positive(0) is False


def test_at_least_ten_after_return():
    assert at_least_ten(20) is True
    return
    assert at_least_ten(10) is True


def test_nonnegative_live_branch():
    assert nonnegative(5) is True
    if len("x") == 1:
        assert nonnegative(0) is True
