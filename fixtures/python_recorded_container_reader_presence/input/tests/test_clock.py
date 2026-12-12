from src.clock import Clock


def test_tick():
    c = Clock(1)
    assert c.tick(2) == 3
    assert c.latest()
    assert c.latest() is not None
    assert len(c.latest()) == 1
