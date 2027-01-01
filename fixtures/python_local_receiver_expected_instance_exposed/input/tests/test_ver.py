from src.ver import Version


def test_bump_pre_empty_token():
    v = Version(5)
    expected = Version(5, "1")
    assert v.bump_pre("") == expected
