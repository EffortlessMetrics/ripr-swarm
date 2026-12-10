from reach.gauge import Gauge


def test_name():
    assert Gauge(3).name() == "gauge"


def test_show_small():
    gauge = Gauge(10)
    assert gauge.show(2) == "[2]"


def test_show_patched(monkeypatch):
    monkeypatch.setattr(Gauge, "_clamp", lambda self, value: value)
    assert Gauge(1).show(5) == "[5]"


def test_show_with_limit():
    gauge = Gauge(3)
    gauge.limit = 4
    assert gauge.show(9) == "[4]"


def test_show_keyword():
    gauge = Gauge(10)
    assert gauge.show(value=3) == "[3]"
