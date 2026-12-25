from other.gauge import Gauge


def test_other_show():
    assert Gauge(1).show(0) == "<0>"
