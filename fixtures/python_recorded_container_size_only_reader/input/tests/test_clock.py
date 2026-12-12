from src.clock import Clock


def test_tick():
    c = Clock(1)
    assert c.tick(2) == 3
    assert c.count() == 1
