import pytest

from scale import band


def test_band():
    assert band("1") == pytest.approx(1000001)
