from semverx import Version


def test_lt():
    assert Version(1) < Version(2)
