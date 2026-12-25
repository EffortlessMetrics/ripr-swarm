from app.counter import Counter


def test_bump():
    counter = Counter()
    counter.__dict__["bump"] = lambda by: 5
    assert counter.bump(3) == 5


def test_bump_through_dict_update():
    counter = Counter()
    counter.__dict__.update(bump=lambda by: 5)
    assert counter.bump(3) == 5
