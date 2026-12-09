from src.version import Legacy, Version


def make_legacy():
    return Legacy(None)


def test_bump_pre_beside_other_tuple_targets():
    v = Version(5)
    old = make_legacy()
    pair = v, old
    first, second = old, v
    assert v.bump_pre("").pre == "1"
