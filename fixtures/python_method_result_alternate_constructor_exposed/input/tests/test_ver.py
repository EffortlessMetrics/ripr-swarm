from src.ver import Version


def test_bump_pre_empty_token():
    assert str(Version.parse("5").bump_pre("")) == "5-1"
