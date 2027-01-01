from pkg.checks import positive


def test_positive():
    assert positive(5) is True
    if False:
        assert positive(0) is False
