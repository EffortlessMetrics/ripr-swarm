from src.lib import months


def test_months():
    assert months(31) == 1
    assert f"{months(137)}" == "5"
