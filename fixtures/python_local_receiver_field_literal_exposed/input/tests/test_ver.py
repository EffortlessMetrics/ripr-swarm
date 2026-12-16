from src.ver import Version


def test_bump_pre_empty_token():
    v = Version(5)
    assert v.bump_pre("").pre == "1"
