from unittest.mock import patch as swap

from reach.gauge import Gauge


def test_name():
    assert Gauge(3).name() == "gauge"


def test_show_small():
    gauge = Gauge(10)
    assert gauge.show(2) == "[2]"


def test_show_patched(monkeypatch):
    monkeypatch.setattr(Gauge, "_clamp", lambda self, value: value)
    assert Gauge(1).show(5) == "[5]"


def test_show_aliased_patch():
    with swap.object(Gauge, "_clamp", return_value=2):
        assert Gauge(1).show(5) == "[2]"


def test_show_with_limit():
    gauge = Gauge(3)
    gauge.limit = 4
    assert gauge.show(9) == "[4]"
