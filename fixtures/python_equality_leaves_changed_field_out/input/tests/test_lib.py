from src.lib import Version


def test_bump():
    assert Version(5).bump_pre("rc") == Version(5, "rc.1")
