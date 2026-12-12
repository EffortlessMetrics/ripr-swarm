from m import A


def test_make():
    a = A()
    a.label = "x"
    assert a.make(2) == 6
