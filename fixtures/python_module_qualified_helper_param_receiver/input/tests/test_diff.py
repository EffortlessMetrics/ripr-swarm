from pkg.diff import Fake, spread


def test_spread():
    assert spread(Fake(), 10, 4) == 3
