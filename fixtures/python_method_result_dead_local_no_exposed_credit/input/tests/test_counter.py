from src.counter import Counter


def test_bump():
    assert Counter.parse("1").bump() == 1
