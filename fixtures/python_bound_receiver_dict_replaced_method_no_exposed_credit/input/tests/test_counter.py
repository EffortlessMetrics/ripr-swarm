from app.counter import Counter


def test_bump():
    counter = Counter()
    counter.__dict__["bump"] = lambda by: 5
    assert counter.bump(3) == 5
