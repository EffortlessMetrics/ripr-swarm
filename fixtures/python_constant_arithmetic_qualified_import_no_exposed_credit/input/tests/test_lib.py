import src.lib


def test_months():
    assert src.lib.months(31) == 1
    assert src.lib.months(61) == 2
