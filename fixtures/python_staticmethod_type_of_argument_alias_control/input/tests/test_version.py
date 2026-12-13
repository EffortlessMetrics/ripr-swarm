from src.version import Version


def test_bump_prerelease():
    assert Version().bump_prerelease().prerelease == "rc.1"
