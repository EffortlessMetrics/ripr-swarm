from liba.core import limit


def test_limit():
    assert limit(10) == False
    assert limit(11) == True
