from src.calc import total


def spare():
    assert total(3) == 0


def test_total():
    assert total(2) == 2
