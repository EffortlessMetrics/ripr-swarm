from src.calc import total


def check():
    assert total(3) == 0


def test_total():
    assert total(2) == 2


def test_more():
    check()
