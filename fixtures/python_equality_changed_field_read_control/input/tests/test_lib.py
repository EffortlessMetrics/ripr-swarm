from src.lib import Version


def test_bump():
    assert Version(5).bump_pre("rc").pre == "rc.1"
