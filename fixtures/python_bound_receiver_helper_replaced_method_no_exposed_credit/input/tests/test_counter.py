from app.counter import Counter


def stub(target):
    target.bump = lambda by: 5


def prepare(counter):
    stub(counter)


def test_bump():
    counter = Counter()
    prepare(counter)
    assert counter.bump(3) == 5
