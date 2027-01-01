from src.clock import Clock


def test_tick():
    c = Clock(1)
    assert c.tick(2) == 3
    other = Clock(1)
    assert other.latest() == []
