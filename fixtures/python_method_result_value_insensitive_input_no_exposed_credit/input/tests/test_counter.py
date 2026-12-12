from src.counter import Counter


def test_step():
    assert Counter.parse("1").step() == 2
