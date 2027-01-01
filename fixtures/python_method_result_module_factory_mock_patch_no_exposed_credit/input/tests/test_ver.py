from src.ver import Version, parse


def test_bump_pre_empty_token():
    assert parse("5").bump_pre("") == Version(5, "1")
