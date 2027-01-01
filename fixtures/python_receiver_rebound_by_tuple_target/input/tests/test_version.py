from src.version import Legacy, Version


def make_legacy():
    return Legacy(None)


def test_bump_pre_after_swap():
    v = Version(5)
    old = make_legacy()
    v, old = old, v
    assert v.bump_pre("").pre == "1"
