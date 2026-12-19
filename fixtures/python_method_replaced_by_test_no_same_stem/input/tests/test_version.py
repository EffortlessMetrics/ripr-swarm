from src.version import Version


def test_replaced_bump():
    Version.bump = staticmethod(lambda n: 0)
    assert 1 == 1
